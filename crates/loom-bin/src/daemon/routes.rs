use std::collections::BTreeSet;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use loom_core::event_bus::LoomEventKind;
use loom_core::pipeline::SyncPipeline;
use loom_core::policy::{
    CatalogSummaryApp, CatalogSummaryResponse, RouteTargetKind, SyncRoute, SyncRouteUpsert,
    WorkspaceTargetMode,
};
use loom_core::session_meta::sanitize_workspace_slug;
use loom_net::peer::PeerClient;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::AppState;
use super::delivery::{
    register_local_workspace_mapping, replay_auto_delivery_for_route, resolve_new_dir_path,
    validate_new_workspace_name,
};
use super::peers::INBOUND_PEER_TTL_SECS;
use super::policies::{
    build_catalog_summary_for_device, local_peer_identity, push_mesh_policies_to_peers,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DeviceAppCatalog {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub is_local: bool,
    pub online: bool,
    pub cached_offline: bool,
    pub total_sessions: usize,
    pub apps: Vec<CatalogSummaryApp>,
}

fn validate_route_upsert(input: &SyncRouteUpsert) -> Result<Option<String>, String> {
    let source_device = input.source.device_id.trim();
    let source_adapter = input.source.adapter_id.trim();
    let target_device = input.target.device_id.trim();
    if source_device.is_empty() {
        return Err("source.deviceId is required".to_string());
    }
    if source_adapter.is_empty() {
        return Err("source.adapterId is required".to_string());
    }
    if target_device.is_empty() {
        return Err("target.deviceId is required".to_string());
    }
    if source_device == target_device
        && input.target.target_kind == RouteTargetKind::Adapter
        && input.target.effective_adapter_id(source_adapter).trim() == source_adapter
    {
        return Err(
            "Source and target cannot point to the same app on the same device".to_string(),
        );
    }
    if input.source.is_empty_selection() {
        return Err(
            "selected source scope must include at least one workspace, standalone, or session"
                .to_string(),
        );
    }
    if input.target.target_kind == RouteTargetKind::Adapter
        && input.target.workspace_mode == WorkspaceTargetMode::NewDir
    {
        let raw_name = input
            .target
            .new_workspace_name
            .as_deref()
            .unwrap_or_default();
        return validate_new_workspace_name(raw_name).map(Some);
    }
    Ok(None)
}

#[derive(Default, Deserialize)]
pub(super) struct RoutesQuery {
    #[serde(default, deserialize_with = "deserialize_bool_flag")]
    pub refresh: bool,
}

fn deserialize_bool_flag<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    match raw.as_deref().map(str::trim) {
        None | Some("") => Ok(false),
        Some(v) if v.eq_ignore_ascii_case("true") || v == "1" || v.eq_ignore_ascii_case("yes") => {
            Ok(true)
        }
        Some(v) if v.eq_ignore_ascii_case("false") || v == "0" || v.eq_ignore_ascii_case("no") => {
            Ok(false)
        }
        Some(other) => Err(serde::de::Error::custom(format!(
            "invalid boolean flag: {other}"
        ))),
    }
}

async fn fetch_remote_catalogs(
    state: &AppState,
) -> (DateTime<Utc>, Vec<(String, CatalogSummaryResponse)>) {
    let (targets, identity) = {
        let rt = state.runtime.lock().expect("runtime mutex");
        let targets: Vec<(String, String)> = rt
            .peers
            .iter()
            .map(|p| (p.id.clone(), p.base_url.clone()))
            .collect();
        if targets.is_empty() {
            return (Utc::now(), Vec::new());
        }
        (targets, local_peer_identity(&rt))
    };

    let started_at = Utc::now();
    let client = Arc::new(PeerClient::with_identity(
        Duration::from_millis(1200),
        Some(identity),
    ));
    let mut join_set = tokio::task::JoinSet::new();
    for (peer_id, base_url) in targets {
        let client = Arc::clone(&client);
        join_set.spawn(async move {
            let fetched = client
                .fetch_catalog_summary_json(&base_url)
                .await
                .ok()
                .flatten()
                .and_then(|val| serde_json::from_value::<CatalogSummaryResponse>(val).ok());
            (peer_id, fetched)
        });
    }

    let mut refreshed = Vec::new();
    while let Some(joined) = join_set.join_next().await {
        if let Ok((peer_id, Some(mut summary))) = joined {
            summary.cached_offline = false;
            refreshed.push((peer_id, summary));
        }
    }
    (started_at, refreshed)
}

pub(super) async fn get_routes(
    State(state): State<AppState>,
    Query(query): Query<RoutesQuery>,
) -> Json<Value> {
    let refreshed = if query.refresh {
        Some(fetch_remote_catalogs(&state).await)
    } else {
        None
    };

    let mut rt = state.runtime.lock().expect("runtime mutex");
    let now = Utc::now();
    if let Some((started_at, entries)) = refreshed {
        for (peer_id, summary) in entries {
            if rt
                .remote_catalog_cache
                .get(&peer_id)
                .is_none_or(|(ts, _)| *ts < started_at)
            {
                rt.remote_catalog_cache
                    .insert(peer_id, (started_at, summary));
            }
        }
    }
    let local_id = rt.profile.device_id.clone();
    let local_name = rt.profile.device_name.clone();

    let routes: Vec<SyncRoute> = rt
        .engine
        .mesh_policies()
        .active_routes()
        .into_iter()
        .cloned()
        .collect();

    let local_summary =
        build_catalog_summary_for_device(&mut rt, &local_id, &local_name, Some(&local_id));
    let mut catalogs: Vec<DeviceAppCatalog> = Vec::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    seen_ids.insert(local_id.clone());
    catalogs.push(DeviceAppCatalog {
        device_id: local_id.clone(),
        device_name: local_name,
        platform: rt.profile.platform.clone(),
        is_local: true,
        online: true,
        cached_offline: false,
        total_sessions: local_summary.total_sessions,
        apps: local_summary.apps,
    });

    let peers = rt.peers.clone();
    for peer in &peers {
        if !seen_ids.insert(peer.id.clone()) {
            continue;
        }
        let outbound_online = rt.peer_stats.get(&peer.id).is_some_and(|s| s.online);
        let live_inbound = rt
            .inbound_peers
            .get(&peer.id)
            .is_some_and(|inb| (now - inb.last_seen_at).num_seconds() <= INBOUND_PEER_TTL_SECS);
        let online = outbound_online || live_inbound;
        let (summary, cached_offline) =
            if let Some((ts, cached)) = rt.remote_catalog_cache.get(&peer.id) {
                let stale = !online && (now - *ts).num_seconds() > INBOUND_PEER_TTL_SECS;
                (cached.clone(), stale)
            } else {
                (
                    build_catalog_summary_for_device(&mut rt, &peer.id, &peer.name, Some(&peer.id)),
                    !online,
                )
            };
        catalogs.push(DeviceAppCatalog {
            device_id: peer.id.clone(),
            device_name: peer.name.clone(),
            platform: peer.platform.clone(),
            is_local: false,
            online,
            cached_offline,
            total_sessions: summary.total_sessions,
            apps: summary.apps,
        });
    }

    let inbound_peers: Vec<_> = rt.inbound_peers.values().cloned().collect();
    for inbound in &inbound_peers {
        if (now - inbound.last_seen_at).num_seconds() > INBOUND_PEER_TTL_SECS {
            continue;
        }
        if !seen_ids.insert(inbound.device_id.clone()) {
            continue;
        }
        let summary = rt
            .remote_catalog_cache
            .get(&inbound.device_id)
            .map(|(_, cached)| cached.clone())
            .unwrap_or_else(|| {
                build_catalog_summary_for_device(
                    &mut rt,
                    &inbound.device_id,
                    &inbound.device_name,
                    Some(&inbound.device_id),
                )
            });
        catalogs.push(DeviceAppCatalog {
            device_id: inbound.device_id.clone(),
            device_name: inbound.device_name.clone(),
            platform: inbound.platform.clone(),
            is_local: false,
            online: true,
            cached_offline: false,
            total_sessions: summary.total_sessions,
            apps: summary.apps,
        });
    }

    Json(json!({
        "routes": routes,
        "catalogs": catalogs
    }))
}

async fn upsert_route_impl(
    state: AppState,
    mut input: SyncRouteUpsert,
) -> (StatusCode, Json<Value>) {
    let validated_new_ws_name = match validate_route_upsert(&input) {
        Ok(name) => name,
        Err(err) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": err })));
        }
    };

    let (route, active_routes) = {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let local_id = rt.profile.device_id.clone();
        let local_name = rt.profile.device_name.clone();

        if let Some(clean_name) = validated_new_ws_name {
            input.target.new_workspace_name = Some(clean_name.clone());
            let ws_id = input
                .target
                .target_workspace_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| sanitize_workspace_slug(&clean_name));
            input.target.target_workspace_id = Some(ws_id.clone());

            if input.target.device_id.trim() == local_id
                && let Some(parent_raw) = input
                    .target
                    .target_workspace_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                let full_dir = resolve_new_dir_path(parent_raw, &clean_name);
                if let Err(err) = fs::create_dir_all(&full_dir) {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({
                            "error": format!("failed to create workspace directory: {err}")
                        })),
                    );
                }
                input.target.target_workspace_path = Some(full_dir.to_string_lossy().to_string());
                register_local_workspace_mapping(&mut rt, &ws_id, &clean_name, &full_dir);
            }
        }

        let route = rt
            .engine
            .mesh_policies_mut()
            .upsert_route(&local_id, &local_name, input);
        if let Err(err) = rt.engine.persist_mesh_policies() {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": err.to_string() })),
            );
        }
        let _ = SyncPipeline::reconcile_catalog_with_policies(&mut rt.engine, &local_id);
        replay_auto_delivery_for_route(&mut rt, &route);
        rt.engine.event_bus.publish(
            LoomEventKind::ConfigChanged,
            None,
            None,
            format!("sync route {} updated", route.route_id),
            false,
        );
        let active_routes: Vec<SyncRoute> = rt
            .engine
            .mesh_policies()
            .active_routes()
            .into_iter()
            .cloned()
            .collect();
        (route, active_routes)
    };

    push_mesh_policies_to_peers(&state, None).await;

    (
        StatusCode::OK,
        Json(json!({
            "route": route,
            "routes": active_routes
        })),
    )
}

pub(super) async fn post_route(
    State(state): State<AppState>,
    Json(input): Json<SyncRouteUpsert>,
) -> impl IntoResponse {
    upsert_route_impl(state, input).await
}

pub(super) async fn put_route(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(mut input): Json<SyncRouteUpsert>,
) -> impl IntoResponse {
    input.route_id = Some(id);
    upsert_route_impl(state, input).await
}

pub(super) async fn delete_route(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let active_routes = {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let local_id = rt.profile.device_id.clone();
        let local_name = rt.profile.device_name.clone();
        if rt
            .engine
            .mesh_policies()
            .sync_routes
            .get(&id)
            .is_none_or(|r| r.deleted)
        {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("route '{id}' not found") })),
            );
        }
        rt.engine
            .mesh_policies_mut()
            .delete_route(&id, &local_id, &local_name);
        if let Err(err) = rt.engine.persist_mesh_policies() {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": err.to_string() })),
            );
        }
        let _ = SyncPipeline::reconcile_catalog_with_policies(&mut rt.engine, &local_id);
        rt.engine.event_bus.publish(
            LoomEventKind::ConfigChanged,
            None,
            None,
            format!("sync route {id} deleted"),
            false,
        );
        rt.engine
            .mesh_policies()
            .active_routes()
            .into_iter()
            .cloned()
            .collect::<Vec<SyncRoute>>()
    };

    push_mesh_policies_to_peers(&state, None).await;

    (
        StatusCode::OK,
        Json(json!({
            "deleted": true,
            "routeId": id,
            "routes": active_routes
        })),
    )
}
