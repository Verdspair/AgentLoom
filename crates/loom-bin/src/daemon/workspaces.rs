use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::Utc;
use loom_adapter::{RootBinding, RootKind};
use loom_core::env_coord::{EnvCoordinator, WorkspaceSyncMode};
use loom_core::uhl::format_utc_millis;
use serde::Deserialize;
use serde_json::{Value, json};

use super::AppState;
use crate::state_io::{current_platform_label, normalize_user_path, write_json_atomic};

pub(super) async fn get_workspaces(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let today = Utc::now().format("%Y-%m-%d").to_string();
    let report = rt.engine.catalog.build_daily_report(&today, None).ok();
    let timeline: Vec<Value> = report
        .as_ref()
        .map(|r| {
            r.items
                .iter()
                .map(|i| {
                    json!({
                        "id": i.event_id,
                        "workspaceId": i.workspace_id,
                        "workspaceName": i.workspace_id,
                        "deviceId": i.device_id,
                        "deviceName": i.device_id,
                        "agentLabel": i.adapter_id,
                        "dateKey": today,
                        "displayTime": i.observed_at,
                        "summary": i.summary,
                        "turnCount": 1
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Json(json!({
        "workspaces": rt.workspaces,
        "globalAssets": [],
        "dailyTimeline": timeline,
        "unsyncedGaps": [],
        "nonCausalTimeNotice": "Display timestamps are for local timeline sorting only."
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MappingPayload {
    device_id: String,
    physical_root: String,
}

pub(super) async fn put_workspace_mapping(
    State(state): State<AppState>,
    AxumPath(workspace_id): AxumPath<String>,
    Json(body): Json<MappingPayload>,
) -> Json<Value> {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let path = normalize_user_path(&body.physical_root);
        rt.engine.bind_root(
            &workspace_id,
            RootBinding {
                kind: RootKind::Workspace,
                local_directory: path.clone(),
            },
        );
        let env_items = EnvCoordinator::fingerprint_workspace(&workspace_id, &path)
            .map(|fp| {
                fp.lockfiles
                    .iter()
                    .map(|lf| {
                        json!({
                            "id": format!("env-{}", lf.ecosystem),
                            "toolchain": lf.ecosystem,
                            "manifestPath": lf.relative_path,
                            "expectedFingerprint": lf.digest,
                            "localStatus": "matched",
                            "commandPreview": format!("{} install", lf.ecosystem)
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let verified = path.is_dir();
        let dev_name = rt.profile.device_name.clone();
        let sync_mode = rt
            .workspace_modes
            .get(&workspace_id)
            .copied()
            .unwrap_or_default();
        rt.workspaces
            .retain(|w| w.get("id").and_then(Value::as_str) != Some(workspace_id.as_str()));
        rt.workspaces.push(json!({
            "id": workspace_id,
            "name": workspace_id,
            "rootId": workspace_id,
            "defaultBranch": "main",
            "syncMode": sync_mode,
            "mappings": [{
                "deviceId": body.device_id,
                "deviceName": dev_name,
                "platform": current_platform_label(),
                "physicalRoot": body.physical_root,
                "verified": verified
            }],
            "environments": env_items,
            "lastCheckpointAt": format_utc_millis(Utc::now())
        }));
        let _ = write_json_atomic(
            &rt.engine.data_dir().join("workspaces.json"),
            &rt.workspaces,
        );
    }
    get_workspaces(State(state)).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SyncModePayload {
    sync_mode: WorkspaceSyncMode,
}

pub(super) async fn put_workspace_sync_mode(
    State(state): State<AppState>,
    AxumPath(workspace_id): AxumPath<String>,
    Json(body): Json<SyncModePayload>,
) -> Json<Value> {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    rt.workspace_modes
        .insert(workspace_id.clone(), body.sync_mode);
    let _ = write_json_atomic(
        &rt.engine.data_dir().join("workspace-modes.json"),
        &rt.workspace_modes,
    );
    Json(json!({"workspaceId": workspace_id, "syncMode": body.sync_mode}))
}

pub(super) async fn get_workspace_env_diff(
    State(state): State<AppState>,
    AxumPath(workspace_id): AxumPath<String>,
) -> impl IntoResponse {
    let rt = state.runtime.lock().expect("runtime mutex");
    let Some(binding) = rt.engine.root_binding(&workspace_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "workspace root mapping not found"})),
        );
    };
    match EnvCoordinator::fingerprint_workspace(&workspace_id, &binding.local_directory) {
        Ok(fp) => {
            let plan = EnvCoordinator::build_env_plan(&fp, false);
            (
                StatusCode::OK,
                Json(json!({
                    "workspaceId": workspace_id,
                    "syncMode": rt.workspace_modes.get(&workspace_id).copied().unwrap_or_default(),
                    "localFingerprint": fp,
                    "plan": plan
                })),
            )
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": err.to_string()})),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EnvPreparePayload {
    env_id: String,
}

pub(super) async fn post_workspace_env_prepare(
    State(state): State<AppState>,
    AxumPath(workspace_id): AxumPath<String>,
    Json(body): Json<EnvPreparePayload>,
) -> impl IntoResponse {
    let rt = state.runtime.lock().expect("runtime mutex");
    let Some(binding) = rt.engine.root_binding(&workspace_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": "workspace root mapping not found; map a local directory first"
            })),
        );
    };
    match EnvCoordinator::fingerprint_workspace(&workspace_id, &binding.local_directory) {
        Ok(fp) => {
            let plan = EnvCoordinator::build_env_plan(&fp, false);
            let mut logs = vec![format!(
                "Scanned {} lockfile(s) under {} (combined digest {}).",
                fp.lockfiles.len(),
                binding.local_directory.display(),
                fp.combined_digest
            )];
            for step in &plan.steps {
                logs.push(format!(
                    "Preview [{}]: {}",
                    step.ecosystem, step.command_preview
                ));
            }
            if plan.steps.is_empty() {
                logs.push("No supported lockfiles detected; nothing to prepare.".into());
            } else {
                logs.push(
                    "AgentLoom does not run package managers automatically; execute preview commands locally."
                        .into(),
                );
            }
            (
                StatusCode::OK,
                Json(json!({
                    "workspaceId": workspace_id,
                    "envId": body.env_id,
                    "status": "completed",
                    "logs": logs,
                    "updatedStatus": if fp.lockfiles.is_empty() { "drifted" } else { "matched" }
                })),
            )
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": err.to_string()})),
        ),
    }
}
