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
use loom_core::pipeline::{MaterializedLedgerEntry, SyncBundle, load_materialized_ledger};
use loom_core::policy::is_standalone_workspace_id;
use loom_core::store::AuthorityStore;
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
        return (false, name.trim().to_string());
    }
    if let Some(ws_meta) = bundle_index.by_workspace.get(workspace_id)
        && !ws_meta.workspace_name.trim().is_empty()
    {
        return (false, ws_meta.workspace_name.trim().to_string());
    }
    (false, workspace_id.to_string())
}

pub(super) fn clean_session_summary(raw: &str, session_ref: &str) -> String {
    let raw = raw.trim();
    if !session_ref.is_empty()
        && let Some(summary) = raw
            .strip_prefix(session_ref)
            .and_then(|s| s.strip_prefix(':'))
        && !summary.trim().is_empty()
    {
        return summary.trim().to_string();
    }
    if let Some((prefix, summary)) = raw.split_once(": ")
        && prefix.len() >= 16
        && prefix.bytes().any(|byte| byte.is_ascii_hexdigit())
        && prefix
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
        && !summary.trim().is_empty()
    {
        return summary.trim().to_string();
    }
    raw.to_string()
}

fn load_sync_bundle(store: &AuthorityStore, bundle_id: &str) -> Option<SyncBundle> {
    serde_json::from_slice(&store.read_bundle(bundle_id).ok()?).ok()
}

fn record_session_ref(record: &Value) -> Option<&str> {
    record["sessionRef"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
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
        && let Some(sref) = record_session_ref(&rec)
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
    let summary = clean_session_summary(&h.summary, &session_ref);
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
        "title": summary,
        "workspaceId": h.workspace_id,
        "workspaceName": workspace_name,
        "isStandalone": is_standalone,
        "deviceId": h.device_id,
        "deviceName": device_name,
        "adapterId": h.adapter_id,
        "agentLabel": agent_label,
        "branch": "",
        "syncStage": "authorized_closure_ready",
        "quality": "observed",
        "status": "ready",
        "turnCount": turn_count,
        "summary": summary,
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

fn contains_token_prefix(haystack: &str, prefix: &str) -> bool {
    let mut search_start = 0;
    while let Some(offset) = haystack[search_start..].find(prefix) {
        let idx = search_start + offset;
        let at_boundary = idx == 0
            || !haystack[..idx]
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_ascii_alphanumeric());
        let after = &haystack[idx + prefix.len()..];
        let has_payload = after
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-');
        if at_boundary && has_payload {
            return true;
        }
        search_start = idx + prefix.len();
    }
    false
}

fn has_credential_marker(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let normalized: String = lower
        .chars()
        .map(|ch| {
            if ch == '-' || ch.is_ascii_whitespace() {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let compact: String = lower
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace())
        .collect();
    [
        "authorization",
        "bearer_",
        "cookie",
        "password",
        "passwd",
        "api_key",
        "apikey",
        "private_key",
        "client_secret",
        "clientsecret",
        "secret_access_key",
        "secret_key",
        "secretkey",
        "access_token",
        "accesstoken",
        "refresh_token",
        "refreshtoken",
    ]
    .iter()
    .any(|marker| normalized.contains(marker))
        || [
            "token=",
            "token:",
            "token\":",
            "token':",
            "secret=",
            "secret:",
            "secret\":",
            "secret':",
            "access_key=",
            "access_key:",
        ]
        .iter()
        .any(|marker| compact.contains(marker))
        || [
            "sk-",
            "ghp_",
            "gho_",
            "ghs_",
            "github_pat_",
            "xoxb-",
            "xoxp-",
        ]
        .iter()
        .any(|prefix| contains_token_prefix(&lower, prefix))
        || contains_token_prefix(line, "AKIA")
        || line.split_whitespace().any(|word| {
            word.split_once("://")
                .and_then(|(_, url)| url.split('/').next())
                .and_then(|authority| authority.split_once('@'))
                .is_some_and(|(userinfo, _)| userinfo.contains(':'))
        })
}

fn clean_handoff_text(text: &str) -> String {
    let mut in_private_key = false;
    text.lines()
        .map(str::trim)
        .filter(|line| {
            let starts_key = line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----");
            let ends_key = line.contains("-----END ") && line.contains("PRIVATE KEY-----");
            if starts_key || ends_key {
                in_private_key = starts_key && !ends_key;
                return false;
            }
            !in_private_key && !line.starts_with("```") && !has_credential_marker(line)
        })
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_conversation_message(value: &Value) -> bool {
    ["type", "role"].iter().all(|key| {
        value[*key].as_str().is_none_or(|kind| {
            let lower = kind.to_ascii_lowercase();
            ![
                "tool",
                "function",
                "reasoning",
                "thinking",
                "system",
                "developer",
            ]
            .iter()
            .any(|prefix| lower.starts_with(prefix))
        })
    })
}

fn conversation_role(value: &Value) -> Option<&'static str> {
    let role = ["role", "sender", "author", "type"]
        .iter()
        .find_map(|key| value[*key].as_str());
    match role.map(str::to_ascii_lowercase).as_deref() {
        Some("user" | "human" | "user_message") => Some("user"),
        Some("assistant" | "model" | "assistant_message") => Some("assistant"),
        None if value["prompt"].is_string() => Some("user"),
        _ => None,
    }
}

fn conversation_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => (!text.trim().is_empty()).then(|| text.clone()),
        Value::Array(parts) => {
            let joined = parts
                .iter()
                .filter(|item| {
                    item["type"].as_str().is_none_or(|kind| {
                        matches!(
                            kind.to_ascii_lowercase().as_str(),
                            "text" | "input_text" | "output_text"
                        )
                    })
                })
                .filter_map(conversation_text)
                .collect::<Vec<_>>()
                .join("\n");
            (!joined.trim().is_empty()).then_some(joined)
        }
        Value::Object(_) if is_conversation_message(value) => {
            ["content", "text", "message", "prompt"]
                .iter()
                .find_map(|key| conversation_text(&value[*key]))
        }
        _ => None,
    }
}

fn recent_conversation(raw_jsonl: &str) -> Vec<(&'static str, String)> {
    let mut turns: Vec<_> = raw_jsonl
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(is_conversation_message)
        .filter_map(|record| {
            [
                &record,
                &record["message"],
                &record["payload"],
                &record["data"],
                &record["item"],
            ]
            .into_iter()
            .filter(|message| is_conversation_message(message))
            .find_map(|message| {
                let role = conversation_role(message)?;
                let mut text = clean_handoff_text(&conversation_text(message)?);
                if text.is_empty() {
                    return None;
                }
                let mut indices = text.char_indices();
                if let Some((end, _)) = indices.nth(279)
                    && indices.next().is_some()
                {
                    text.truncate(end);
                    text.truncate(text.trim_end().len());
                    text.push('…');
                }
                Some((role, text))
            })
        })
        .take(12)
        .collect();
    turns.reverse();
    turns
}

fn handoff_items(record: &Value, field: &str) -> Vec<String> {
    record[field]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["text"].as_str())
        .map(clean_handoff_text)
        .filter(|text| !text.is_empty())
        .collect()
}

fn strip_role_prefix(text: &str) -> &str {
    [
        "[user] ",
        "[human] ",
        "[assistant] ",
        "[model] ",
        "[unknown] ",
    ]
    .iter()
    .find_map(|prefix| text.strip_prefix(prefix))
    .unwrap_or(text)
}

fn is_new_highlight(text: &str, goal: &str) -> bool {
    let text = strip_role_prefix(text);
    !text.is_empty() && text != goal
}

fn append_handoff_section(
    markdown: &mut String,
    heading: &str,
    items: impl IntoIterator<Item = impl AsRef<str>>,
) {
    markdown.push_str(&format!("\n## {heading}\n\n"));
    let mut items = items.into_iter().peekable();
    if items.peek().is_none() {
        markdown.push_str("None recorded.\n");
    }
    for item in items {
        markdown.push_str("- ");
        markdown.push_str(item.as_ref());
        markdown.push('\n');
    }
}

pub(super) async fn get_session_handoff(
    State(state): State<AppState>,
    AxumPath(session_id): AxumPath<String>,
) -> Json<Value> {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let hits = rt
        .engine
        .catalog
        .find_by_record_or_session_ref(&session_id)
        .unwrap_or_default();
    let hit = hits
        .iter()
        .find(|h| h.record_id == session_id)
        .or_else(|| hits.iter().find(|h| h.kind == "SessionDigest"))
        .or_else(|| hits.first());
    let (ws, cp, kind, record_id) = hit
        .map(|h| {
            (
                h.workspace_id.as_str(),
                h.checkpoint_ref.as_str(),
                h.kind.as_str(),
                h.record_id.as_str(),
            )
        })
        .unwrap_or(("default-workspace", "cp-none", "SessionDigest", &session_id));
    let record = hit
        .and_then(|h| {
            rt.engine
                .catalog
                .get_uhl_record(&h.workspace_id, &h.checkpoint_ref, &h.kind, &h.record_id)
                .ok()
                .flatten()
        })
        .unwrap_or(Value::Null);
    let bundle_index = get_or_build_bundle_metadata_index(&mut rt);
    let session_ref = record_session_ref(&record)
        .or_else(|| bundle_index.by_record_id.get(record_id).map(String::as_str))
        .unwrap_or(&session_id);
    let (_, workspace_name) = resolve_workspace_display_name(&rt, ws, &bundle_index);
    let clean_goal = record
        .pointer("/goal/text")
        .and_then(Value::as_str)
        .map(|goal| clean_handoff_text(&clean_session_summary(goal, session_ref)))
        .filter(|goal| !goal.is_empty())
        .or_else(|| {
            let summary = &hit?.summary;
            let goal = clean_handoff_text(&clean_session_summary(summary, session_ref));
            (!goal.is_empty()).then_some(goal)
        })
        .unwrap_or_else(|| {
            if hit.is_some() {
                "Session handoff"
            } else {
                "No session record found"
            }
            .to_string()
        });
    let recent = hit
        .and_then(|h| load_sync_bundle(&rt.engine.store, &format!("{ws}__{}__{cp}", h.adapter_id)))
        .and_then(|bundle| {
            bundle
                .raw_sessions
                .into_iter()
                .find(|raw| raw.session_ref == session_ref)
        })
        .map(|raw| recent_conversation(&raw.raw_jsonl))
        .unwrap_or_default();
    let mut highlights = handoff_items(&record, "decisions");
    highlights.retain(|text| is_new_highlight(text, &clean_goal));
    if highlights.is_empty() {
        for (_, text) in &recent {
            if is_new_highlight(text, &clean_goal) && !highlights.contains(text) {
                highlights.push(text.clone());
                if highlights.len() == 3 {
                    break;
                }
            }
        }
    }
    let mut open_tasks = Vec::new();
    for item in handoff_items(&record, "unresolved")
        .into_iter()
        .chain(handoff_items(&record, "openTasks"))
    {
        if !open_tasks.contains(&item) {
            open_tasks.push(item);
        }
    }
    let workspace_label = if workspace_name.is_empty() {
        "Unassigned"
    } else {
        &workspace_name
    };
    let mut markdown =
        format!("# {clean_goal}\n\n- Workspace: {workspace_label}\n- Checkpoint: {cp}\n");
    let highlights_subset_of_recent = !recent.is_empty()
        && highlights.iter().all(|item| {
            recent
                .iter()
                .any(|(_, text)| text == strip_role_prefix(item))
        });
    if !highlights_subset_of_recent {
        append_handoff_section(&mut markdown, "Highlights", &highlights);
    }
    append_handoff_section(
        &mut markdown,
        "Recent Conversation",
        recent
            .iter()
            .map(|(role, text)| format!("**{role}:** {text}")),
    );
    append_handoff_section(&mut markdown, "Open Tasks", &open_tasks);
    let uri = format!("agentloom://workspace/{ws}/handoff/{cp}/{kind}/{record_id}");
    Json(json!({
        "sessionId": session_id,
        "workspaceId": ws,
        "workspaceName": workspace_name,
        "checkpointRef": cp,
        "mcpResourceUri": uri,
        "completeness": "complete",
        "quality": "observed",
        "markdown": markdown,
        "jsonPayload": {
            "version": "1.0",
            "kind": "SessionDigest",
            "workspaceId": ws,
            "checkpointRef": cp,
            "sessionId": session_id,
            "branch": "",
            "highlights": highlights,
            "openTasks": open_tasks,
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

#[cfg(test)]
mod tests {
    use super::*;
    use loom_core::catalog::BatchPublishMeta;
    use loom_core::pipeline::RawSessionPayload;
    use loom_core::store::{CaptureQuality, CheckpointManifest};
    use loom_core::uhl::{UhlBatch, seal_uhl_record};

    #[test]
    fn strips_known_and_legacy_session_prefixes_without_removing_real_titles() {
        assert_eq!(
            clean_session_summary(" s-alpha: Title ", "s-alpha"),
            "Title"
        );
        assert_eq!(
            clean_session_summary("41ed8411-6089-4d80-9a3b-327ae24bd374: Title", "s-alpha"),
            "Title"
        );
        assert_eq!(
            clean_session_summary(" Topic: note ", "s-alpha"),
            "Topic: note"
        );
        assert_eq!(
            clean_session_summary(" 41ed8411-6089-4d80-9a3b-327ae24bd374: ", "other"),
            "41ed8411-6089-4d80-9a3b-327ae24bd374:"
        );
        assert_eq!(clean_session_summary(" s-alpha: ", "s-alpha"), "s-alpha:");
    }

    #[test]
    fn bounds_and_cleans_recent_conversation() {
        let raw_jsonl = (0..14)
            .map(|i| json!({"role":"user", "content":format!("Turn {i}")}).to_string())
            .chain([
                json!({"type":"TOOL_RESULT", "payload":{"role":"assistant","text":"Tool noise"}}).to_string(),
                json!({"role":"SYSTEM", "content":"System noise"}).to_string(),
                json!({"role":"assistant", "content":"  \n  "}).to_string(),
                json!({"role":"assistant", "content":[], "text":"Sibling fallback"}).to_string(),
                json!({"role":"assistant", "content":[
                    {"type":"tool_use", "text":"More tool noise"},
                    {"type":"TEXT", "text":concat!(
                        "First line\n\n",
                        "API key: fixture-value\n",
                        "token = xyz\n",
                        "secret : abc\n",
                        "AWS_SECRET_ACCESS_KEY=fixture-aws\n",
                        "Bearer\tfixture-bearer\n",
                        "prefix -----BEGIN PRIVATE KEY-----\n",
                        "fixture-key-body\n",
                        "-----END PRIVATE KEY----- suffix\n",
                        "inline -----BEGIN RSA PRIVATE KEY----- fixture-inline -----END RSA PRIVATE KEY-----\n",
                        "use ghp_fixturetoken here\n",
                        "use sk-fixture-val here\n",
                        "use AKIA12345678 here\n",
                        "Check task-list and saki notes\n",
                        "Last line"
                    )}
                ]}).to_string(),
                json!({"payload":{"role":"assistant", "content":[{"type":"Output_Text","text":"界".repeat(300)}]}}).to_string(),
            ])
            .collect::<Vec<_>>()
            .join("\n");
        let turns = recent_conversation(&raw_jsonl);
        assert_eq!(turns.len(), 12);
        assert_eq!(turns[0], ("user", "Turn 5".into()));
        assert_eq!(turns[9], ("assistant", "Sibling fallback".into()));
        assert_eq!(
            turns[10],
            (
                "assistant",
                "First line Check task-list and saki notes Last line".into()
            )
        );
        assert_eq!(turns[11], ("assistant", format!("{}…", "界".repeat(279))));
        assert!(!is_new_highlight("[unknown] Same goal", "Same goal"));
        assert!(is_new_highlight("[unknown] Distinct note", "Same goal"));
        assert_eq!(
            handoff_items(
                &json!({"openTasks":[{"text":"  Check results  "},{"text":" "}]}),
                "openTasks"
            ),
            ["Check results"]
        );
    }

    #[tokio::test]
    async fn handoff_and_catalog_use_bundle_content_and_workspace_name() {
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::open(&super::super::DaemonConfig {
            data_dir: temp.path().to_path_buf(),
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            enable_webui: false,
            webui_dist: None,
            device_name: "Fixture device".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();
        let provenance =
            json!({"sourceRef":"fixture", "origin":"observed", "completeness":"complete"});
        let record = seal_uhl_record(json!({
            "kind":"SessionDigest", "version":"1.0", "workspaceId":"sample", "checkpointRef":"cp-fixture",
            "derivation":{"recipeId":"fixture", "recipeVersion":"1.0.0", "policyRef":"fixture"},
            "completeness":"complete", "provenance":[provenance], "sessionRef":"s-fixture", "branchHeads":[],
            "goal":{"text":"Read actual handoff", "provenance":provenance},
            "decisions":[
                {"text":"[user] Read actual handoff", "provenance":provenance},
                {"text":"[unknown] Read actual handoff", "provenance":provenance}
            ],
            "taskRefs":[], "evidence":[],
            "unresolved":[{"text":"Verify handoff sync", "provenance":provenance}],
            "privacyLabels":["workspace"]
        })).unwrap();
        let record_id = record["id"].as_str().unwrap().to_string();
        let now = Utc::now();
        let bundle_id = "sample__test-adapter__cp-fixture";
        let raw_jsonl = [
            json!({"role":"user", "text":"Read actual handoff"}).to_string(),
            json!({"message":{"role":"assistant", "content":"The notes were updated."}})
                .to_string(),
            json!({"role":"user", "text":"Second follow-up"}).to_string(),
            json!({"role":"assistant", "text":"Third follow-up"}).to_string(),
            json!({"role":"user", "text":"Fourth follow-up"}).to_string(),
        ]
        .join("\n");
        let path_record = seal_uhl_record(json!({
            "kind":"SessionDigest", "version":"1.0", "workspaceId":"nco", "checkpointRef":"cp-nco",
            "derivation":{"recipeId":"fixture", "recipeVersion":"1.0.0", "policyRef":"fixture"},
            "completeness":"complete", "provenance":[provenance], "sessionRef":"s-nco", "branchHeads":[],
            "goal":{"text":"Prepare nco plan", "provenance":provenance},
            "decisions":[{"text":"Use deterministic index cache", "provenance":provenance}],
            "taskRefs":[], "evidence":[], "unresolved":[], "privacyLabels":["workspace"]
        })).unwrap();
        let nco_bundle_id = "nco__test-adapter__cp-nco";
        let nco_raw_jsonl = json!({"role":"user", "text":"Prepare nco plan"}).to_string();
        {
            let mut rt = state.runtime.lock().unwrap();
            rt.engine
                .activate_adapter_yaml(
                    "version: 1\nkind: Adapter\nid: test-adapter\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n",
                )
                .unwrap();
            let device_id = rt.profile.device_id.clone();
            let bundle = SyncBundle {
                version: 1,
                bundle_id: bundle_id.into(),
                workspace_id: "sample".into(),
                checkpoint_ref: "cp-fixture".into(),
                adapter_id: "test-adapter".into(),
                origin_device: device_id.clone(),
                published_at: now,
                manifest: CheckpointManifest {
                    checkpoint_ref: "cp-fixture".into(),
                    workspace_id: "sample".into(),
                    parent_checkpoints: vec![],
                    branch_id: "fixture".into(),
                    capture_quality: CaptureQuality::Observed,
                    session_frontier: vec![],
                    required_refs: vec![],
                    optional_refs: vec![],
                    env_fingerprint_ref: None,
                    created_at: now,
                },
                uhl_batch: UhlBatch {
                    workspace_id: "sample".into(),
                    checkpoint_ref: "cp-fixture".into(),
                    records: vec![record],
                },
                env_fingerprint: None,
                raw_sessions: vec![RawSessionPayload {
                    session_ref: "s-fixture".into(),
                    workspace_id: "sample".into(),
                    workspace_name: "示例sample".into(),
                    workspace_path: None,
                    repo_fingerprint: None,
                    relative_filename: "fixture.jsonl".into(),
                    relative_path: vec![],
                    content_digest: loom_core::store::sha256_prefixed(raw_jsonl.as_bytes()),
                    raw_jsonl,
                    raw_truncated: false,
                    turn_count: 5,
                }],
            };
            let nco_bundle = SyncBundle {
                version: 1,
                bundle_id: nco_bundle_id.into(),
                workspace_id: "nco".into(),
                checkpoint_ref: "cp-nco".into(),
                adapter_id: "test-adapter".into(),
                origin_device: device_id.clone(),
                published_at: now,
                manifest: CheckpointManifest {
                    checkpoint_ref: "cp-nco".into(),
                    workspace_id: "nco".into(),
                    parent_checkpoints: vec![],
                    branch_id: "fixture".into(),
                    capture_quality: CaptureQuality::Observed,
                    session_frontier: vec![],
                    required_refs: vec![],
                    optional_refs: vec![],
                    env_fingerprint_ref: None,
                    created_at: now,
                },
                uhl_batch: UhlBatch {
                    workspace_id: "nco".into(),
                    checkpoint_ref: "cp-nco".into(),
                    records: vec![path_record],
                },
                env_fingerprint: None,
                raw_sessions: vec![RawSessionPayload {
                    session_ref: "s-nco".into(),
                    workspace_id: "nco".into(),
                    workspace_name: "nco".into(),
                    workspace_path: Some("/Users/alice/准备nco".into()),
                    repo_fingerprint: None,
                    relative_filename: "nco.jsonl".into(),
                    relative_path: vec![],
                    content_digest: loom_core::store::sha256_prefixed(nco_raw_jsonl.as_bytes()),
                    raw_jsonl: nco_raw_jsonl,
                    raw_truncated: false,
                    turn_count: 1,
                }],
            };
            for b in [&bundle, &nco_bundle] {
                rt.engine
                    .catalog
                    .publish_uhl_batch(
                        &b.uhl_batch,
                        &BatchPublishMeta {
                            adapter_id: "test-adapter".into(),
                            device_id: device_id.clone(),
                            published_at: now,
                        },
                    )
                    .unwrap();
                rt.engine
                    .store
                    .write_outbox_bundle(&b.bundle_id, &serde_json::to_vec(b).unwrap())
                    .unwrap();
            }
        }
        let Json(cold_routes) = super::super::routes::get_routes(
            State(state.clone()),
            Query(super::super::routes::RoutesQuery::default()),
        )
        .await;
        let Json(handoff) =
            get_session_handoff(State(state.clone()), AxumPath("s-fixture".into())).await;
        assert_eq!(handoff["workspaceName"], "示例sample");
        assert_eq!(handoff["jsonPayload"]["branch"], "");
        assert_eq!(
            handoff["jsonPayload"]["highlights"],
            json!([
                "The notes were updated.",
                "Second follow-up",
                "Third follow-up"
            ])
        );
        assert_eq!(
            handoff["jsonPayload"]["openTasks"],
            json!(["Verify handoff sync"])
        );
        assert_eq!(
            handoff["mcpResourceUri"],
            format!("agentloom://workspace/sample/handoff/cp-fixture/SessionDigest/{record_id}")
        );
        let markdown = handoff["markdown"].as_str().unwrap();
        assert!(markdown.starts_with("# Read actual handoff\n\n- Workspace: 示例sample"));
        assert!(!markdown.contains("## Highlights"));
        assert!(markdown.contains("## Recent Conversation\n\n- **user:** Read actual handoff\n- **assistant:** The notes were updated."));
        assert!(markdown.contains("## Open Tasks\n\n- Verify handoff sync\n"));

        let Json(nco_handoff) =
            get_session_handoff(State(state.clone()), AxumPath("s-nco".into())).await;
        assert_eq!(nco_handoff["workspaceName"], "准备nco");
        let nco_markdown = nco_handoff["markdown"].as_str().unwrap();
        assert!(nco_markdown.contains("## Highlights\n\n- Use deterministic index cache\n"));

        let Json(warm_routes) = super::super::routes::get_routes(
            State(state),
            Query(super::super::routes::RoutesQuery::default()),
        )
        .await;
        for routes in [cold_routes, warm_routes] {
            let workspaces = routes["catalogs"][0]["apps"][0]["workspaces"]
                .as_array()
                .unwrap();
            let sample_ws = workspaces
                .iter()
                .find(|w| w["workspaceId"] == "sample")
                .unwrap();
            assert_eq!(sample_ws["workspaceName"], "示例sample");
            assert_eq!(sample_ws["sessions"][0]["title"], "Read actual handoff");
            let nco_ws = workspaces
                .iter()
                .find(|w| w["workspaceId"] == "nco")
                .unwrap();
            assert_eq!(nco_ws["workspaceName"], "准备nco");
            assert_eq!(nco_ws["sessions"][0]["title"], "Prepare nco plan");
        }
    }
}
