use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::Utc;
use loom_adapter::{RootBinding, RootKind};
use loom_core::env_coord::{EnvCoordinator, WorkspaceSyncMode};
use loom_core::policy::is_standalone_workspace_id;
use loom_core::session_meta::detect_git_origin_fingerprint;
use loom_core::uhl::format_utc_millis;
use serde::Deserialize;
use serde_json::{Value, json};

use super::AppState;
use super::consolidate::{
    ConsolidatePayload, build_multi_device_context, consolidate_workspace_action,
};
use super::delivery::{
    get_or_build_bundle_metadata_index, replay_auto_delivery_for_workspace,
    resolve_adapter_display_name, resolve_device_display_name, resolve_local_workspace_dir,
};
use crate::state_io::{current_platform_label, normalize_user_path, write_json_atomic};

pub(super) async fn get_workspaces(State(state): State<AppState>) -> Json<Value> {
    let mut rt = state.runtime.lock().expect("runtime mutex");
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
                        "deviceName": resolve_device_display_name(&rt, &i.device_id),
                        "agentLabel": resolve_adapter_display_name(&rt, &i.adapter_id),
                        "dateKey": today,
                        "displayTime": i.observed_at,
                        "summary": i.summary,
                        "turnCount": 1
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let bundle_index = get_or_build_bundle_metadata_index(&mut rt);
    let catalog_hits = rt
        .engine
        .catalog
        .search("", None, None, 200)
        .unwrap_or_default();

    let mut catalog_devices_by_ws: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut catalog_latest_by_ws: BTreeMap<String, String> = BTreeMap::new();
    for hit in &catalog_hits {
        if is_standalone_workspace_id(&hit.workspace_id) {
            continue;
        }
        catalog_devices_by_ws
            .entry(hit.workspace_id.clone())
            .or_default()
            .insert(hit.device_id.clone());
        if let Some(ref ts) = hit.published_at
            && !ts.trim().is_empty()
        {
            let entry = catalog_latest_by_ws
                .entry(hit.workspace_id.clone())
                .or_default();
            if ts > entry {
                *entry = ts.clone();
            }
        }
    }

    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut merged_workspaces: Vec<Value> = Vec::new();

    for ws in &rt.workspaces {
        let mut ws_obj = ws.clone();
        if let Some(ws_id) = ws.get("id").and_then(Value::as_str) {
            seen_ids.insert(ws_id.to_string());
            let local_dir = resolve_local_workspace_dir(&rt, ws_id);
            let missing_local_mapping = local_dir.is_none();

            let mut origins: BTreeSet<String> = BTreeSet::new();
            if let Some(mappings) = ws.get("mappings").and_then(Value::as_array) {
                for m in mappings {
                    if let Some(dev) = m.get("deviceId").and_then(Value::as_str)
                        && !dev.trim().is_empty()
                    {
                        origins.insert(dev.to_string());
                    }
                }
            }
            if let Some(meta) = bundle_index.by_workspace.get(ws_id) {
                origins.extend(meta.origin_devices.iter().cloned());
            }
            if let Some(devs) = catalog_devices_by_ws.get(ws_id) {
                origins.extend(devs.iter().cloned());
            }

            let repo_fp = ws
                .get("repoFingerprint")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .or_else(|| {
                    bundle_index
                        .by_workspace
                        .get(ws_id)
                        .and_then(|m| m.repo_fingerprint.clone())
                })
                .or_else(|| {
                    local_dir
                        .as_deref()
                        .filter(|p| p.is_dir())
                        .and_then(detect_git_origin_fingerprint)
                });

            let origin_names: Vec<String> = origins
                .into_iter()
                .map(|dev_id| resolve_device_display_name(&rt, &dev_id))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();

            if let Some(map) = ws_obj.as_object_mut() {
                map.insert(
                    "missingLocalMapping".to_string(),
                    Value::Bool(missing_local_mapping),
                );
                map.insert("originDevices".to_string(), json!(origin_names));
                map.insert(
                    "repoFingerprint".to_string(),
                    repo_fp.map(Value::String).unwrap_or(Value::Null),
                );
            }
        }
        merged_workspaces.push(ws_obj);
    }

    let mut discovered_ids: BTreeSet<String> = BTreeSet::new();
    for ws_id in bundle_index.by_workspace.keys() {
        if !is_standalone_workspace_id(ws_id) && !seen_ids.contains(ws_id) {
            discovered_ids.insert(ws_id.clone());
        }
    }
    for ws_id in catalog_devices_by_ws.keys() {
        if !is_standalone_workspace_id(ws_id) && !seen_ids.contains(ws_id) {
            discovered_ids.insert(ws_id.clone());
        }
    }

    for ws_id in discovered_ids {
        let local_dir = resolve_local_workspace_dir(&rt, &ws_id);
        let missing_local_mapping = local_dir.is_none();
        let meta = bundle_index.by_workspace.get(&ws_id);
        let ws_name = meta
            .map(|m| m.workspace_name.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| ws_id.clone());
        let repo_fp = meta.and_then(|m| m.repo_fingerprint.clone()).or_else(|| {
            local_dir
                .as_deref()
                .filter(|p| p.is_dir())
                .and_then(detect_git_origin_fingerprint)
        });
        let mut origins: BTreeSet<String> = BTreeSet::new();
        if let Some(m) = meta {
            origins.extend(m.origin_devices.iter().cloned());
        }
        if let Some(devs) = catalog_devices_by_ws.get(&ws_id) {
            origins.extend(devs.iter().cloned());
        }
        let last_cp = meta
            .and_then(|m| m.latest_published_at)
            .map(format_utc_millis)
            .or_else(|| catalog_latest_by_ws.get(&ws_id).cloned())
            .unwrap_or_else(|| format_utc_millis(Utc::now()));
        let origin_names: Vec<String> = origins
            .into_iter()
            .map(|dev_id| resolve_device_display_name(&rt, &dev_id))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let sync_mode = rt.workspace_modes.get(&ws_id).copied().unwrap_or_default();

        merged_workspaces.push(json!({
            "id": ws_id,
            "name": ws_name,
            "rootId": ws_id,
            "defaultBranch": "main",
            "syncMode": sync_mode,
            "repoFingerprint": repo_fp,
            "missingLocalMapping": missing_local_mapping,
            "originDevices": origin_names,
            "mappings": [],
            "environments": [],
            "lastCheckpointAt": last_cp
        }));
    }

    Json(json!({
        "workspaces": merged_workspaces,
        "globalAssets": [],
        "dailyTimeline": timeline,
        "unsyncedGaps": [],
        "nonCausalTimeNotice": "Display timestamps are for local timeline sorting only."
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MappingPayload {
    #[serde(default)]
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
        let mapped_device_id = if body.device_id.trim().is_empty() {
            rt.profile.device_id.clone()
        } else {
            body.device_id.trim().to_string()
        };
        let is_local_device = mapped_device_id == rt.profile.device_id;
        if is_local_device {
            rt.engine.bind_root(
                &workspace_id,
                RootBinding {
                    kind: RootKind::Workspace,
                    local_directory: path.clone(),
                },
            );
        }
        let bundle_index = get_or_build_bundle_metadata_index(&mut rt);
        let existing_ws = rt
            .workspaces
            .iter()
            .find(|w| w.get("id").and_then(Value::as_str) == Some(workspace_id.as_str()))
            .cloned();
        let preserved_name = existing_ws
            .as_ref()
            .and_then(|w| w.get("name").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                bundle_index
                    .by_workspace
                    .get(&workspace_id)
                    .map(|m| m.workspace_name.clone())
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or_else(|| workspace_id.clone());
        let preserved_branch = existing_ws
            .as_ref()
            .and_then(|w| w.get("defaultBranch").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("main")
            .to_string();
        let mut mappings: Vec<Value> = existing_ws
            .as_ref()
            .and_then(|w| w.get("mappings").and_then(Value::as_array))
            .cloned()
            .unwrap_or_default();
        mappings.retain(|m| {
            m.get("deviceId").and_then(Value::as_str) != Some(mapped_device_id.as_str())
        });
        let verified = is_local_device && path.is_dir();
        let dev_name = resolve_device_display_name(&rt, &mapped_device_id);
        mappings.push(json!({
            "deviceId": mapped_device_id,
            "deviceName": dev_name,
            "platform": current_platform_label(),
            "physicalRoot": body.physical_root,
            "verified": verified
        }));
        let env_items = if is_local_device {
            EnvCoordinator::fingerprint_workspace(&workspace_id, &path)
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
                .unwrap_or_default()
        } else {
            existing_ws
                .as_ref()
                .and_then(|w| w.get("environments").and_then(Value::as_array))
                .cloned()
                .unwrap_or_default()
        };
        let sync_mode = rt
            .workspace_modes
            .get(&workspace_id)
            .copied()
            .unwrap_or_default();
        let repo_fp = if verified {
            detect_git_origin_fingerprint(&path)
        } else {
            None
        }
        .or_else(|| {
            existing_ws
                .as_ref()
                .and_then(|w| w.get("repoFingerprint").and_then(Value::as_str))
                .map(ToString::to_string)
        })
        .or_else(|| {
            bundle_index
                .by_workspace
                .get(&workspace_id)
                .and_then(|m| m.repo_fingerprint.clone())
        });
        let missing_local = if is_local_device {
            false
        } else {
            resolve_local_workspace_dir(&rt, &workspace_id).is_none()
        };
        rt.workspaces
            .retain(|w| w.get("id").and_then(Value::as_str) != Some(workspace_id.as_str()));
        rt.workspaces.push(json!({
            "id": workspace_id,
            "name": preserved_name,
            "rootId": workspace_id,
            "defaultBranch": preserved_branch,
            "syncMode": sync_mode,
            "repoFingerprint": repo_fp,
            "missingLocalMapping": missing_local,
            "mappings": mappings,
            "environments": env_items,
            "lastCheckpointAt": format_utc_millis(Utc::now())
        }));
        let _ = write_json_atomic(
            &rt.engine.data_dir().join("workspaces.json"),
            &rt.workspaces,
        );
        replay_auto_delivery_for_workspace(&mut rt, &workspace_id);
    }
    get_workspaces(State(state)).await
}

pub(super) async fn get_workspace_multi_device_context(
    State(state): State<AppState>,
    AxumPath(workspace_id): AxumPath<String>,
) -> Json<Value> {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    Json(build_multi_device_context(&mut rt, &workspace_id))
}

pub(super) async fn post_workspace_consolidate(
    State(state): State<AppState>,
    AxumPath(workspace_id): AxumPath<String>,
    Json(body): Json<ConsolidatePayload>,
) -> impl IntoResponse {
    consolidate_workspace_action(&state, &workspace_id, body).await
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
