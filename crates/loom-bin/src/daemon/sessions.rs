use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::Utc;
use loom_core::apply::{ApplyOutcome, WriteBarrierStatus};
use loom_core::materialize::{
    MaterializeFormat, MaterializeOverwriteMode, MaterializeRequest, NativeMaterializeRequest,
    PathRewriteRule, materialize_native_session_jsonl, materialize_session_jsonl,
};
use loom_core::pipeline::{MaterializedLedgerEntry, load_materialized_ledger};
use loom_core::policy::is_standalone_workspace_id;
use loom_core::uhl::{RefinementRequest, format_utc_millis, request_openai_refinement};
use serde::Deserialize;
use serde_json::{Value, json};

use super::delivery::{
    BundleMetadataIndex, adapter_local_dir, check_write_barrier, clear_pending_ledger_entries,
    get_or_build_bundle_metadata_index, is_pending_target_path, record_pending_status,
    resolve_adapter_display_name, resolve_device_display_name, resolve_local_workspace_dir,
    resolve_target_adapter_dir,
};
use super::{AppState, DaemonRuntime, measure_resources, resolve_primary_workspace};
use crate::state_io::{normalize_user_path, write_json_atomic};

fn resolve_workspace_display_name(
    rt: &DaemonRuntime,
    workspace_id: &str,
    bundle_index: &BundleMetadataIndex,
) -> (bool, String) {
    if is_standalone_workspace_id(workspace_id) {
        return (true, String::new());
    }
    if let Some(ws) = rt
        .workspaces
        .iter()
        .find(|w| w.get("id").and_then(Value::as_str) == Some(workspace_id))
        && let Some(name) = ws.get("name").and_then(Value::as_str)
        && !name.trim().is_empty()
    {
        return (false, name.to_string());
    }
    if let Some(ws_meta) = bundle_index.by_workspace.get(workspace_id)
        && !ws_meta.workspace_name.trim().is_empty()
    {
        return (false, ws_meta.workspace_name.clone());
    }
    (false, workspace_id.to_string())
}

fn resolve_hit_session_ref(
    rt: &DaemonRuntime,
    h: &loom_core::catalog::SearchHit,
    bundle_index: &BundleMetadataIndex,
) -> String {
    if let Some(sref) = bundle_index.by_record_id.get(&h.record_id)
        && !sref.trim().is_empty()
    {
        return sref.clone();
    }
    if let Ok(Some(rec)) =
        rt.engine
            .catalog
            .get_uhl_record(&h.workspace_id, &h.checkpoint_ref, &h.kind, &h.record_id)
        && let Some(sref) = rec
            .get("sessionRef")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
    {
        return sref.to_string();
    }
    h.record_id.clone()
}

fn format_session_hit(
    rt: &DaemonRuntime,
    h: &loom_core::catalog::SearchHit,
    bundle_index: &BundleMetadataIndex,
    ledger: &[MaterializedLedgerEntry],
) -> Value {
    let (is_standalone, workspace_name) =
        resolve_workspace_display_name(rt, &h.workspace_id, bundle_index);
    let device_name = resolve_device_display_name(rt, &h.device_id);
    let agent_label = resolve_adapter_display_name(rt, &h.adapter_id);
    let updated_at = h
        .published_at
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format_utc_millis(Utc::now()));
    let session_ref = resolve_hit_session_ref(rt, h, bundle_index);
    let meta = bundle_index
        .by_device_adapter_session
        .get(&(
            h.device_id.clone(),
            h.adapter_id.clone(),
            session_ref.clone(),
        ))
        .or_else(|| {
            bundle_index
                .by_adapter_session
                .get(&(h.adapter_id.clone(), session_ref.clone()))
        });
    let has_raw_native = meta.map(|m| m.has_raw_native).unwrap_or(false);
    let source_workspace_path = meta.and_then(|m| m.source_workspace_path.clone());
    let repo_fingerprint = meta.and_then(|m| m.repo_fingerprint.clone()).or_else(|| {
        bundle_index
            .by_workspace
            .get(&h.workspace_id)
            .and_then(|w| w.repo_fingerprint.clone())
    });
    let turn_count = meta.map(|m| m.turn_count).filter(|n| *n > 0).unwrap_or(1);

    let ledger_entry = ledger
        .iter()
        .rev()
        .find(|e| {
            e.adapter_id == h.adapter_id
                && e.session_ref == session_ref
                && e.origin_device == h.device_id
        })
        .or_else(|| {
            ledger
                .iter()
                .rev()
                .find(|e| e.adapter_id == h.adapter_id && e.session_ref == session_ref)
        })
        .or_else(|| {
            ledger
                .iter()
                .rev()
                .find(|e| e.session_ref == session_ref && e.origin_device == h.device_id)
        })
        .or_else(|| {
            if is_standalone {
                None
            } else {
                ledger.iter().rev().find(|e| {
                    e.workspace_id == h.workspace_id
                        && e.format == "consolidated_markdown"
                        && e.delivery_status == "written_handoff"
                })
            }
        });
    let delivery_status = ledger_entry
        .map(|e| e.delivery_status.as_str())
        .unwrap_or("library_only");
    let delivery_target_path = ledger_entry
        .map(|e| e.target_path.as_str())
        .filter(|p| !p.trim().is_empty() && !is_pending_target_path(p))
        .map(ToString::to_string);

    let sess_devices = bundle_index
        .devices_by_session
        .get(&(h.adapter_id.clone(), session_ref.clone()))
        .map(|s| s.len())
        .unwrap_or(0);
    let multi_device_count = if is_standalone {
        sess_devices.max(1)
    } else {
        let ws_devices = bundle_index
            .devices_by_workspace
            .get(&h.workspace_id)
            .map(|s| s.len())
            .unwrap_or(0);
        ws_devices.max(sess_devices).max(1)
    };

    json!({
        "id": h.record_id,
        "title": h.summary,
        "workspaceId": h.workspace_id,
        "workspaceName": workspace_name,
        "isStandalone": is_standalone,
        "deviceId": h.device_id,
        "deviceName": device_name,
        "adapterId": h.adapter_id,
        "agentLabel": agent_label,
        "branch": if is_standalone { "" } else { "main" },
        "syncStage": "authorized_closure_ready",
        "quality": "observed",
        "status": "ready",
        "turnCount": turn_count,
        "summary": h.summary,
        "updatedAt": updated_at,
        "canResumeLocally": true,
        "checkpointRef": h.checkpoint_ref,
        "sessionRef": session_ref,
        "hasRawNative": has_raw_native,
        "sourceWorkspacePath": source_workspace_path,
        "repoFingerprint": repo_fingerprint,
        "deliveryStatus": delivery_status,
        "deliveryTargetPath": delivery_target_path,
        "multiDeviceCount": multi_device_count
    })
}

pub(super) async fn get_overview(State(state): State<AppState>) -> Json<Value> {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let hits = rt
        .engine
        .catalog
        .search("", None, None, 100)
        .unwrap_or_default();
    let bundle_index = get_or_build_bundle_metadata_index(&mut rt);
    let ledger = load_materialized_ledger(rt.engine.data_dir()).unwrap_or_default();
    let sessions: Vec<Value> = hits
        .iter()
        .map(|h| format_session_hit(&rt, h, &bundle_index, &ledger))
        .collect();
    let pending_apply_queue: Vec<Value> = ledger
        .iter()
        .filter(|e| e.delivery_status == "queued_running")
        .map(|e| {
            let (_, ws_name) = resolve_workspace_display_name(&rt, &e.workspace_id, &bundle_index);
            let agent_label = resolve_adapter_display_name(&rt, &e.adapter_id);
            json!({
                "queueId": format!("queue-{}-{}", e.adapter_id, e.session_ref),
                "workspaceId": e.workspace_id,
                "workspaceName": ws_name,
                "adapterId": e.adapter_id,
                "agentLabel": agent_label,
                "sessionId": e.session_ref,
                "blockingProcess": agent_label,
                "blockingPid": 0,
                "reasonCode": "active_write_barrier",
                "queuedAt": e.written_at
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
        "pendingApplyQueue": pending_apply_queue,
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
    let mut rt = state.runtime.lock().expect("runtime mutex");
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
    let bundle_index = get_or_build_bundle_metadata_index(&mut rt);
    let ledger = load_materialized_ledger(rt.engine.data_dir()).unwrap_or_default();
    let items: Vec<Value> = hits
        .iter()
        .filter(|h| query.device_id.as_deref().is_none_or(|d| d == h.device_id))
        .map(|h| format_session_hit(&rt, h, &bundle_index, &ledger))
        .collect();
    Json(Value::Array(items))
}

pub(super) async fn get_session_handoff(
    State(state): State<AppState>,
    AxumPath(session_id): AxumPath<String>,
) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let hits = rt
        .engine
        .catalog
        .find_by_record_or_session_ref(&session_id)
        .unwrap_or_default();
    let hit = hits
        .iter()
        .find(|h| h.record_id == session_id)
        .or_else(|| hits.first())
        .cloned();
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
        let hits = rt
            .engine
            .catalog
            .find_by_record_or_session_ref(&session_id)
            .unwrap_or_default();
        let hit = hits
            .iter()
            .find(|h| h.record_id == session_id)
            .or_else(|| hits.first())
            .cloned();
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
    #[serde(default)]
    format: Option<MaterializeFormat>,
    #[serde(default)]
    overwrite_mode: Option<MaterializeOverwriteMode>,
    target_adapter_id: Option<String>,
    preferred_origin_device: Option<String>,
    custom_jsonl: Option<String>,
}

pub(super) async fn post_session_materialize(
    State(state): State<AppState>,
    AxumPath(session_id): AxumPath<String>,
    Json(body): Json<MaterializePayload>,
) -> impl IntoResponse {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let format = body.format.unwrap_or(MaterializeFormat::UhlHandoff);

    let bundle_index = get_or_build_bundle_metadata_index(&mut rt);
    let hits = rt
        .engine
        .catalog
        .find_by_record_or_session_ref(&session_id)
        .unwrap_or_default();
    let matched_hit = hits
        .iter()
        .find(|h| h.record_id == session_id)
        .or_else(|| {
            hits.iter()
                .find(|h| resolve_hit_session_ref(&rt, h, &bundle_index) == session_id)
        })
        .or_else(|| hits.first());

    let effective_session_ref = matched_hit
        .map(|h| resolve_hit_session_ref(&rt, h, &bundle_index))
        .unwrap_or_else(|| session_id.clone());
    let matched_adapter_id = matched_hit.map(|h| h.adapter_id.clone());
    let matched_workspace_id = matched_hit.map(|h| h.workspace_id.clone());
    let matched_device_id = matched_hit.map(|h| h.device_id.clone());
    let matched_meta = matched_hit.and_then(|h| {
        bundle_index
            .by_device_adapter_session
            .get(&(
                h.device_id.clone(),
                h.adapter_id.clone(),
                effective_session_ref.clone(),
            ))
            .or_else(|| {
                bundle_index
                    .by_adapter_session
                    .get(&(h.adapter_id.clone(), effective_session_ref.clone()))
            })
    });

    let mut rewrites = Vec::new();
    if let (Some(from_p), Some(to_p)) = (
        body.rewrite_from_prefix.filter(|s| !s.trim().is_empty()),
        body.rewrite_to_prefix.filter(|s| !s.trim().is_empty()),
    ) {
        rewrites.push(PathRewriteRule {
            from_prefix: from_p,
            to_prefix: to_p,
        });
    } else if format == MaterializeFormat::NativeJsonl
        && let (Some(src_ws), Some(ws_id)) = (
            matched_meta.and_then(|m| m.source_workspace_path.as_deref()),
            matched_workspace_id.as_deref(),
        )
        && let Some(local_ws) = resolve_local_workspace_dir(&rt, ws_id)
    {
        let local_str = local_ws.to_string_lossy().to_string();
        if !src_ws.trim().is_empty() && src_ws.trim() != local_str {
            rewrites.push(PathRewriteRule {
                from_prefix: src_ws.trim().to_string(),
                to_prefix: local_str,
            });
        }
    }

    if format == MaterializeFormat::NativeJsonl {
        let target_dir = if let Some(raw) = body
            .target_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            normalize_user_path(raw)
        } else if let Some(target_aid) = body
            .target_adapter_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(dir) = adapter_local_dir(&rt, target_aid)
        {
            dir
        } else if let Some(ref src_aid) = matched_adapter_id
            && let Some((_, dir)) = resolve_target_adapter_dir(&rt, src_aid, &BTreeMap::new())
        {
            dir
        } else if let Some(ref ws_id) = matched_workspace_id
            && let Some(ws_dir) = resolve_local_workspace_dir(&rt, ws_id)
        {
            ws_dir.join(".agentloom").join("handoffs")
        } else {
            let (_, ws_dir) = resolve_primary_workspace(&rt);
            ws_dir
                .map(|d| d.join(".agentloom").join("handoffs"))
                .unwrap_or_else(|| rt.engine.data_dir().join("handoffs"))
        };

        let overwrite_mode = body
            .overwrite_mode
            .unwrap_or(MaterializeOverwriteMode::Overwrite);
        let preferred_origin = body
            .preferred_origin_device
            .filter(|s| !s.trim().is_empty())
            .or(matched_device_id.clone());
        let custom_jsonl = body.custom_jsonl.filter(|s| !s.trim().is_empty());
        let explicit_filename = body.filename.filter(|s| !s.trim().is_empty());
        let candidate_name = explicit_filename
            .clone()
            .or_else(|| matched_meta.map(|m| m.relative_filename.clone()))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("{effective_session_ref}.jsonl"));
        let target_file = target_dir.join(&candidate_name);
        let barrier = if overwrite_mode == MaterializeOverwriteMode::Overwrite {
            check_write_barrier(rt.engine.data_dir(), &target_file)
        } else {
            WriteBarrierStatus::VerifiedStopped
        };

        return match materialize_native_session_jsonl(
            &mut rt.engine,
            NativeMaterializeRequest {
                session_ref: effective_session_ref.clone(),
                preferred_origin_device: preferred_origin.clone(),
                target_dir: target_dir.clone(),
                filename: explicit_filename,
                overwrite_mode,
                path_rewrites: rewrites,
                barrier,
                custom_jsonl,
            },
        ) {
            Ok(res) => {
                if res.written_path.is_some()
                    && let Some(ref aid) = matched_adapter_id
                {
                    let data_dir = rt.engine.data_dir().to_path_buf();
                    clear_pending_ledger_entries(&data_dir, aid, &effective_session_ref);
                } else if matches!(res.outcome, ApplyOutcome::QueuedWaitingExit { .. })
                    && let (Some(aid), Some(ws_id)) = (
                        matched_adapter_id.as_deref(),
                        matched_workspace_id.as_deref(),
                    )
                {
                    let data_dir = rt.engine.data_dir().to_path_buf();
                    let origin = preferred_origin.as_deref().unwrap_or(&rt.profile.device_id);
                    record_pending_status(
                        &data_dir,
                        "queued_running",
                        aid,
                        ws_id,
                        &effective_session_ref,
                        origin,
                        "",
                    );
                }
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
        };
    }

    let target_dir = match body.target_dir.filter(|s| !s.trim().is_empty()) {
        Some(raw) => normalize_user_path(&raw),
        None => {
            if let Some(ref ws_id) = matched_workspace_id
                && let Some(ws_dir) = resolve_local_workspace_dir(&rt, ws_id)
            {
                ws_dir.join(".agentloom").join("handoffs")
            } else {
                let (_, ws_dir) = resolve_primary_workspace(&rt);
                ws_dir
                    .map(|d| d.join(".agentloom").join("handoffs"))
                    .unwrap_or_else(|| rt.engine.data_dir().join("handoffs"))
            }
        }
    };
    let explicit_filename = body.filename.filter(|s| !s.trim().is_empty());
    let handoff_candidate = explicit_filename
        .clone()
        .unwrap_or_else(|| format!("agentloom-handoff-{session_id}.jsonl"));
    let barrier = if body.overwrite_mode == Some(MaterializeOverwriteMode::Overwrite) {
        check_write_barrier(rt.engine.data_dir(), &target_dir.join(&handoff_candidate))
    } else {
        WriteBarrierStatus::VerifiedStopped
    };

    match materialize_session_jsonl(
        &mut rt.engine,
        MaterializeRequest {
            session_id,
            target_dir: target_dir.clone(),
            filename: explicit_filename,
            path_rewrites: rewrites,
            barrier,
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
