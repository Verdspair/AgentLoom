use std::path::PathBuf;

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::Utc;
use loom_adapter::{
    ApplyRequest, Candidate, PolicyCaps, RootBinding, RootKind, ScanLimits, Scope,
    parse_adapter_yaml,
};
use loom_core::engine::DryRunLayerOptions;
use loom_core::uhl::format_utc_millis;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::AppState;

pub(super) async fn get_adapters(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let adapters: Vec<Value> = rt
        .engine
        .active_adapters()
        .values()
        .map(|entry| {
            let source_count = parse_adapter_yaml(&entry.config_yaml)
                .map(|p| p.document.sources.len())
                .unwrap_or(1);
            json!({
                "id": entry.adapter_id,
                "displayName": entry.adapter_id,
                "revision": entry.revision,
                "blocks": ["TextLogBlock", "UhlHandoffBlock"],
                "sourceCount": source_count,
                "state": "active",
                "fingerprint": entry.revision,
                "updatedAt": format_utc_millis(entry.activated_at),
                "configYaml": entry.config_yaml
            })
        })
        .collect();
    Json(json!({
        "mcpStatus": {
            "ready": true,
            "transport": "stdio",
            "commandTemplate": "loom mcp --mode adapter",
            "enabledTools": ["inspect_agent_dir", "get_adapter_schema", "dry_run_adapter", "propose_adapter"],
            "lastToolCallSummary": null
        },
        "adapters": adapters,
        "drafts": []
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SaveAdapterPayload {
    config_yaml: String,
    agent_data_dir: Option<String>,
}

pub(super) async fn post_adapters_save(
    State(state): State<AppState>,
    Json(body): Json<SaveAdapterPayload>,
) -> impl IntoResponse {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    if let Some(dir) = body.agent_data_dir.filter(|s| !s.trim().is_empty()) {
        rt.engine.bind_root(
            "agentdata",
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: PathBuf::from(dir),
            },
        );
    }
    match rt.engine.activate_adapter_yaml(&body.config_yaml) {
        Ok(entry) => (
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
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": err.to_string()})),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct InspectPayload {
    directory_path: String,
}

pub(super) async fn post_adapters_inspect(
    State(state): State<AppState>,
    Json(body): Json<InspectPayload>,
) -> impl IntoResponse {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let dev_id = rt.profile.device_id.clone();
    let dir = PathBuf::from(&body.directory_path);
    rt.engine.bind_root(
        "agentdata",
        RootBinding {
            kind: RootKind::AgentData,
            local_directory: dir.clone(),
        },
    );
    let env = rt.engine.inspect_dir(
        &dir,
        Scope {
            workspace_id: "default-workspace".into(),
            device_id: dev_id,
        },
        &ScanLimits::default(),
    );
    let Some(res) = env.result else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "inspection failed", "issues": env.issues})),
        );
    };
    let findings: Vec<Value> = res
        .findings
        .iter()
        .map(|f| {
            let rec_block = match format!("{:?}", f.kind).as_str() {
                "SqliteSlice" => "SqliteSliceBlock",
                "WorkspaceAssets" => "WorkspaceAssetBlock",
                "TextLog" => "TextLogBlock",
                _ => "UhlHandoffBlock",
            };
            json!({
                "findingId": f.finding_id,
                "kind": f.kind,
                "confidence": f.confidence,
                "capabilities": f.capabilities,
                "signals": f.signals,
                "fingerprint": f.fingerprint,
                "safeSelectors": f.safe_selectors,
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
    let suggested_yaml = "version: 1\nkind: Adapter\nid: custom-agent\nroots:\n  agentdata: agentData\nsources:\n  session-log:\n    kind: textLog\n    encoding: utf8-lines\n    rootId: agentdata\n    glob: ['*.jsonl']\n";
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
    let mut rt = state.runtime.lock().expect("runtime mutex");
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
        if let Some(res) = env.result {
            return (
                StatusCode::OK,
                Json(serde_json::to_value(res).unwrap_or(Value::Null)),
            );
        }
    }
    match rt.engine.activate_adapter_yaml(&body.config_yaml) {
        Ok(entry) => (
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
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": err.to_string()})),
        ),
    }
}

pub(super) async fn delete_adapter(
    State(state): State<AppState>,
    AxumPath(adapter_id): AxumPath<String>,
) -> Json<Value> {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let deleted = rt.engine.remove_adapter(&adapter_id).unwrap_or(false);
    Json(json!({"deleted": deleted, "adapterId": adapter_id}))
}
