use std::path::PathBuf;

use axum::Json;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::Utc;
use loom_core::apply::WriteBarrierStatus;
use loom_core::materialize::{MaterializeRequest, PathRewriteRule, materialize_session_jsonl};
use loom_core::uhl::{RefinementRequest, format_utc_millis, request_openai_refinement};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{AppState, measure_resources, resolve_primary_workspace};
use crate::state_io::write_json_atomic;

pub(super) async fn get_overview(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let hits = rt
        .engine
        .catalog
        .search("", None, None, 50)
        .unwrap_or_default();
    let sessions: Vec<Value> = hits
        .iter()
        .map(|h| {
            json!({
                "id": h.record_id,
                "title": h.summary,
                "workspaceId": h.workspace_id,
                "workspaceName": h.workspace_id,
                "deviceId": h.device_id,
                "deviceName": h.device_id,
                "adapterId": h.adapter_id,
                "agentLabel": h.adapter_id,
                "branch": "main",
                "syncStage": "authorized_closure_ready",
                "quality": "observed",
                "status": "ready",
                "turnCount": 1,
                "summary": h.summary,
                "updatedAt": format_utc_millis(Utc::now()),
                "canResumeLocally": true,
                "checkpointRef": h.checkpoint_ref
            })
        })
        .collect();
    let configured_ids: std::collections::BTreeSet<&str> =
        rt.peers.iter().map(|p| p.id.as_str()).collect();
    let now = Utc::now();
    let live_inbound = rt
        .inbound_peers
        .values()
        .filter(|p| {
            !configured_ids.contains(p.device_id.as_str())
                && (now - p.last_seen_at).num_seconds() <= 180
        })
        .count();
    let online_peers = rt.peer_stats.values().filter(|s| s.online).count() + live_inbound;
    Json(json!({
        "localDeviceId": rt.profile.device_id,
        "localDeviceName": rt.profile.device_name,
        "onlineDevices": 1 + online_peers,
        "totalDevices": 1 + rt.peers.len() + live_inbound,
        "activeForkCount": rt.engine.apply.forks().len() + rt.conflicts.len(),
        "pendingDraftCount": rt.engine.pending_drafts().len(),
        "pendingApplyQueue": [],
        "todayActiveSessions": sessions.len(),
        "todayTurns": sessions.len(),
        "resources": measure_resources(),
        "sessions": sessions
    }))
}

#[derive(Deserialize)]
pub(super) struct SessionQuery {
    #[serde(rename = "deviceId")]
    device_id: Option<String>,
    #[serde(rename = "adapterId")]
    adapter_id: Option<String>,
    q: Option<String>,
}

pub(super) async fn get_sessions(
    State(state): State<AppState>,
    Query(query): Query<SessionQuery>,
) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let hits = rt
        .engine
        .catalog
        .search(
            query.q.as_deref().unwrap_or(""),
            None,
            query.adapter_id.as_deref(),
            100,
        )
        .unwrap_or_default();
    let items: Vec<Value> = hits
        .into_iter()
        .filter(|h| query.device_id.as_deref().is_none_or(|d| d == h.device_id))
        .map(|h| {
            json!({
                "id": h.record_id,
                "title": h.summary,
                "workspaceId": h.workspace_id,
                "workspaceName": h.workspace_id,
                "deviceId": h.device_id,
                "deviceName": h.device_id,
                "adapterId": h.adapter_id,
                "agentLabel": h.adapter_id,
                "branch": "main",
                "syncStage": "authorized_closure_ready",
                "quality": "observed",
                "status": "ready",
                "turnCount": 1,
                "summary": h.summary,
                "updatedAt": format_utc_millis(Utc::now()),
                "canResumeLocally": true,
                "checkpointRef": h.checkpoint_ref
            })
        })
        .collect();
    Json(Value::Array(items))
}

pub(super) async fn get_session_handoff(
    State(state): State<AppState>,
    AxumPath(session_id): AxumPath<String>,
) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let hit = rt
        .engine
        .catalog
        .search("", None, None, 100)
        .unwrap_or_default()
        .into_iter()
        .find(|h| h.record_id == session_id);
    let (ws, cp, summary) = match hit {
        Some(h) => (h.workspace_id, h.checkpoint_ref, h.summary),
        None => (
            "default-workspace".into(),
            "cp-none".into(),
            "No session record found".into(),
        ),
    };
    let uri = format!("agentloom://workspace/{ws}/handoff/{cp}/SessionDigest/{session_id}");
    let md = format!(
        "# AgentLoom 接力\n\n## 工作区与检查点\n\n```text\nworkspaceId: {ws}\ncheckpointRef: {cp}\n```\n\n## 会话目标与决定\n\n```text\n{summary}\n```\n"
    );
    Json(json!({
        "sessionId": session_id,
        "workspaceId": ws,
        "checkpointRef": cp,
        "mcpResourceUri": uri,
        "completeness": "complete",
        "quality": "observed",
        "markdown": md,
        "jsonPayload": {
            "version": "1.0",
            "kind": "SessionDigest",
            "workspaceId": ws,
            "checkpointRef": cp,
            "sessionId": session_id,
            "branch": "main",
            "highlights": [summary],
            "openTasks": [],
            "referencedPathRefs": [],
            "redactedSecretsNote": "Local sync handoff payload."
        },
        "outboundProjectionPreview": format!("workspace={ws} checkpoint={cp}")
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RefinePayload {
    destination_alias: String,
    preview_text: String,
}

pub(super) async fn post_session_refine(
    State(state): State<AppState>,
    AxumPath(session_id): AxumPath<String>,
    Json(body): Json<RefinePayload>,
) -> Json<Value> {
    let (cfg, ws, cp) = {
        let rt = state.runtime.lock().expect("runtime mutex");
        let hit = rt
            .engine
            .catalog
            .search("", None, None, 100)
            .unwrap_or_default()
            .into_iter()
            .find(|h| h.record_id == session_id);
        let (ws, cp) = hit
            .map(|h| (h.workspace_id, h.checkpoint_ref))
            .unwrap_or_else(|| ("default-workspace".into(), "cp-local".into()));
        (rt.refiner.clone(), ws, cp)
    };

    if cfg.enabled && !cfg.base_url.trim().is_empty() && !cfg.model_id.trim().is_empty() {
        let req = RefinementRequest {
            workspace_id: ws,
            checkpoint_ref: cp,
            policy_ref: "local-direct".into(),
            record_ids: vec![session_id.clone()],
            sanitized_projection: body.preview_text.clone(),
            explicit_user_confirmation: true,
            api_key: std::env::var("AGENTLOOM_REFINER_API_KEY").ok(),
        };
        if let Ok(note) = request_openai_refinement(&cfg, &req).await {
            let bullets: Vec<String> = note
                .body
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .take(5)
                .map(ToString::to_string)
                .collect();
            return Json(json!({
                "sessionId": session_id,
                "destinationAlias": note.destination_label,
                "model": note.model_id,
                "refinedSummary": note.body,
                "bulletHighlights": bullets,
                "isAdvisoryOverlay": true,
                "fallbackUsed": false,
                "generatedAt": note.generated_at
            }));
        }
    }

    Json(json!({
        "sessionId": session_id,
        "destinationAlias": if cfg.enabled { cfg.destination_label } else { body.destination_alias },
        "model": "local-deterministic-fallback",
        "refinedSummary": body.preview_text,
        "bulletHighlights": [],
        "isAdvisoryOverlay": true,
        "fallbackUsed": true,
        "generatedAt": format_utc_millis(Utc::now())
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MaterializePayload {
    target_dir: Option<String>,
    filename: Option<String>,
    rewrite_from_prefix: Option<String>,
    rewrite_to_prefix: Option<String>,
}

pub(super) async fn post_session_materialize(
    State(state): State<AppState>,
    AxumPath(session_id): AxumPath<String>,
    Json(body): Json<MaterializePayload>,
) -> impl IntoResponse {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let target_dir = match body.target_dir.filter(|s| !s.trim().is_empty()) {
        Some(raw) => PathBuf::from(raw.trim()),
        None => {
            let (_, ws_dir) = resolve_primary_workspace(&rt);
            ws_dir
                .map(|d| d.join(".agentloom").join("handoffs"))
                .unwrap_or_else(|| rt.engine.data_dir().join("handoffs"))
        }
    };
    let mut rewrites = Vec::new();
    if let (Some(from_p), Some(to_p)) = (
        body.rewrite_from_prefix.filter(|s| !s.trim().is_empty()),
        body.rewrite_to_prefix.filter(|s| !s.trim().is_empty()),
    ) {
        rewrites.push(PathRewriteRule {
            from_prefix: from_p,
            to_prefix: to_p,
        });
    }
    match materialize_session_jsonl(
        &mut rt.engine,
        MaterializeRequest {
            session_id,
            target_dir: target_dir.clone(),
            filename: body.filename.filter(|s| !s.trim().is_empty()),
            path_rewrites: rewrites,
            barrier: WriteBarrierStatus::VerifiedStopped,
        },
    ) {
        Ok(res) => {
            if let Some(ref snap_id) = res.snapshot_id {
                rt.snapshot_targets.insert(snap_id.clone(), target_dir);
                let _ = write_json_atomic(
                    &rt.engine.data_dir().join("snapshot-targets.json"),
                    &rt.snapshot_targets,
                );
            }
            (StatusCode::OK, Json(json!(res)))
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": err.to_string()})),
        ),
    }
}
