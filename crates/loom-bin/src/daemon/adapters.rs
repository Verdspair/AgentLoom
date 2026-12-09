use std::path::Path;

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::Utc;
use loom_adapter::{
    ApplyRequest, Candidate, Finding, FindingKind, PolicyCaps, RootBinding, RootKind,
    SCHEMA_DIALECT, SCHEMA_VERSION, ScanLimits, Scope, SignalCode, adapter_schema_digest,
    adapter_schema_json, inspect_directory, parse_adapter_yaml,
};
use loom_core::engine::{AdapterSyncScope, DryRunLayerOptions};
use loom_core::env_coord::WorkspaceSyncMode;
use loom_core::event_bus::LoomEventKind;
use loom_core::pipeline::SyncPipeline;
use loom_core::uhl::format_utc_millis;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::AppState;
use super::policies;
use crate::local_preview::{discover_local_apps, preview_app_scope};
use crate::state_io::normalize_user_path;

fn capture_adapter_immediately(rt: &mut super::DaemonRuntime, adapter_id: &str) {
    let (active_ws_id, active_ws_dir) = super::resolve_primary_workspace(rt);
    let dev_id = rt.profile.device_id.clone();
    let mode = rt
        .workspace_modes
        .get(&active_ws_id)
        .copied()
        .unwrap_or(WorkspaceSyncMode::HistoryOnly);
    let _ = SyncPipeline::capture_adapter(
        &mut rt.engine,
        &active_ws_id,
        adapter_id,
        &dev_id,
        mode,
        active_ws_dir.as_deref(),
    );
    let _ = SyncPipeline::ingest_inbox(&mut rt.engine);
    rt.bundle_index_cache = None;
}

fn derive_slug_from_dir(dir: &Path) -> String {
    let raw = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("custom-agent")
        .trim_start_matches('.');
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            out.push(lower);
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() || !trimmed.as_bytes()[0].is_ascii_lowercase() {
        format!(
            "tool-{}",
            if trimmed.is_empty() {
                "custom"
            } else {
                &trimmed
            }
        )
    } else {
        trimmed
    }
}

fn describe_finding_selectors(finding: &Finding) -> Vec<String> {
    if let Some(ref existing) = finding.safe_selectors
        && !existing.is_empty()
    {
        return existing.clone();
    }
    let mut items = Vec::new();
    for sig in &finding.signals {
        let label = match (sig.code, sig.count) {
            (SignalCode::CompleteRecords, Some(n)) => format!("textLog · {n} records sampled"),
            (SignalCode::CompleteRecords, None) => "textLog".to_string(),
            (SignalCode::OrdinaryTable, Some(n)) => format!("sqlite · {n} tables"),
            (SignalCode::OrdinaryTable, None) => "sqlite".to_string(),
            (SignalCode::SafeColumns, Some(n)) => format!("{n} safe columns"),
            (SignalCode::SafeColumns, None) => "safe columns".to_string(),
            (SignalCode::LocalWorktree, _) => "local git worktree".to_string(),
            (SignalCode::ReadLimited, _) => "partial scan (size/time limit)".to_string(),
            (SignalCode::FormatUnknown, _) => "unrecognized format".to_string(),
        };
        items.push(label);
    }
    if items.is_empty() {
        items.push(match finding.kind {
            FindingKind::TextLog => "textLog".to_string(),
            FindingKind::SqliteSlice => "sqliteSlice".to_string(),
            FindingKind::WorkspaceAssets => "workspaceAssets".to_string(),
            FindingKind::Unknown => "unknown".to_string(),
        });
    }
    items
}

fn build_suggested_yaml(dir: &Path, findings: &[Finding]) -> String {
    let adapter_id = derive_slug_from_dir(dir);
    let root_id = format!("data-{adapter_id}");
    let root_id = if root_id.len() > 64 {
        root_id[..64].trim_end_matches('-').to_string()
    } else {
        root_id
    };
    let has_text = findings.iter().any(|f| f.kind == FindingKind::TextLog);
    let has_workspace = findings
        .iter()
        .any(|f| f.kind == FindingKind::WorkspaceAssets);
    if has_text || !has_workspace {
        format!(
            "version: 1\nkind: Adapter\nid: {adapter_id}\nroots:\n  {root_id}: agentData\nsources:\n  session-log:\n    kind: textLog\n    encoding: utf8-lines\n    rootId: {root_id}\n    glob:\n      - '**'\n      - '*.jsonl'\noptions:\n  retain:\n    rollbackSnapshots: 10\n  handoffEnabled: true\n"
        )
    } else {
        format!(
            "version: 1\nkind: Adapter\nid: {adapter_id}\nroots:\n  {root_id}: workspace\nsources:\n  workspace-files:\n    kind: workspaceAssets\n    rootId: {root_id}\n    base:\n      rootId: {root_id}\n      segments: []\n    include:\n      - '**'\n      - '*.md'\noptions:\n  retain:\n    rollbackSnapshots: 10\n  handoffEnabled: true\n"
        )
    }
}

pub(super) async fn get_adapters(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let adapters: Vec<Value> = rt
        .engine
        .active_adapters()
        .values()
        .map(|entry| {
            let parsed = parse_adapter_yaml(&entry.config_yaml).ok();
            let source_count = parsed
                .as_ref()
                .map(|p| p.document.sources.len())
                .unwrap_or(1);
            let data_dir = parsed
                .as_ref()
                .and_then(|p| {
                    p.document
                        .roots
                        .keys()
                        .find_map(|root_id| rt.engine.root_binding(root_id))
                })
                .or_else(|| rt.engine.root_binding("agentdata"))
                .map(|b| b.local_directory.to_string_lossy().to_string());
            let scope = rt
                .engine
                .adapter_scope(&entry.adapter_id)
                .cloned()
                .unwrap_or_else(|| AdapterSyncScope::all_for(&entry.adapter_id));
            let display_name = scope
                .display_name
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| entry.adapter_id.clone());
            json!({
                "id": entry.adapter_id,
                "displayName": display_name,
                "revision": entry.revision,
                "blocks": ["TextLogBlock", "UhlHandoffBlock"],
                "sourceCount": source_count,
                "state": "active",
                "fingerprint": entry.revision,
                "updatedAt": format_utc_millis(entry.activated_at),
                "configYaml": entry.config_yaml,
                "dataDir": data_dir,
                "syncScope": {
                    "mode": scope.mode,
                    "includeWorkspaces": scope.include_workspaces,
                    "includeSessions": scope.include_sessions,
                    "includeStandalone": scope.include_standalone
                }
            })
        })
        .collect();
    Json(json!({
        "mcpStatus": {
            "ready": true,
            "transport": "stdio",
            "commandTemplate": "loom mcp --mode adapter",
            "enabledTools": ["discover_local_apps", "preview_app_scope", "inspect_agent_dir", "get_adapter_schema", "dry_run_adapter", "propose_adapter"],
            "lastToolCallSummary": null
        },
        "adapters": adapters,
        "drafts": []
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SyncScopeInput {
    #[serde(default = "default_scope_mode_input")]
    mode: String,
    #[serde(default)]
    include_workspaces: Vec<String>,
    #[serde(default)]
    include_sessions: Vec<String>,
    #[serde(default = "default_true_input")]
    include_standalone: bool,
    #[serde(default)]
    display_name: Option<String>,
}

fn default_scope_mode_input() -> String {
    "all".to_string()
}

fn default_true_input() -> bool {
    true
}

fn validate_sync_scope(scope: &SyncScopeInput) -> Result<(), &'static str> {
    if scope.mode == "selected"
        && scope.include_workspaces.is_empty()
        && !scope.include_standalone
        && scope.include_sessions.is_empty()
    {
        return Err("Select at least one workspace or session, or switch to sync all");
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SaveAdapterPayload {
    config_yaml: String,
    agent_data_dir: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    sync_scope: Option<SyncScopeInput>,
}

pub(super) async fn post_adapters_save(
    State(state): State<AppState>,
    Json(body): Json<SaveAdapterPayload>,
) -> impl IntoResponse {
    if let Some(ref scope_in) = body.sync_scope
        && let Err(err) = validate_sync_scope(scope_in)
    {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": err })));
    }
    let (response, saved) = {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        if let Some(raw_dir) = body.agent_data_dir.filter(|s| !s.trim().is_empty()) {
            let dir = normalize_user_path(&raw_dir);
            let mut bound_any = false;
            if let Ok(parsed) = parse_adapter_yaml(&body.config_yaml) {
                for (root_id, root_kind) in &parsed.document.roots {
                    if *root_kind == RootKind::AgentData || *root_kind == RootKind::Workspace {
                        rt.engine.bind_root(
                            root_id.clone(),
                            RootBinding {
                                kind: *root_kind,
                                local_directory: dir.clone(),
                            },
                        );
                        bound_any = true;
                    }
                }
            }
            if !bound_any {
                rt.engine.bind_root(
                    "agentdata",
                    RootBinding {
                        kind: RootKind::AgentData,
                        local_directory: dir,
                    },
                );
            }
        }
        match rt.engine.activate_adapter_yaml(&body.config_yaml) {
            Ok(entry) => {
                let next_display = body
                    .display_name
                    .or_else(|| {
                        body.sync_scope
                            .as_ref()
                            .and_then(|s| s.display_name.clone())
                    })
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let local_id = rt.profile.device_id.clone();
                let local_name = rt.profile.device_name.clone();
                if let Some(scope_in) = body.sync_scope {
                    let mode = if scope_in.mode == "selected" {
                        "selected".to_string()
                    } else {
                        "all".to_string()
                    };
                    let _ = rt.engine.set_synced_adapter_scope(
                        &local_id,
                        &local_id,
                        &local_name,
                        AdapterSyncScope {
                            adapter_id: entry.adapter_id.clone(),
                            display_name: next_display,
                            mode,
                            include_workspaces: scope_in.include_workspaces,
                            include_sessions: scope_in.include_sessions,
                            include_standalone: scope_in.include_standalone,
                        },
                    );
                    capture_adapter_immediately(&mut rt, &entry.adapter_id);
                    let _ =
                        SyncPipeline::reconcile_catalog_with_policies(&mut rt.engine, &local_id);
                } else if let Some(dn) = next_display {
                    let mut existing = rt
                        .engine
                        .adapter_scope(&entry.adapter_id)
                        .cloned()
                        .unwrap_or_else(|| AdapterSyncScope::all_for(&entry.adapter_id));
                    existing.display_name = Some(dn);
                    let _ = rt.engine.set_synced_adapter_scope(
                        &local_id,
                        &local_id,
                        &local_name,
                        existing,
                    );
                    capture_adapter_immediately(&mut rt, &entry.adapter_id);
                }
                (
                    (
                        StatusCode::OK,
                        Json(json!({
                            "operationId": format!("save-{}", Uuid::new_v4()),
                            "adapterId": entry.adapter_id,
                            "revision": entry.revision,
                            "previousRevision": null,
                            "state": "active",
                            "replayed": false
                        })),
                    ),
                    true,
                )
            }
            Err(err) => (
                (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": err.to_string()})),
                ),
                false,
            ),
        }
    };
    if saved {
        tokio::join!(
            policies::push_mesh_policies_to_peers(&state, None),
            policies::push_catalog_summary_to_peers(&state),
        );
    }
    response
}

pub(super) async fn get_adapters_schema() -> Json<Value> {
    Json(json!({
        "schemaVersion": SCHEMA_VERSION,
        "schemaDialect": SCHEMA_DIALECT,
        "schemaDigest": adapter_schema_digest(),
        "schema": adapter_schema_json()
    }))
}

pub(super) async fn post_adapters_discover_apps() -> Json<Value> {
    let apps = tokio::task::spawn_blocking(discover_local_apps)
        .await
        .unwrap_or_default();
    Json(json!({ "apps": apps }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct InspectPayload {
    directory_path: String,
}

pub(super) async fn post_adapters_preview_scope(
    Json(body): Json<InspectPayload>,
) -> impl IntoResponse {
    let raw = body.directory_path;
    match tokio::task::spawn_blocking(move || preview_app_scope(&raw)).await {
        Ok(Ok(preview)) => (StatusCode::OK, Json(json!(preview))),
        Ok(Err(err)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("preview task failed: {err}") })),
        ),
    }
}

pub(super) async fn put_adapter_scope(
    State(state): State<AppState>,
    AxumPath(adapter_id): AxumPath<String>,
    Json(body): Json<SyncScopeInput>,
) -> impl IntoResponse {
    if let Err(err) = validate_sync_scope(&body) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": err })));
    }
    let result = {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        if !rt.engine.active_adapters().contains_key(&adapter_id) {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "adapter not found" })),
            );
        }
        let existing_name = rt
            .engine
            .adapter_scope(&adapter_id)
            .and_then(|s| s.display_name.clone());
        let next_name = body
            .display_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or(existing_name);
        let scope = AdapterSyncScope {
            adapter_id: adapter_id.clone(),
            display_name: next_name,
            mode: if body.mode == "selected" {
                "selected".to_string()
            } else {
                "all".to_string()
            },
            include_workspaces: body.include_workspaces,
            include_sessions: body.include_sessions,
            include_standalone: body.include_standalone,
        };
        let local_id = rt.profile.device_id.clone();
        let local_name = rt.profile.device_name.clone();
        match rt
            .engine
            .set_synced_adapter_scope(&local_id, &local_id, &local_name, scope.clone())
        {
            Ok(()) => {
                capture_adapter_immediately(&mut rt, &adapter_id);
                let _ = SyncPipeline::reconcile_catalog_with_policies(&mut rt.engine, &local_id);
                Ok(scope)
            }
            Err(err) => Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": err.to_string() })),
            )),
        }
    };
    match result {
        Ok(scope) => {
            tokio::join!(
                policies::push_mesh_policies_to_peers(&state, None),
                policies::push_catalog_summary_to_peers(&state),
            );
            (StatusCode::OK, Json(json!(scope)))
        }
        Err(err_resp) => err_resp,
    }
}

pub(super) async fn post_adapters_inspect(
    State(state): State<AppState>,
    Json(body): Json<InspectPayload>,
) -> impl IntoResponse {
    let raw_trimmed = body.directory_path.trim();
    if raw_trimmed.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "directory path cannot be empty", "issues": []})),
        );
    }
    let dir = normalize_user_path(raw_trimmed);
    let scan_dir = dir.clone();
    let inspect_outcome =
        tokio::task::spawn_blocking(move || inspect_directory(&scan_dir, &ScanLimits::default()))
            .await;

    let res = match inspect_outcome {
        Ok(Ok(res)) => res,
        Ok(Err(err)) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": err.to_string(),
                    "issues": [err.issue()]
                })),
            );
        }
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": format!("inspection task failed: {err}"), "issues": []})),
            );
        }
    };

    let suggested_yaml = build_suggested_yaml(&dir, &res.findings);
    let derived_root_id = format!("data-{}", derive_slug_from_dir(&dir));
    let derived_root_id = if derived_root_id.len() > 64 {
        derived_root_id[..64].trim_end_matches('-').to_string()
    } else {
        derived_root_id
    };
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        rt.engine.bind_root(
            derived_root_id,
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: dir,
            },
        );
    }

    let findings: Vec<Value> = res
        .findings
        .iter()
        .map(|f| {
            let rec_block = match f.kind {
                FindingKind::SqliteSlice => "SqliteSliceBlock",
                FindingKind::WorkspaceAssets => "WorkspaceAssetBlock",
                FindingKind::TextLog => "TextLogBlock",
                FindingKind::Unknown => "UhlHandoffBlock",
            };
            json!({
                "findingId": f.finding_id,
                "kind": f.kind,
                "confidence": f.confidence,
                "capabilities": f.capabilities,
                "signals": f.signals,
                "fingerprint": f.fingerprint,
                "safeSelectors": describe_finding_selectors(f),
                "recommendedBlock": rec_block
            })
        })
        .collect();
    let denied: Vec<Value> = res
        .denied_categories
        .iter()
        .map(|cat| {
            json!({
                "category": cat,
                "reason": "Excluded by default filter",
                "hardDeny": false
            })
        })
        .collect();
    (
        StatusCode::OK,
        Json(json!({
            "inspectionId": res.inspection_id,
            "expiresAt": format_utc_millis(res.expires_at),
            "rootLabels": res.root_labels,
            "completeness": res.completeness,
            "findings": findings,
            "deniedCategories": denied,
            "suggestedYaml": suggested_yaml
        })),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ValidatePayload {
    config_yaml: String,
    base_revision: Option<String>,
}

pub(super) async fn post_adapters_validate(
    State(state): State<AppState>,
    Json(body): Json<ValidatePayload>,
) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let scope = Scope {
        workspace_id: "default-workspace".into(),
        device_id: rt.profile.device_id.clone(),
    };
    let cand = Candidate {
        api_version: 1,
        scope: scope.clone(),
        config_yaml: body.config_yaml,
        base_revision: body.base_revision,
        inspection_id: None,
    };
    let env = rt.engine.validate_adapter(&cand, scope);
    let (valid, digest, base_rev) = match env.result {
        Some(r) => (r.valid, r.config_digest, r.base_revision),
        None => (false, None, None),
    };
    Json(json!({
        "valid": valid,
        "configDigest": digest,
        "baseRevision": base_rev,
        "issues": env.issues
    }))
}

pub(super) async fn post_adapters_dry_run(
    State(state): State<AppState>,
    Json(body): Json<ValidatePayload>,
) -> Json<Value> {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let scope = Scope {
        workspace_id: "default-workspace".into(),
        device_id: rt.profile.device_id.clone(),
    };
    let cand = Candidate {
        api_version: 1,
        scope: scope.clone(),
        config_yaml: body.config_yaml,
        base_revision: body.base_revision.clone(),
        inspection_id: None,
    };
    let env = rt.engine.dry_run_adapter(
        &cand,
        scope,
        &DryRunLayerOptions::default(),
        &PolicyCaps::default(),
        &ScanLimits::default(),
    );
    match env.result {
        Some(res) => Json(json!({
            "adapterId": res.adapter_id,
            "baseRevision": res.base_revision,
            "configDigest": res.config_digest,
            "planId": res.plan_id,
            "expiresAt": format_utc_millis(res.expires_at.unwrap_or_else(Utc::now)),
            "checks": res.checks,
            "changes": res.changes,
            "provenance": res.provenance,
            "approvalRequired": false,
            "issues": env.issues
        })),
        None => Json(json!({
            "adapterId": "invalid",
            "baseRevision": body.base_revision,
            "configDigest": "",
            "planId": null,
            "expiresAt": format_utc_millis(Utc::now()),
            "checks": [],
            "changes": [],
            "provenance": [],
            "approvalRequired": false,
            "issues": env.issues
        })),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DirectApplyPayload {
    plan_id: Option<String>,
    config_digest: Option<String>,
    base_revision: Option<String>,
    config_yaml: String,
    operation_id: Option<String>,
}

pub(super) async fn post_adapters_apply(
    State(state): State<AppState>,
    Json(body): Json<DirectApplyPayload>,
) -> impl IntoResponse {
    let (response, applied) = {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let applied_result =
            if let (Some(plan_id), Some(digest)) = (body.plan_id, body.config_digest) {
                let scope = Scope {
                    workspace_id: "default-workspace".into(),
                    device_id: rt.profile.device_id.clone(),
                };
                let env = rt.engine.apply_adapter(&ApplyRequest {
                    api_version: 1,
                    scope,
                    plan_id,
                    config_digest: digest,
                    base_revision: body.base_revision,
                    approval_token: String::new(),
                    operation_id: body
                        .operation_id
                        .clone()
                        .unwrap_or_else(|| format!("op-{}", Uuid::new_v4())),
                });
                env.result.map(|res| {
                    (
                        StatusCode::OK,
                        Json(serde_json::to_value(res).unwrap_or(Value::Null)),
                    )
                })
            } else {
                None
            };
        if let Some(ok_resp) = applied_result {
            (ok_resp, true)
        } else {
            match rt.engine.activate_adapter_yaml(&body.config_yaml) {
                Ok(entry) => (
                    (
                        StatusCode::OK,
                        Json(json!({
                            "operationId": body.operation_id.unwrap_or_else(|| format!("op-{}", Uuid::new_v4())),
                            "adapterId": entry.adapter_id,
                            "revision": entry.revision,
                            "previousRevision": null,
                            "state": "active",
                            "replayed": false
                        })),
                    ),
                    true,
                ),
                Err(err) => (
                    (
                        StatusCode::BAD_REQUEST,
                        Json(json!({"error": err.to_string()})),
                    ),
                    false,
                ),
            }
        }
    };
    if applied {
        tokio::join!(
            policies::push_mesh_policies_to_peers(&state, None),
            policies::push_catalog_summary_to_peers(&state),
        );
    }
    response
}

pub(super) async fn delete_adapter(
    State(state): State<AppState>,
    AxumPath(adapter_id): AxumPath<String>,
) -> Json<Value> {
    let deleted = {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let deleted = rt.engine.remove_adapter(&adapter_id).unwrap_or(false);
        if deleted {
            let local_id = rt.profile.device_id.clone();
            rt.bundle_index_cache = None;
            let _ = SyncPipeline::reconcile_catalog_with_policies(&mut rt.engine, &local_id);
            rt.engine.event_bus.publish(
                LoomEventKind::ConfigChanged,
                None,
                Some(adapter_id.clone()),
                "adapter removed",
                false,
            );
        }
        deleted
    };
    if deleted {
        tokio::join!(
            policies::push_mesh_policies_to_peers(&state, None),
            policies::push_catalog_summary_to_peers(&state),
        );
    }
    Json(json!({"deleted": deleted, "adapterId": adapter_id}))
}
