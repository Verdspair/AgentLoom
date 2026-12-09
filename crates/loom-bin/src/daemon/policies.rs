use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use loom_core::event_bus::LoomEventKind;
use loom_core::pipeline::SyncPipeline;
use loom_core::policy::{
    CatalogSummaryApp, CatalogSummaryResponse, DeliveryPolicy, DirectedFlowRule, MeshPolicyStore,
    PairPolicyUpdate, SyncDirection,
};
use serde::Deserialize;
use serde_json::{Value, json};

use chrono::Utc;
use loom_net::peer::{LocalPeerIdentity, PeerClient};

use super::peers::{INBOUND_PEER_TTL_SECS, caller_device_id, record_inbound_peer_from_headers};
use super::sessions::clean_session_summary;
use super::{AppState, DaemonRuntime};

fn adapter_display_map(rt: &DaemonRuntime) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (id, scope) in rt.engine.adapter_scopes() {
        if let Some(ref name) = scope.display_name
            && !name.trim().is_empty()
        {
            map.insert(id.clone(), name.clone());
        }
    }
    for synced in rt.engine.mesh_policies().adapter_scopes.values() {
        if let Some(ref name) = synced.scope.display_name
            && !name.trim().is_empty()
        {
            map.entry(synced.scope.adapter_id.clone())
                .or_insert_with(|| name.clone());
        }
    }
    map
}

fn workspace_display_map(rt: &mut DaemonRuntime) -> BTreeMap<String, String> {
    let index = super::delivery::get_or_build_bundle_metadata_index(rt);
    let mut map: BTreeMap<String, String> = index
        .by_workspace
        .into_iter()
        .filter_map(|(id, meta)| {
            let name = meta.workspace_name.trim();
            (!name.is_empty()).then(|| (id, name.to_string()))
        })
        .collect();
    for ws in &rt.workspaces {
        if let (Some(id), Some(name)) = (
            ws.get("id").and_then(Value::as_str),
            ws.get("name").and_then(Value::as_str),
        ) && !name.trim().is_empty()
        {
            map.insert(id.to_string(), name.trim().to_string());
        }
    }
    map
}

pub(super) fn build_catalog_summary_for_device(
    rt: &mut DaemonRuntime,
    owner_device_id: &str,
    owner_device_name: &str,
    filter_device_id: Option<&str>,
) -> CatalogSummaryResponse {
    let adapters = adapter_display_map(rt);
    let workspaces = workspace_display_map(rt);
    let mut summary = rt
        .engine
        .catalog
        .build_catalog_summary(
            owner_device_id,
            owner_device_name,
            filter_device_id,
            &adapters,
            &workspaces,
            500,
        )
        .unwrap_or(CatalogSummaryResponse {
            device_id: owner_device_id.to_string(),
            device_name: owner_device_name.to_string(),
            total_sessions: 0,
            cached_offline: false,
            apps: Vec::new(),
        });

    let policies = rt.engine.mesh_policies();
    for app in &mut summary.apps {
        if let Some(scope) = policies.adapter_scope_for(owner_device_id, &app.adapter_id) {
            app.workspaces.retain_mut(|ws| {
                ws.sessions
                    .retain(|s| scope.allows(&ws.workspace_id, &s.session_ref, false));
                ws.session_count = ws.sessions.len();
                ws.session_count > 0
            });
            app.standalone_sessions
                .retain(|s| scope.allows(&s.workspace_id, &s.session_ref, true));
            app.session_count = app
                .workspaces
                .iter()
                .map(|w| w.session_count)
                .sum::<usize>()
                + app.standalone_sessions.len();
        }
        for session in app
            .workspaces
            .iter_mut()
            .flat_map(|workspace| &mut workspace.sessions)
            .chain(&mut app.standalone_sessions)
        {
            session.title = clean_session_summary(&session.title, &session.session_ref);
        }
    }
    summary.apps.retain(|a| a.session_count > 0);
    if owner_device_id == rt.profile.device_id {
        summary
            .apps
            .retain(|a| rt.engine.active_adapters().contains_key(&a.adapter_id));
        for adapter_id in rt.engine.active_adapters().keys() {
            if !summary.apps.iter().any(|a| a.adapter_id == *adapter_id) {
                let display_name = adapters
                    .get(adapter_id)
                    .cloned()
                    .unwrap_or_else(|| adapter_id.clone());
                summary.apps.push(CatalogSummaryApp {
                    adapter_id: adapter_id.clone(),
                    display_name,
                    session_count: 0,
                    latest_updated_at: String::new(),
                    workspaces: Vec::new(),
                    standalone_sessions: Vec::new(),
                });
            }
        }
    }
    summary.total_sessions = summary.apps.iter().map(|a| a.session_count).sum();
    summary
}

pub(super) async fn get_peer_policies(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Json<MeshPolicyStore> {
    record_inbound_peer_from_headers(&state, &headers, 0, 0);
    let rt = state.runtime.lock().expect("runtime mutex");
    Json(rt.engine.mesh_policies().clone())
}

pub(super) async fn post_peer_policies(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(incoming): Json<MeshPolicyStore>,
) -> Json<Value> {
    record_inbound_peer_from_headers(&state, &headers, 0, 0);
    let (changed, digest, merged) = {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let local_id = rt.profile.device_id.clone();
        let before_pairs = rt.engine.mesh_policies().pair_policies.clone();
        let before_routes = rt.engine.mesh_policies().sync_routes.clone();
        let changed = rt
            .engine
            .merge_remote_policies(&local_id, &incoming)
            .unwrap_or(false);
        if changed {
            let _ = SyncPipeline::reconcile_catalog_with_policies(&mut rt.engine, &local_id);
            let after_pairs = rt.engine.mesh_policies().pair_policies.clone();
            let after_routes = rt.engine.mesh_policies().sync_routes.clone();
            let changed_peers =
                super::delivery::changed_peer_ids_for_local(&local_id, &before_pairs, &after_pairs);
            for peer_id in changed_peers {
                super::delivery::replay_auto_delivery_for_peer(&mut rt, &peer_id);
            }
            let changed_routes =
                super::delivery::changed_routes_for_local(&local_id, &before_routes, &after_routes);
            for route in changed_routes {
                super::delivery::replay_auto_delivery_for_route(&mut rt, &route);
            }
        }
        let store = rt.engine.mesh_policies().clone();
        let digest = store.policy_digest();
        (changed, digest, store)
    };
    Json(json!({
        "merged": changed,
        "policyDigest": digest,
        "policies": merged
    }))
}

pub(super) async fn get_peer_catalog_summary(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Json<CatalogSummaryResponse> {
    record_inbound_peer_from_headers(&state, &headers, 0, 0);
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let local_id = rt.profile.device_id.clone();
    let local_name = rt.profile.device_name.clone();
    Json(build_catalog_summary_for_device(
        &mut rt,
        &local_id,
        &local_name,
        Some(&local_id),
    ))
}

pub(super) async fn post_peer_catalog_summary(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(mut summary): Json<CatalogSummaryResponse>,
) -> Json<Value> {
    record_inbound_peer_from_headers(&state, &headers, 0, 0);
    let source_id = caller_device_id(&headers)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| summary.device_id.clone());
    summary.cached_offline = false;
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let changed = rt
            .remote_catalog_cache
            .get(&source_id)
            .is_none_or(|(_, prev)| prev != &summary);
        rt.remote_catalog_cache
            .insert(source_id.clone(), (Utc::now(), summary));
        if changed {
            rt.engine.event_bus.publish(
                LoomEventKind::ConfigChanged,
                None,
                None,
                format!("peer catalog updated: {source_id}"),
                false,
            );
        }
    }
    Json(json!({ "stored": true, "deviceId": source_id }))
}

pub(super) async fn get_policies(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let store = rt.engine.mesh_policies().clone();
    let digest = store.policy_digest();
    Json(json!({
        "localDeviceId": rt.profile.device_id,
        "policyDigest": digest,
        "pairPolicies": store.pair_policies,
        "adapterScopes": store.adapter_scopes,
        "syncRoutes": store.sync_routes
    }))
}

pub(super) async fn get_peer_policy(
    State(state): State<AppState>,
    AxumPath(peer_id): AxumPath<String>,
) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let local_id = rt.profile.device_id.clone();
    let pair = rt
        .engine
        .mesh_policies()
        .effective_pair(&local_id, &peer_id);
    Json(json!(pair.view_for(&local_id, &peer_id)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpdatePeerPolicyPayload {
    pub direction: SyncDirection,
    #[serde(default)]
    pub inbound: DirectedFlowRule,
    #[serde(default)]
    pub outbound: DirectedFlowRule,
    #[serde(default = "default_relay_true")]
    pub relay_enabled: bool,
    #[serde(default)]
    pub delivery: DeliveryPolicy,
}

fn default_relay_true() -> bool {
    true
}

pub(super) fn local_peer_identity(rt: &DaemonRuntime) -> LocalPeerIdentity {
    let (primary_url, _) = loom_net::lan_ip::resolve_advertised_urls(rt.bind_addr);
    LocalPeerIdentity {
        device_id: rt.profile.device_id.clone(),
        device_name: rt.profile.device_name.clone(),
        platform: rt.profile.platform.clone(),
        listen_url: primary_url,
    }
}

struct PeerPushTargets {
    outbound: Vec<(String, String)>,
    inbound_only_urls: Vec<String>,
    identity: LocalPeerIdentity,
}

fn collect_peer_push_targets(rt: &DaemonRuntime, target_peer_id: Option<&str>) -> PeerPushTargets {
    let mut seen_device_ids: BTreeSet<String> = BTreeSet::new();
    let outbound: Vec<(String, String)> = rt
        .peers
        .iter()
        .filter(|p| seen_device_ids.insert(p.id.clone()))
        .map(|p| (p.id.clone(), p.base_url.clone()))
        .collect();
    let now = Utc::now();
    let has_outbound_url = |url: &str| outbound.iter().any(|(_, base)| base == url);
    let inbound_only_urls: Vec<String> = match target_peer_id {
        Some(pid) => rt
            .inbound_peers
            .get(pid)
            .filter(|inb| {
                !seen_device_ids.contains(&inb.device_id)
                    && !inb.listen_url.trim().is_empty()
                    && !has_outbound_url(&inb.listen_url)
            })
            .map(|inb| vec![inb.listen_url.clone()])
            .unwrap_or_default(),
        None => rt
            .inbound_peers
            .values()
            .filter(|inb| {
                !seen_device_ids.contains(&inb.device_id)
                    && (now - inb.last_seen_at).num_seconds() <= INBOUND_PEER_TTL_SECS
                    && !inb.listen_url.trim().is_empty()
                    && !has_outbound_url(&inb.listen_url)
            })
            .map(|inb| inb.listen_url.clone())
            .collect(),
    };
    PeerPushTargets {
        outbound,
        inbound_only_urls,
        identity: local_peer_identity(rt),
    }
}

pub(super) async fn push_mesh_policies_to_peers(state: &AppState, target_peer_id: Option<&str>) {
    let (policy_json, targets) = {
        let rt = state.runtime.lock().expect("runtime mutex");
        let targets = collect_peer_push_targets(&rt, target_peer_id);
        if targets.outbound.is_empty() && targets.inbound_only_urls.is_empty() {
            return;
        }
        let policy_json = serde_json::to_value(rt.engine.mesh_policies()).unwrap_or(Value::Null);
        (policy_json, targets)
    };

    let policy_json = Arc::new(policy_json);
    if !targets.outbound.is_empty() {
        let quick_client = Arc::new(PeerClient::with_identity(
            std::time::Duration::from_millis(1500),
            Some(targets.identity.clone()),
        ));
        let mut join_set = tokio::task::JoinSet::new();
        for (_, url) in targets.outbound {
            let client = Arc::clone(&quick_client);
            let payload = Arc::clone(&policy_json);
            join_set.spawn(async move {
                let _ = client.push_policies_json(&url, &payload).await;
            });
        }
        while join_set.join_next().await.is_some() {}
    }
    if !targets.inbound_only_urls.is_empty() {
        let bg_client = Arc::new(PeerClient::with_identity(
            std::time::Duration::from_millis(1200),
            Some(targets.identity),
        ));
        let inbound_only_urls = targets.inbound_only_urls;
        tokio::spawn(async move {
            let mut join_set = tokio::task::JoinSet::new();
            for url in inbound_only_urls {
                let client = Arc::clone(&bg_client);
                let payload = Arc::clone(&policy_json);
                join_set.spawn(async move {
                    let _ = client.push_policies_json(&url, &payload).await;
                });
            }
            while join_set.join_next().await.is_some() {}
        });
    }
}

pub(super) async fn push_catalog_summary_to_peers(state: &AppState) {
    let (catalog_json, digest, targets) = {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let targets = collect_peer_push_targets(&rt, None);
        if targets.outbound.is_empty() && targets.inbound_only_urls.is_empty() {
            return;
        }
        let local_id = rt.profile.device_id.clone();
        let local_name = rt.profile.device_name.clone();
        let summary =
            build_catalog_summary_for_device(&mut rt, &local_id, &local_name, Some(&local_id));
        let catalog_json = serde_json::to_value(&summary).unwrap_or(Value::Null);
        let digest = loom_core::store::sha256_prefixed(catalog_json.to_string().as_bytes());
        (catalog_json, digest, targets)
    };

    let catalog_json = Arc::new(catalog_json);
    if !targets.outbound.is_empty() {
        let quick_client = Arc::new(PeerClient::with_identity(
            std::time::Duration::from_millis(1500),
            Some(targets.identity.clone()),
        ));
        let mut join_set = tokio::task::JoinSet::new();
        for (peer_id, url) in targets.outbound {
            let client = Arc::clone(&quick_client);
            let payload = Arc::clone(&catalog_json);
            join_set.spawn(async move {
                let pushed = client
                    .push_catalog_summary_json(&url, &payload)
                    .await
                    .unwrap_or(false);
                (peer_id, pushed)
            });
        }
        let mut pushed_peer_ids = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            if let Ok((peer_id, true)) = joined {
                pushed_peer_ids.push(peer_id);
            }
        }
        if !pushed_peer_ids.is_empty() {
            let mut rt = state.runtime.lock().expect("runtime mutex");
            let now = Utc::now();
            for peer_id in pushed_peer_ids {
                rt.pushed_catalog_digest
                    .insert(peer_id, (digest.clone(), now));
            }
        }
    }
    if !targets.inbound_only_urls.is_empty() {
        let bg_client = Arc::new(PeerClient::with_identity(
            std::time::Duration::from_millis(1200),
            Some(targets.identity),
        ));
        let inbound_only_urls = targets.inbound_only_urls;
        tokio::spawn(async move {
            let mut join_set = tokio::task::JoinSet::new();
            for url in inbound_only_urls {
                let client = Arc::clone(&bg_client);
                let payload = Arc::clone(&catalog_json);
                join_set.spawn(async move {
                    let _ = client.push_catalog_summary_json(&url, &payload).await;
                });
            }
            while join_set.join_next().await.is_some() {}
        });
    }
}

pub(super) async fn put_peer_policy(
    State(state): State<AppState>,
    AxumPath(peer_id): AxumPath<String>,
    Json(body): Json<UpdatePeerPolicyPayload>,
) -> impl IntoResponse {
    let view = {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let local_id = rt.profile.device_id.clone();
        let local_name = rt.profile.device_name.clone();
        let pair = rt.engine.mesh_policies_mut().upsert_pair_from_local_view(
            &local_id,
            &local_name,
            &peer_id,
            PairPolicyUpdate {
                direction: body.direction,
                inbound: body.inbound,
                outbound: body.outbound,
                relay_enabled: body.relay_enabled,
                delivery: body.delivery,
            },
        );
        if let Err(err) = rt.engine.persist_mesh_policies() {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": err.to_string() })),
            );
        }
        let _ = SyncPipeline::reconcile_catalog_with_policies(&mut rt.engine, &local_id);
        super::delivery::replay_auto_delivery_for_peer(&mut rt, &peer_id);
        rt.engine.event_bus.publish(
            LoomEventKind::ConfigChanged,
            None,
            None,
            "peer sync policy updated",
            false,
        );
        pair.view_for(&local_id, &peer_id)
    };

    push_mesh_policies_to_peers(&state, Some(&peer_id)).await;

    (StatusCode::OK, Json(json!(view)))
}

pub(super) async fn get_local_catalog_summary(
    State(state): State<AppState>,
) -> Json<CatalogSummaryResponse> {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let local_id = rt.profile.device_id.clone();
    let local_name = rt.profile.device_name.clone();
    Json(build_catalog_summary_for_device(
        &mut rt,
        &local_id,
        &local_name,
        Some(&local_id),
    ))
}

pub(super) async fn get_peer_catalog_summary_proxy(
    State(state): State<AppState>,
    AxumPath(peer_id): AxumPath<String>,
) -> Json<CatalogSummaryResponse> {
    let (target_url, peer_name, fresh_pushed, is_inbound_only) = {
        let rt = state.runtime.lock().expect("runtime mutex");
        let now = Utc::now();
        let pushed = rt
            .remote_catalog_cache
            .get(&peer_id)
            .filter(|(ts, _)| (now - *ts).num_seconds() <= INBOUND_PEER_TTL_SECS)
            .map(|(_, summary)| summary.clone());
        let inbound_live = rt
            .inbound_peers
            .get(&peer_id)
            .is_some_and(|inb| (now - inb.last_seen_at).num_seconds() <= INBOUND_PEER_TTL_SECS);
        if let Some(p) = rt.peers.iter().find(|p| p.id == peer_id) {
            let outbound_online = rt.peer_stats.get(&p.id).is_some_and(|s| s.online);
            (
                Some(p.base_url.clone()),
                p.name.clone(),
                pushed,
                !outbound_online && inbound_live,
            )
        } else if let Some(inb) = rt.inbound_peers.get(&peer_id) {
            (
                Some(inb.listen_url.clone()),
                inb.device_name.clone(),
                pushed,
                inbound_live,
            )
        } else {
            (None, peer_id.clone(), pushed, false)
        }
    };

    if is_inbound_only && let Some(mut live_summary) = fresh_pushed {
        live_summary.cached_offline = false;
        return Json(live_summary);
    }

    if let Some(url) = target_url
        && let Ok(Some(val)) = state.peer_client.fetch_catalog_summary_json(&url).await
        && let Ok(mut parsed) = serde_json::from_value::<CatalogSummaryResponse>(val)
    {
        parsed.cached_offline = false;
        let mut rt = state.runtime.lock().expect("runtime mutex");
        rt.remote_catalog_cache
            .insert(peer_id.clone(), (Utc::now(), parsed.clone()));
        return Json(parsed);
    }

    let mut rt = state.runtime.lock().expect("runtime mutex");
    if let Some((ts, cached)) = rt.remote_catalog_cache.get(&peer_id) {
        let mut out = cached.clone();
        out.cached_offline = (Utc::now() - *ts).num_seconds() > INBOUND_PEER_TTL_SECS;
        return Json(out);
    }
    let mut fallback =
        build_catalog_summary_for_device(&mut rt, &peer_id, &peer_name, Some(&peer_id));
    fallback.cached_offline = !is_inbound_only;
    Json(fallback)
}
