use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::Utc;
use loom_adapter::parse_adapter_yaml;
use loom_core::pipeline::SyncPipeline;
use loom_core::uhl::format_utc_millis;
use loom_net::diagnostics::diagnose_peer;
use loom_net::discovery::discover_lan_peers;
use loom_net::lan_ip::resolve_advertised_urls;
use loom_net::peer::{
    CompatibilityLevel, MAX_COMPATIBLE_PROTOCOL, MIN_COMPATIBLE_PROTOCOL, PROTOCOL_VERSION,
    PeerAdapterTemplate, PeerConfig, PeerInfo, PeerSyncStats, default_capabilities,
    evaluate_compatibility, normalize_url,
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{AppState, measure_resources};
use crate::state_io::write_json_atomic;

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

pub(super) async fn get_peer_info(State(state): State<AppState>) -> Json<PeerInfo> {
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
    })
}

pub(super) async fn get_peer_adapter_templates(
    State(state): State<AppState>,
) -> Json<Vec<PeerAdapterTemplate>> {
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

pub(super) async fn get_peer_bundles(State(state): State<AppState>) -> Json<Vec<String>> {
    let rt = state.runtime.lock().expect("runtime mutex");
    Json(rt.engine.store.list_all_bundle_ids().unwrap_or_default())
}

pub(super) async fn get_peer_bundle_by_id(
    State(state): State<AppState>,
    AxumPath(bundle_id): AxumPath<String>,
) -> impl IntoResponse {
    let rt = state.runtime.lock().expect("runtime mutex");
    match rt.engine.store.read_bundle(&bundle_id) {
        Ok(bytes) => (StatusCode::OK, bytes).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(super) async fn post_peer_bundle(
    State(state): State<AppState>,
    body: Bytes,
) -> impl IntoResponse {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    match SyncPipeline::ingest_bundle_bytes(&mut rt.engine, &body) {
        Ok(Some(bundle)) => (
            StatusCode::OK,
            Json(json!({"ingested": true, "bundleId": bundle.bundle_id})),
        ),
        Ok(None) => (
            StatusCode::OK,
            Json(json!({"ingested": false, "duplicate": true})),
        ),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": err.to_string()})),
        ),
    }
}

pub(super) async fn get_peers(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let peers: Vec<Value> = rt
        .peers
        .iter()
        .map(|p| {
            let st = rt.peer_stats.get(&p.id);
            json!({
                "id": p.id,
                "name": p.name,
                "baseUrl": p.base_url,
                "platform": p.platform,
                "online": st.map(|s| s.online).unwrap_or(false),
                "latencyMs": st.and_then(|s| s.latency_ms),
                "pulledBundles": st.map(|s| s.pulled_bundles).unwrap_or(0),
                "pushedBundles": st.map(|s| s.pushed_bundles).unwrap_or(0),
                "lastError": st.and_then(|s| s.last_error.clone()),
                "remoteVersion": st.and_then(|s| s.remote_version.clone()),
                "protocolVersion": st.and_then(|s| s.protocol_version),
                "compatibility": st.and_then(|s| s.compatibility),
                "compatibilityDetail": st.and_then(|s| s.compatibility_detail.clone()),
                "addedAt": format_utc_millis(p.added_at)
            })
        })
        .collect();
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
    let local_device_id = state
        .runtime
        .lock()
        .expect("runtime mutex")
        .profile
        .device_id
        .clone();
    let probed = state.peer_client.fetch_info(&normalized).await.ok();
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
        None => (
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
            None,
        ),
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
        let _ = write_json_atomic(&rt.engine.data_dir().join("peers.json"), &rt.peers);
    }
    get_peers(State(state)).await
}

pub(super) async fn post_discover_peers(State(state): State<AppState>) -> Json<Value> {
    let (local_id, local_urls) = {
        let rt = state.runtime.lock().expect("runtime mutex");
        let (_, all_urls) = resolve_advertised_urls(rt.bind_addr);
        (rt.profile.device_id.clone(), all_urls)
    };
    let found: Vec<_> =
        tokio::task::spawn_blocking(|| discover_lan_peers(Duration::from_millis(1200)))
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|peer| {
                peer.device_id.as_deref() != Some(local_id.as_str())
                    && !local_urls.iter().any(|u| u == &peer.base_url)
            })
            .collect();
    Json(json!({"discovered": found}))
}

pub(super) async fn post_sync_now(State(state): State<AppState>) -> Json<Value> {
    Json(state.run_sync_cycle().await)
}

pub(super) async fn get_network(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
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
    for peer in &rt.peers {
        let st = rt.peer_stats.get(&peer.id);
        let online = st.map(|s| s.online).unwrap_or(false);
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
        edges.push(json!({
            "id": format!("edge-{}", peer.id),
            "source": rt.profile.device_id,
            "target": peer.id,
            "protocolLabel": "LAN HTTP Sync",
            "state": if online { "direct" } else { "offline" },
            "latencyMs": latency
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
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        rt.last_diagnostic_target = body.target;
        rt.last_diagnostic_steps = report
            .steps
            .into_iter()
            .map(|s| {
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
    }
    get_network(State(state)).await
}
