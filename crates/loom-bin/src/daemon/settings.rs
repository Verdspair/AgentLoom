use std::fs;
use std::path::Path;

use axum::Json;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use loom_core::event_bus::LoomEventKind;
use loom_core::uhl::format_utc_millis;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{AppState, MAX_SYNC_INTERVAL_SECS, measure_resources};

fn dir_bytes(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    if path.is_file() {
        return fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            total = total.saturating_add(dir_bytes(&entry.path()));
        }
    }
    total
}

fn bytes_to_mb(bytes: u64) -> f64 {
    if bytes == 0 {
        return 0.0;
    }
    (((bytes as f64 / (1024.0 * 1024.0)) * 100.0).round() / 100.0).max(0.01)
}

pub(super) fn measure_disk_usage_bytes(data_dir: &Path) -> (u64, u64, u64) {
    let authority_dir = data_dir.join("authority");
    let sessions_bytes = dir_bytes(&data_dir.join("catalog.sqlite"))
        + dir_bytes(&authority_dir.join("outbox"))
        + dir_bytes(&authority_dir.join("inbox"));
    let snapshots_bytes = dir_bytes(&data_dir.join("rollback-vault"));
    let cache_bytes =
        dir_bytes(&authority_dir.join("objects")) + dir_bytes(&authority_dir.join("manifests"));
    (sessions_bytes, snapshots_bytes, cache_bytes)
}

pub(super) async fn get_conflicts(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let snaps: Vec<Value> = rt
        .engine
        .rollback
        .list_snapshots(None)
        .unwrap_or_default()
        .into_iter()
        .map(|s| {
            let total_bytes: u64 = s.files.iter().map(|f| f.bytes).sum();
            json!({
                "snapshotId": s.snapshot_id,
                "workspaceId": s.target_id,
                "workspaceName": s.target_id,
                "adapterId": s.target_id,
                "agentLabel": s.target_id,
                "triggerReason": "pre-apply-rollback",
                "sizeBytes": total_bytes,
                "createdAt": format_utc_millis(s.created_at),
                "epoch": s.commit_seq,
                "restorable": true
            })
        })
        .collect();

    let (sessions_bytes, snapshots_bytes, cache_bytes) =
        measure_disk_usage_bytes(rt.engine.data_dir());

    Json(json!({
        "conflicts": rt.conflicts,
        "rollbackRetention": {
            "keepLatestSnapshots": rt.engine.rollback.retain_count(),
            "minAllowed": 1,
            "maxAllowed": 100
        },
        "snapshots": snaps,
        "diskUsageByDevice": [{
            "deviceId": rt.profile.device_id,
            "deviceName": rt.profile.device_name,
            "sessionsMB": bytes_to_mb(sessions_bytes),
            "attachmentsMB": 0.0,
            "snapshotsMB": bytes_to_mb(snapshots_bytes),
            "cacheMB": bytes_to_mb(cache_bytes)
        }],
        "cleanupCandidates": []
    }))
}

#[derive(Deserialize)]
pub(super) struct ResolveConflictPayload {
    strategy: String,
}

pub(super) async fn post_conflict_resolve(
    State(state): State<AppState>,
    AxumPath(conflict_id): AxumPath<String>,
    Json(body): Json<ResolveConflictPayload>,
) -> Json<Value> {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        for c in &mut rt.conflicts {
            if c.get("id").and_then(Value::as_str) == Some(conflict_id.as_str())
                && let Some(m) = c.as_object_mut()
            {
                m.insert("status".into(), Value::String("resolved".into()));
                m.insert(
                    "resolvedStrategy".into(),
                    Value::String(body.strategy.clone()),
                );
            }
        }
    }
    get_conflicts(State(state)).await
}

pub(super) async fn post_rollback_restore(
    State(state): State<AppState>,
    AxumPath(snapshot_id): AxumPath<String>,
) -> impl IntoResponse {
    let rt = state.runtime.lock().expect("runtime mutex");
    let target_dir = rt
        .snapshot_targets
        .get(&snapshot_id)
        .cloned()
        .unwrap_or_else(|| rt.engine.data_dir().join("restored").join(&snapshot_id));
    let _ = fs::create_dir_all(&target_dir);
    match rt
        .engine
        .rollback
        .restore_snapshot(&snapshot_id, &target_dir)
    {
        Ok(res) => (
            StatusCode::OK,
            Json(json!({
                "restored": true,
                "restoredTo": target_dir.to_string_lossy(),
                "safetySnapshotId": res.undo_snapshot_id
            })),
        ),
        Err(err) => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": err.to_string()})),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RetentionPayload {
    keep_latest_snapshots: usize,
}

pub(super) async fn put_rollback_retention(
    State(state): State<AppState>,
    Json(body): Json<RetentionPayload>,
) -> Json<Value> {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        rt.engine
            .rollback
            .set_retain_count(body.keep_latest_snapshots.clamp(1, 100));
        rt.persist_settings();
    }
    get_conflicts(State(state)).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CleanupPayload {
    candidate_ids: Vec<String>,
    archive_to_uhl: bool,
}

pub(super) async fn post_cleanup_execute(
    State(state): State<AppState>,
    Json(body): Json<CleanupPayload>,
) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let rollback_dir = rt.engine.data_dir().join("rollback-vault");
    let before_bytes = dir_bytes(&rollback_dir);
    let targets: std::collections::BTreeSet<String> = rt
        .engine
        .rollback
        .list_snapshots(None)
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.target_id)
        .collect();
    for tid in targets {
        let _ = rt.engine.rollback.prune_target(&tid);
    }
    let after_bytes = dir_bytes(&rollback_dir);
    let freed_bytes = before_bytes.saturating_sub(after_bytes);
    rt.engine.event_bus.publish(
        LoomEventKind::CleanupCompleted,
        None,
        None,
        format!("cleanup freed {} bytes", freed_bytes),
        false,
    );
    Json(json!({
        "freedMB": bytes_to_mb(freed_bytes),
        "archivedCount": if body.archive_to_uhl { body.candidate_ids.len() } else { 0 },
        "skippedProtectedIds": []
    }))
}

pub(super) async fn get_settings(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    Json(json!({
        "configFingerprint": "local-direct",
        "inspectContext": {
            "deviceId": rt.profile.device_id,
            "adapterId": "none",
            "workspaceId": "default-workspace"
        },
        "provenance": [
            {
                "pointer": "/retain/rollbackSnapshots",
                "effective": rt.engine.rollback.retain_count(),
                "winner": "device",
                "chain": [{"layer": "device", "value": rt.engine.rollback.retain_count()}],
                "description": "Pre-write rollback snapshot retention count"
            },
            {
                "pointer": "/sync/intervalSecs",
                "effective": rt.sync_interval_secs,
                "winner": "device",
                "chain": [{"layer": "device", "value": rt.sync_interval_secs}],
                "description": "Background sync interval in seconds (0 = manual only)"
            }
        ],
        "notificationTiers": {
            "routineSyncAndQueue": "silent_log",
            "forkAndValidation": "tray_badge"
        },
        "triggers": [
            {
                "id": "trig-refresh",
                "enabled": true,
                "eventTopic": "sync.progress",
                "allowedAction": "refresh_catalog_projection",
                "description": "Refresh local catalog projection after capture",
                "throttleSeconds": 5
            }
        ],
        "refiner": {
            "enabled": rt.refiner.enabled,
            "baseUrl": rt.refiner.base_url,
            "model": rt.refiner.model_id,
            "destinationAlias": rt.refiner.destination_label,
            "isLoopback": rt.refiner.base_url.contains("127.0.0.1") || rt.refiner.base_url.contains("localhost"),
            "approvedWorkspaceIds": [],
            "requirePreviewBeforeSend": true
        },
        "appearance": {
            "theme": rt.appearance_theme,
            "closeWindowBehavior": rt.close_window_behavior,
            "linuxBrowserFallback": true
        },
        "syncIntervalSecs": rt.sync_interval_secs,
        "resources": measure_resources()
    }))
}

pub(super) async fn put_settings(
    State(state): State<AppState>,
    Json(patch): Json<Value>,
) -> impl IntoResponse {
    let requested_sync_interval = match patch.get("syncIntervalSecs") {
        None => None,
        Some(raw) => match raw.as_u64() {
            Some(secs) if secs <= MAX_SYNC_INTERVAL_SECS => Some(secs),
            _ => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "error": format!("syncIntervalSecs must be an integer between 0 and {MAX_SYNC_INTERVAL_SECS}")
                    })),
                );
            }
        },
    };
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        if let Some(refiner) = patch.get("refiner") {
            if let Some(enabled) = refiner.get("enabled").and_then(Value::as_bool) {
                rt.refiner.enabled = enabled;
            }
            if let Some(url) = refiner.get("baseUrl").and_then(Value::as_str) {
                rt.refiner.base_url = url.to_string();
            }
            if let Some(model) = refiner.get("model").and_then(Value::as_str) {
                rt.refiner.model_id = model.to_string();
            }
            if let Some(alias) = refiner.get("destinationAlias").and_then(Value::as_str) {
                rt.refiner.destination_label = alias.to_string();
            }
        }
        if let Some(app) = patch.get("appearance") {
            if let Some(theme) = app.get("theme").and_then(Value::as_str) {
                rt.appearance_theme = theme.to_string();
            }
            if let Some(behavior) = app.get("closeWindowBehavior").and_then(Value::as_str) {
                rt.close_window_behavior = behavior.to_string();
            }
        }
        if let Some(secs) = requested_sync_interval {
            rt.sync_interval_secs = secs;
            rt.persisted_sync_interval_secs = Some(secs);
        }
        rt.persist_settings();
    }
    if requested_sync_interval.is_some() {
        state.sync_cadence_notify.notify_one();
    }
    (StatusCode::OK, get_settings(State(state)).await)
}

pub(super) async fn ws_events(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

async fn handle_ws(mut socket: WebSocket, state: AppState) {
    let mut rx = {
        let rt = state.runtime.lock().expect("runtime mutex");
        rt.engine.event_bus.subscribe()
    };
    while let Ok(evt) = rx.recv().await {
        let frame = json!({
            "seq": evt.seq,
            "eventId": evt.event_id,
            "category": match evt.kind {
                LoomEventKind::ConflictForked => "conflict.events",
                LoomEventKind::ApplyQueued | LoomEventKind::ApplyCompleted => "apply.queue",
                LoomEventKind::ConfigChanged => "adapter.drafts",
                _ => "sync.progress",
            },
            "scope": {
                "workspaceId": evt.workspace_id
            },
            "reasonCode": evt.reason,
            "observedAt": format_utc_millis(evt.timestamp)
        });
        if socket
            .send(Message::Text(frame.to_string().into()))
            .await
            .is_err()
        {
            break;
        }
    }
}
