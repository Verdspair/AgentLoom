use std::collections::BTreeSet;
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use chrono::Utc;
use loom_adapter::parse_adapter_yaml;
use loom_core::pipeline::{SyncBundle, SyncPipeline};
use loom_core::uhl::format_utc_millis;
use loom_net::diagnostics::diagnose_peer;
use loom_net::discovery::{DiscoveredPeer, discover_lan_peers_comprehensive};
use loom_net::lan_ip::resolve_advertised_urls;
use loom_net::peer::{
    CompatibilityLevel, LocalPeerIdentity, MAX_COMPATIBLE_PROTOCOL, MIN_COMPATIBLE_PROTOCOL,
    PROTOCOL_VERSION, PeerAdapterTemplate, PeerClient, PeerConfig, PeerInfo, PeerSyncStats,
    default_capabilities, evaluate_compatibility, normalize_url,
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{AppState, InboundPeerSeen, measure_resources};
use crate::state_io::write_json_atomic;

pub(super) const INBOUND_PEER_TTL_SECS: i64 = 180;

fn header_str(headers: &HeaderMap, key: &str) -> Option<String> {
    headers
        .get(key)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

pub(super) fn caller_device_id(headers: &HeaderMap) -> Option<String> {
    header_str(headers, "x-agentloom-device-id")
}

pub(super) fn record_inbound_peer_from_headers(
    state: &AppState,
    headers: &HeaderMap,
    received_delta: usize,
    served_delta: usize,
) {
    record_inbound_peer(state, headers, received_delta, served_delta);
}

fn record_inbound_peer(
    state: &AppState,
    headers: &HeaderMap,
    received_delta: usize,
    served_delta: usize,
) {
    let Some(device_id) = header_str(headers, "x-agentloom-device-id") else {
        return;
    };
    let mut rt = state.runtime.lock().expect("runtime mutex");
    if device_id == rt.profile.device_id {
        return;
    }
    let now = Utc::now();
    let device_name =
        header_str(headers, "x-agentloom-device-name").unwrap_or_else(|| device_id.clone());
    let platform = header_str(headers, "x-agentloom-platform").unwrap_or_else(|| "unknown".into());
    let version = header_str(headers, "x-agentloom-version");
    let protocol_version = header_str(headers, "x-agentloom-protocol").and_then(|v| v.parse().ok());
    let listen_url =
        header_str(headers, "x-agentloom-listen-url").unwrap_or_else(|| "inbound-lan".to_string());

    let entry = rt
        .inbound_peers
        .entry(device_id.clone())
        .or_insert_with(|| InboundPeerSeen {
            device_id,
            device_name: device_name.clone(),
            platform: platform.clone(),
            version: version.clone(),
            protocol_version,
            listen_url: listen_url.clone(),
            first_seen_at: now,
            last_seen_at: now,
            received_bundles: 0,
            served_bundles: 0,
        });
    entry.device_name = device_name;
    entry.platform = platform;
    if version.is_some() {
        entry.version = version;
    }
    if protocol_version.is_some() {
        entry.protocol_version = protocol_version;
    }
    entry.listen_url = listen_url;
    entry.last_seen_at = now;
    entry.received_bundles += received_delta;
    entry.served_bundles += served_delta;
}

pub(super) async fn get_health(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let (primary_url, all_urls) = resolve_advertised_urls(rt.bind_addr);
    Json(json!({
        "status": "ok",
        "daemonVersion": env!("CARGO_PKG_VERSION"),
        "protocolVersion": PROTOCOL_VERSION,
        "minCompatibleProtocol": MIN_COMPATIBLE_PROTOCOL,
        "maxCompatibleProtocol": MAX_COMPATIBLE_PROTOCOL,
        "deviceId": rt.profile.device_id,
        "deviceName": rt.profile.device_name,
        "platform": rt.profile.platform,
        "transportKind": "http-lan",
        "localListenAddr": primary_url,
        "localLanUrls": all_urls,
        "resources": measure_resources()
    }))
}

pub(super) async fn get_peer_info(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Json<PeerInfo> {
    record_inbound_peer(&state, &headers, 0, 0);
    let rt = state.runtime.lock().expect("runtime mutex");
    let count = rt
        .engine
        .store
        .list_all_bundle_ids()
        .map(|v| v.len())
        .unwrap_or(0);
    Json(PeerInfo {
        device_id: rt.profile.device_id.clone(),
        device_name: rt.profile.device_name.clone(),
        platform: rt.profile.platform.clone(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        bundle_count: count,
        protocol_version: PROTOCOL_VERSION,
        min_compatible_protocol: MIN_COMPATIBLE_PROTOCOL,
        max_compatible_protocol: MAX_COMPATIBLE_PROTOCOL,
        capabilities: default_capabilities(),
        policy_digest: Some(rt.engine.mesh_policies().policy_digest()),
    })
}

pub(super) async fn get_peer_adapter_templates(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Json<Vec<PeerAdapterTemplate>> {
    record_inbound_peer(&state, &headers, 0, 0);
    let rt = state.runtime.lock().expect("runtime mutex");
    let templates: Vec<PeerAdapterTemplate> = rt
        .engine
        .active_adapters()
        .values()
        .map(|entry| {
            let source_count = parse_adapter_yaml(&entry.config_yaml)
                .map(|p| p.document.sources.len())
                .unwrap_or(1);
            PeerAdapterTemplate {
                id: entry.adapter_id.clone(),
                revision: entry.revision.clone(),
                source_count,
                config_yaml: entry.config_yaml.clone(),
            }
        })
        .collect();
    Json(templates)
}

pub(super) async fn get_peers_adapter_templates(State(state): State<AppState>) -> Json<Value> {
    let peers_snapshot = {
        let rt = state.runtime.lock().expect("runtime mutex");
        rt.peers.clone()
    };
    let mut items = Vec::new();
    for peer in peers_snapshot {
        if let Ok(templates) = state
            .peer_client
            .fetch_adapter_templates(&peer.base_url)
            .await
        {
            for tpl in templates {
                items.push(json!({
                    "id": tpl.id,
                    "revision": tpl.revision,
                    "sourceCount": tpl.source_count,
                    "configYaml": tpl.config_yaml,
                    "fromPeerId": peer.id,
                    "fromPeerName": peer.name,
                    "fromPlatform": peer.platform
                }));
            }
        }
    }
    Json(json!({"templates": items}))
}

pub(super) async fn get_peer_bundles(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Json<Vec<String>> {
    record_inbound_peer(&state, &headers, 0, 0);
    let caller_id = caller_device_id(&headers);
    let rt = state.runtime.lock().expect("runtime mutex");
    let local_id = rt.profile.device_id.clone();
    let all_ids = rt.engine.store.list_all_bundle_ids().unwrap_or_default();
    let Some(target_peer) = caller_id else {
        return Json(all_ids);
    };
    let policies = rt.engine.mesh_policies();
    let filtered: Vec<String> = all_ids
        .into_iter()
        .filter(|id| {
            let Ok(bytes) = rt.engine.store.read_bundle(id) else {
                return false;
            };
            let Ok(bundle) = serde_json::from_slice::<SyncBundle>(&bytes) else {
                return false;
            };
            SyncPipeline::bundle_allowed_outbound(policies, &local_id, &target_peer, &bundle)
        })
        .collect();
    Json(filtered)
}

pub(super) async fn get_peer_bundle_by_id(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(bundle_id): AxumPath<String>,
) -> impl IntoResponse {
    let caller_id = caller_device_id(&headers);
    let bytes_res = {
        let rt = state.runtime.lock().expect("runtime mutex");
        let raw = rt.engine.store.read_bundle(&bundle_id);
        match (raw, caller_id) {
            (Ok(bytes), Some(target_peer)) => {
                if let Ok(bundle) = serde_json::from_slice::<SyncBundle>(&bytes)
                    && !SyncPipeline::bundle_allowed_outbound(
                        rt.engine.mesh_policies(),
                        &rt.profile.device_id,
                        &target_peer,
                        &bundle,
                    )
                {
                    return StatusCode::FORBIDDEN.into_response();
                }
                Ok(bytes)
            }
            (other, _) => other,
        }
    };
    match bytes_res {
        Ok(bytes) => {
            record_inbound_peer(&state, &headers, 0, 1);
            (StatusCode::OK, bytes).into_response()
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(super) async fn post_peer_bundle(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let sender_header = caller_device_id(&headers);
    let ingest_res = {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let local_id = rt.profile.device_id.clone();
        let sender_id = sender_header.unwrap_or_else(|| {
            serde_json::from_slice::<SyncBundle>(&body)
                .map(|b| b.origin_device)
                .unwrap_or_else(|_| "unknown-peer".to_string())
        });
        let res = SyncPipeline::ingest_bundle_bytes_with_policy(
            &mut rt.engine,
            &local_id,
            &sender_id,
            &body,
        );
        if let Ok((Some(ref bundle), _)) = res {
            super::delivery::apply_auto_delivery_for_bundle(&mut rt, &sender_id, bundle);
        }
        res
    };
    match ingest_res {
        Ok((Some(bundle), _)) => {
            record_inbound_peer(&state, &headers, 1, 0);
            (
                StatusCode::OK,
                Json(json!({"ingested": true, "bundleId": bundle.bundle_id})),
            )
        }
        Ok((None, filtered)) => {
            record_inbound_peer(&state, &headers, 0, 0);
            if filtered {
                (
                    StatusCode::OK,
                    Json(json!({"ingested": false, "filteredByPolicy": true})),
                )
            } else {
                (
                    StatusCode::OK,
                    Json(json!({"ingested": false, "duplicate": true})),
                )
            }
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": err.to_string()})),
        ),
    }
}

pub(super) async fn get_peers(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let now = Utc::now();
    let mut seen_ids = BTreeSet::new();
    let mut peers: Vec<Value> = rt
        .peers
        .iter()
        .map(|p| {
            seen_ids.insert(p.id.clone());
            let st = rt.peer_stats.get(&p.id);
            let live_inbound = rt
                .inbound_peers
                .get(&p.id)
                .filter(|inb| (now - inb.last_seen_at).num_seconds() <= INBOUND_PEER_TTL_SECS);
            let outbound_online = st.map(|s| s.online).unwrap_or(false);
            let online = outbound_online || live_inbound.is_some();
            let last_error = if online {
                None
            } else {
                st.and_then(|s| s.last_error.clone())
            };
            let compat_detail = if outbound_online {
                st.and_then(|s| s.compatibility_detail.clone())
            } else if live_inbound.is_some() {
                Some("Connected via inbound LAN sync".to_string())
            } else {
                st.and_then(|s| s.compatibility_detail.clone())
            };
            let compat_level = if outbound_online {
                st.and_then(|s| s.compatibility)
            } else if let Some(inb) = live_inbound {
                if inb.version.as_deref() == Some(env!("CARGO_PKG_VERSION")) {
                    Some(CompatibilityLevel::ExactMatch)
                } else {
                    Some(CompatibilityLevel::Compatible)
                }
            } else {
                st.and_then(|s| s.compatibility)
            };
            let policy = rt
                .engine
                .mesh_policies()
                .effective_pair(&rt.profile.device_id, &p.id)
                .view_for(&rt.profile.device_id, &p.id);
            let route_count = rt.engine.mesh_policies().routes_for_device(&p.id).len();
            json!({
                "id": p.id,
                "name": p.name,
                "baseUrl": p.base_url,
                "platform": p.platform,
                "online": online,
                "latencyMs": st.and_then(|s| s.latency_ms),
                "pulledBundles": st.map(|s| s.pulled_bundles).unwrap_or(0)
                    + live_inbound.map(|i| i.received_bundles).unwrap_or(0),
                "pushedBundles": st.map(|s| s.pushed_bundles).unwrap_or(0)
                    + live_inbound.map(|i| i.served_bundles).unwrap_or(0),
                "lastError": last_error,
                "remoteVersion": st
                    .and_then(|s| s.remote_version.clone())
                    .or_else(|| live_inbound.and_then(|i| i.version.clone())),
                "protocolVersion": st
                    .and_then(|s| s.protocol_version)
                    .or_else(|| live_inbound.and_then(|i| i.protocol_version)),
                "compatibility": compat_level,
                "compatibilityDetail": compat_detail,
                "addedAt": format_utc_millis(p.added_at),
                "policy": policy,
                "routeCount": route_count
            })
        })
        .collect();

    for inbound in rt.inbound_peers.values() {
        if seen_ids.contains(&inbound.device_id) {
            continue;
        }
        if (now - inbound.last_seen_at).num_seconds() > INBOUND_PEER_TTL_SECS {
            continue;
        }
        let compat = if inbound.version.as_deref() == Some(env!("CARGO_PKG_VERSION")) {
            Some(CompatibilityLevel::ExactMatch)
        } else {
            Some(CompatibilityLevel::Compatible)
        };
        peers.push(json!({
            "id": inbound.device_id,
            "name": inbound.device_name,
            "baseUrl": inbound.listen_url,
            "platform": inbound.platform,
            "online": true,
            "latencyMs": null,
            "pulledBundles": inbound.received_bundles,
            "pushedBundles": inbound.served_bundles,
            "lastError": null,
            "remoteVersion": inbound.version,
            "protocolVersion": inbound.protocol_version,
            "compatibility": compat,
            "compatibilityDetail": "Connected via inbound LAN sync",
            "addedAt": format_utc_millis(inbound.first_seen_at),
            "policy": rt
                .engine
                .mesh_policies()
                .effective_pair(&rt.profile.device_id, &inbound.device_id)
                .view_for(&rt.profile.device_id, &inbound.device_id),
            "routeCount": rt.engine.mesh_policies().routes_for_device(&inbound.device_id).len()
        }));
    }

    Json(json!({"peers": peers}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AddPeerPayload {
    base_url: String,
    name: Option<String>,
    platform: Option<String>,
}

pub(super) async fn post_add_peer(
    State(state): State<AppState>,
    Json(body): Json<AddPeerPayload>,
) -> impl IntoResponse {
    let normalized = match normalize_url(&body.base_url) {
        Ok(u) => u,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": err.to_string()})),
            );
        }
    };
    let (local_device_id, local_identity) = {
        let rt = state.runtime.lock().expect("runtime mutex");
        let (primary_url, _) = resolve_advertised_urls(rt.bind_addr);
        (
            rt.profile.device_id.clone(),
            LocalPeerIdentity {
                device_id: rt.profile.device_id.clone(),
                device_name: rt.profile.device_name.clone(),
                platform: rt.profile.platform.clone(),
                listen_url: primary_url,
            },
        )
    };
    let quick_client = PeerClient::with_identity(Duration::from_millis(2500), Some(local_identity));
    let probe_res = quick_client.fetch_info(&normalized).await;
    let probe_err = probe_res.as_ref().err().map(|e| e.to_string());
    let probed = probe_res.ok();
    if let Some((ref info, _)) = probed
        && info.device_id == local_device_id
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "cannot add this local device as its own peer"})),
        );
    }
    let (
        peer_id,
        name,
        platform,
        online,
        latency_ms,
        remote_version,
        protocol_version,
        compatibility,
        compatibility_detail,
        last_error,
    ) = match probed {
        Some((info, rtt)) => {
            let compat = evaluate_compatibility(env!("CARGO_PKG_VERSION"), &info);
            let incompat_err = if compat.level == CompatibilityLevel::Incompatible {
                Some(compat.detail.clone())
            } else {
                None
            };
            (
                info.device_id,
                body.name
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(info.device_name),
                info.platform,
                true,
                Some(rtt),
                Some(info.version),
                Some(info.protocol_version),
                Some(compat.level),
                Some(compat.detail),
                incompat_err,
            )
        }
        None => {
            let matched_inbound = {
                let rt = state.runtime.lock().expect("runtime mutex");
                let now = Utc::now();
                rt.inbound_peers
                    .values()
                    .find(|inb| {
                        (now - inb.last_seen_at).num_seconds() <= INBOUND_PEER_TTL_SECS
                            && normalize_url(&inb.listen_url).ok().as_deref()
                                == Some(normalized.as_str())
                    })
                    .cloned()
            };
            if let Some(inb) = matched_inbound {
                let compat = if inb.version.as_deref() == Some(env!("CARGO_PKG_VERSION")) {
                    CompatibilityLevel::ExactMatch
                } else {
                    CompatibilityLevel::Compatible
                };
                (
                    inb.device_id,
                    body.name
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(inb.device_name),
                    inb.platform,
                    true,
                    None,
                    inb.version,
                    inb.protocol_version,
                    Some(compat),
                    Some("Connected via inbound LAN sync".to_string()),
                    None,
                )
            } else {
                (
                    format!("peer-{}", &Uuid::new_v4().to_string()[..8]),
                    body.name
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| normalized.clone()),
                    body.platform.unwrap_or_else(|| "unknown".into()),
                    false,
                    None,
                    None,
                    None,
                    None,
                    None,
                    probe_err,
                )
            }
        }
    };
    let cfg = PeerConfig {
        id: peer_id.clone(),
        name,
        base_url: normalized.clone(),
        platform,
        added_at: Utc::now(),
    };
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        rt.peers
            .retain(|p| p.base_url != normalized && p.id != peer_id);
        rt.peers.push(cfg);
        rt.peer_stats.insert(
            peer_id,
            PeerSyncStats {
                peer_url: normalized,
                online,
                latency_ms,
                pulled_bundles: 0,
                pushed_bundles: 0,
                last_error,
                remote_version,
                protocol_version,
                compatibility,
                compatibility_detail,
            },
        );
        let _ = write_json_atomic(&rt.engine.data_dir().join("peers.json"), &rt.peers);
    }
    (StatusCode::OK, get_peers(State(state)).await)
}

pub(super) async fn delete_peer(
    State(state): State<AppState>,
    AxumPath(peer_id): AxumPath<String>,
) -> Json<Value> {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        rt.peers.retain(|p| p.id != peer_id);
        rt.peer_stats.remove(&peer_id);
        rt.inbound_peers.remove(&peer_id);
        let _ = write_json_atomic(&rt.engine.data_dir().join("peers.json"), &rt.peers);
    }
    get_peers(State(state)).await
}

pub(super) async fn post_discover_peers(State(state): State<AppState>) -> Json<Value> {
    let (local_id, port, local_urls) = {
        let rt = state.runtime.lock().expect("runtime mutex");
        let (_, all_urls) = resolve_advertised_urls(rt.bind_addr);
        (rt.profile.device_id.clone(), rt.bind_addr.port(), all_urls)
    };
    let target_port = if port == 0 { 18790 } else { port };
    let mut found = discover_lan_peers_comprehensive(
        target_port,
        &local_id,
        &local_urls,
        Duration::from_millis(1600),
    )
    .await;
    let seen_ids: BTreeSet<String> = found.iter().filter_map(|d| d.device_id.clone()).collect();
    let seen_urls: BTreeSet<String> = found.iter().map(|d| d.base_url.clone()).collect();
    {
        let rt = state.runtime.lock().expect("runtime mutex");
        let now = Utc::now();
        for inb in rt.inbound_peers.values() {
            if (now - inb.last_seen_at).num_seconds() > INBOUND_PEER_TTL_SECS {
                continue;
            }
            if seen_ids.contains(&inb.device_id) || seen_urls.contains(&inb.listen_url) {
                continue;
            }
            let host_port = inb
                .listen_url
                .strip_prefix("http://")
                .or_else(|| inb.listen_url.strip_prefix("https://"))
                .unwrap_or(&inb.listen_url);
            let mut parts = host_port.split(':');
            let host = parts.next().unwrap_or(host_port).to_string();
            let port_num = parts
                .next()
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(18790);
            found.push(DiscoveredPeer {
                instance_name: inb.device_name.clone(),
                host,
                port: port_num,
                base_url: inb.listen_url.clone(),
                device_id: Some(inb.device_id.clone()),
                version: inb.version.clone(),
                platform: Some(inb.platform.clone()),
                discovery_source: Some("inbound".to_string()),
            });
        }
    }
    Json(json!({"discovered": found}))
}

pub(super) async fn post_sync_now(State(state): State<AppState>) -> Json<Value> {
    Json(state.run_sync_cycle().await)
}

pub(super) async fn get_network(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let now = Utc::now();
    let (primary_url, all_lan_urls) = resolve_advertised_urls(rt.bind_addr);
    let mut devices = vec![json!({
        "deviceId": rt.profile.device_id,
        "deviceName": rt.profile.device_name,
        "platform": rt.profile.platform,
        "online": true,
        "isLocal": true,
        "endpointHint": primary_url,
        "latencyMs": 0,
        "transportMode": "direct-lan-http"
    })];
    let mut edges = Vec::new();
    let mut seen_ids = BTreeSet::new();
    for peer in &rt.peers {
        seen_ids.insert(peer.id.clone());
        let st = rt.peer_stats.get(&peer.id);
        let inbound_live = rt
            .inbound_peers
            .get(&peer.id)
            .is_some_and(|inb| (now - inb.last_seen_at).num_seconds() <= INBOUND_PEER_TTL_SECS);
        let online = st.map(|s| s.online).unwrap_or(false) || inbound_live;
        let latency = st.and_then(|s| s.latency_ms);
        devices.push(json!({
            "deviceId": peer.id,
            "deviceName": peer.name,
            "platform": peer.platform,
            "online": online,
            "isLocal": false,
            "endpointHint": peer.base_url,
            "latencyMs": latency,
            "transportMode": if online { "direct-lan-http" } else { "offline" }
        }));
        let policy = rt
            .engine
            .mesh_policies()
            .effective_pair(&rt.profile.device_id, &peer.id)
            .view_for(&rt.profile.device_id, &peer.id);
        edges.push(json!({
            "id": format!("edge-{}", peer.id),
            "source": rt.profile.device_id,
            "target": peer.id,
            "protocolLabel": "LAN HTTP Sync",
            "state": if online { "direct" } else { "offline" },
            "latencyMs": latency,
            "direction": policy.direction,
            "isCustom": policy.is_custom,
            "relayEnabled": policy.relay_enabled
        }));
    }
    for inbound in rt.inbound_peers.values() {
        if seen_ids.contains(&inbound.device_id) {
            continue;
        }
        if (now - inbound.last_seen_at).num_seconds() > INBOUND_PEER_TTL_SECS {
            continue;
        }
        devices.push(json!({
            "deviceId": inbound.device_id,
            "deviceName": inbound.device_name,
            "platform": inbound.platform,
            "online": true,
            "isLocal": false,
            "endpointHint": inbound.listen_url,
            "latencyMs": null,
            "transportMode": "direct-lan-http"
        }));
        let policy = rt
            .engine
            .mesh_policies()
            .effective_pair(&rt.profile.device_id, &inbound.device_id)
            .view_for(&rt.profile.device_id, &inbound.device_id);
        edges.push(json!({
            "id": format!("edge-in-{}", inbound.device_id),
            "source": rt.profile.device_id,
            "target": inbound.device_id,
            "protocolLabel": "LAN HTTP Sync",
            "state": "direct",
            "latencyMs": null,
            "direction": policy.direction,
            "isCustom": policy.is_custom,
            "relayEnabled": policy.relay_enabled
        }));
    }
    Json(json!({
        "localDeviceId": rt.profile.device_id,
        "localDeviceName": rt.profile.device_name,
        "localListenAddr": primary_url,
        "localLanUrls": all_lan_urls,
        "devices": devices,
        "edges": edges,
        "diagnosticTarget": rt.last_diagnostic_target,
        "diagnosticSteps": rt.last_diagnostic_steps
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DiagnosePayload {
    target: String,
}

pub(super) async fn post_network_diagnose(
    State(state): State<AppState>,
    Json(body): Json<DiagnosePayload>,
) -> Json<Value> {
    let report = diagnose_peer(&body.target);
    let normalized_target = normalize_url(&body.target).ok();
    let target_host = body
        .target
        .trim()
        .strip_prefix("http://")
        .or_else(|| body.target.trim().strip_prefix("https://"))
        .unwrap_or(body.target.trim())
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_string();
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let now = Utc::now();
        let matched_inbound = rt
            .inbound_peers
            .values()
            .find(|inb| {
                if (now - inb.last_seen_at).num_seconds() > INBOUND_PEER_TTL_SECS {
                    return false;
                }
                let url_match = normalized_target.as_deref().is_some_and(|norm| {
                    normalize_url(&inb.listen_url).ok().as_deref() == Some(norm)
                });
                let host_match = !target_host.is_empty() && inb.listen_url.contains(&target_host);
                url_match || host_match
            })
            .cloned();

        let outbound_blocked = report.steps.iter().any(|s| s.status == "blocked");
        let mut steps_json: Vec<Value> = report
            .steps
            .into_iter()
            .map(|mut s| {
                if matched_inbound.is_some()
                    && s.layer_name == "TCP Reachability"
                    && s.status == "blocked"
                {
                    s.status = "ok".into();
                    s.detail = format!("Outbound TCP blocked by peer NAT ({})", body.target.trim());
                    s.suggestion = None;
                }
                json!({
                    "step": s.step,
                    "layerName": s.layer_name,
                    "status": s.status,
                    "detail": s.detail,
                    "suggestion": s.suggestion,
                    "observedAt": format_utc_millis(report.evaluated_at)
                })
            })
            .collect();

        if let Some(inb) = matched_inbound {
            let secs_ago = (now - inb.last_seen_at).num_seconds().max(0);
            let detail = if outbound_blocked {
                format!(
                    "Connected via inbound bidirectional LAN sync from {} (last active {}s ago); reverse TCP is not required",
                    inb.device_name, secs_ago
                )
            } else {
                format!(
                    "Inbound bidirectional LAN sync from {} also active (last active {}s ago)",
                    inb.device_name, secs_ago
                )
            };
            steps_json.push(json!({
                "step": 3,
                "layerName": "Inbound Bidirectional Channel",
                "status": "ok",
                "detail": detail,
                "suggestion": Value::Null,
                "observedAt": format_utc_millis(report.evaluated_at)
            }));
        }

        rt.last_diagnostic_target = body.target;
        rt.last_diagnostic_steps = steps_json;
    }
    get_network(State(state)).await
}
