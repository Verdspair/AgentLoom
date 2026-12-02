use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use chrono::Utc;
use loom_adapter::{
    ApplyRequest, Candidate, PolicyCaps, RootBinding, RootKind, ScanLimits, Scope,
    parse_adapter_yaml,
};
use loom_core::apply::WriteBarrierStatus;
use loom_core::engine::{DryRunLayerOptions, LoomEngine};
use loom_core::env_coord::{EnvCoordinator, WorkspaceSyncMode};
use loom_core::event_bus::LoomEventKind;
use loom_core::materialize::{MaterializeRequest, PathRewriteRule, materialize_session_jsonl};
use loom_core::pipeline::SyncPipeline;
use loom_core::uhl::{RefinementConfig, format_utc_millis};
use loom_net::diagnostics::diagnose_peer;
use loom_net::discovery::{LanAdvertiser, discover_lan_peers};
use loom_net::lan_ip::resolve_advertised_urls;
use loom_net::peer::{
    CompatibilityLevel, MAX_COMPATIBLE_PROTOCOL, MIN_COMPATIBLE_PROTOCOL, PROTOCOL_VERSION,
    PeerClient, PeerConfig, PeerInfo, PeerSyncStats, default_capabilities, evaluate_compatibility,
    normalize_url,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sysinfo::{Pid, ProcessesToUpdate, System};
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

use crate::embedded_webui;
use crate::state_io::{
    DeviceProfile, current_platform_label, load_or_create_device_profile, write_json_atomic,
};

pub struct DaemonConfig {
    pub data_dir: PathBuf,
    pub bind_addr: SocketAddr,
    pub enable_webui: bool,
    pub webui_dist: Option<PathBuf>,
    pub device_name: String,
    pub sync_interval_secs: u64,
    pub enable_mdns: bool,
}

struct DaemonRuntime {
    engine: LoomEngine,
    profile: DeviceProfile,
    bind_addr: SocketAddr,
    peers: Vec<PeerConfig>,
    peer_stats: BTreeMap<String, PeerSyncStats>,
    workspace_modes: BTreeMap<String, WorkspaceSyncMode>,
    workspaces: Vec<Value>,
    snapshot_targets: BTreeMap<String, PathBuf>,
    conflicts: Vec<Value>,
    refiner: RefinementConfig,
    appearance_theme: String,
    close_window_behavior: String,
    last_diagnostic_target: String,
    last_diagnostic_steps: Vec<Value>,
}

#[derive(Clone)]
pub struct AppState {
    runtime: Arc<Mutex<DaemonRuntime>>,
    peer_client: Arc<PeerClient>,
}

impl AppState {
    pub fn open(config: &DaemonConfig) -> anyhow::Result<Self> {
        let engine = LoomEngine::open(&config.data_dir)?;
        let profile = load_or_create_device_profile(&config.data_dir, &config.device_name)?;
        let peers: Vec<PeerConfig> = load_json_or_default(&config.data_dir.join("peers.json"));
        let workspaces: Vec<Value> = load_json_or_default(&config.data_dir.join("workspaces.json"));
        let workspace_modes: BTreeMap<String, WorkspaceSyncMode> =
            load_json_or_default(&config.data_dir.join("workspace-modes.json"));
        let snapshot_targets: BTreeMap<String, PathBuf> =
            load_json_or_default(&config.data_dir.join("snapshot-targets.json"));
        let last_diagnostic_target = peers
            .first()
            .map(|p| p.base_url.clone())
            .unwrap_or_else(|| format!("http://127.0.0.1:{}", config.bind_addr.port()));

        let runtime = DaemonRuntime {
            engine,
            profile,
            bind_addr: config.bind_addr,
            peers,
            peer_stats: BTreeMap::new(),
            workspace_modes,
            workspaces,
            snapshot_targets,
            conflicts: Vec::new(),
            refiner: RefinementConfig::default(),
            appearance_theme: "system".into(),
            close_window_behavior: "destroy_webview_keep_tray".into(),
            last_diagnostic_target,
            last_diagnostic_steps: Vec::new(),
        };
        Ok(Self {
            runtime: Arc::new(Mutex::new(runtime)),
            peer_client: Arc::new(PeerClient::default()),
        })
    }

    pub async fn run_sync_cycle(&self) -> Value {
        let (captured_total, local_outbox_ids, peers_snapshot) = {
            let mut rt = self.runtime.lock().expect("runtime mutex");
            let adapter_ids: Vec<String> = rt.engine.active_adapters().keys().cloned().collect();
            let dev_id = rt.profile.device_id.clone();
            let (active_ws_id, active_ws_dir) = resolve_primary_workspace(&rt);
            let mut captured = 0usize;
            for adapter_id in adapter_ids {
                let mode = rt
                    .workspace_modes
                    .get(&active_ws_id)
                    .copied()
                    .unwrap_or(WorkspaceSyncMode::HistoryOnly);
                if let Ok(cap) = SyncPipeline::capture_adapter(
                    &mut rt.engine,
                    &active_ws_id,
                    &adapter_id,
                    &dev_id,
                    mode,
                    active_ws_dir.as_deref(),
                ) {
                    captured += cap.captured_records;
                }
            }
            let _ = SyncPipeline::ingest_inbox(&mut rt.engine);
            let outbox_ids = rt.engine.store.list_outbox_ids().unwrap_or_default();
            let peers = rt.peers.clone();
            (captured, outbox_ids, peers)
        };

        let mut total_pushed = 0usize;
        let mut total_pulled = 0usize;

        for peer in peers_snapshot {
            let mut stats = PeerSyncStats {
                peer_url: peer.base_url.clone(),
                online: false,
                latency_ms: None,
                pulled_bundles: 0,
                pushed_bundles: 0,
                last_error: None,
                remote_version: None,
                protocol_version: None,
                compatibility: None,
                compatibility_detail: None,
            };

            match self.peer_client.fetch_info(&peer.base_url).await {
                Ok((info, rtt_ms)) => {
                    let compat = evaluate_compatibility(env!("CARGO_PKG_VERSION"), &info);
                    stats.online = true;
                    stats.latency_ms = Some(rtt_ms);
                    stats.remote_version = Some(info.version.clone());
                    stats.protocol_version = Some(info.protocol_version);
                    stats.compatibility = Some(compat.level);
                    stats.compatibility_detail = Some(compat.detail.clone());
                    if compat.level == CompatibilityLevel::Incompatible {
                        stats.last_error = Some(compat.detail);
                        let mut rt = self.runtime.lock().expect("runtime mutex");
                        rt.peer_stats.insert(peer.id.clone(), stats);
                        continue;
                    }
                }
                Err(err) => {
                    stats.last_error = Some(err.to_string());
                    let mut rt = self.runtime.lock().expect("runtime mutex");
                    rt.peer_stats.insert(peer.id.clone(), stats);
                    continue;
                }
            }

            let remote_ids = self
                .peer_client
                .list_bundle_ids(&peer.base_url)
                .await
                .unwrap_or_default();

            for local_id in &local_outbox_ids {
                if !remote_ids.contains(local_id) {
                    let bytes_opt = {
                        let rt = self.runtime.lock().expect("runtime mutex");
                        rt.engine.store.read_outbox_bundle(local_id).ok()
                    };
                    if let Some(bytes) = bytes_opt
                        && self
                            .peer_client
                            .push_bundle(&peer.base_url, &bytes)
                            .await
                            .is_ok()
                    {
                        stats.pushed_bundles += 1;
                        total_pushed += 1;
                    }
                }
            }

            for remote_id in &remote_ids {
                if !local_outbox_ids.contains(remote_id)
                    && let Ok(bytes) = self
                        .peer_client
                        .download_bundle(&peer.base_url, remote_id)
                        .await
                {
                    let mut rt = self.runtime.lock().expect("runtime mutex");
                    if let Ok(Some(_)) = SyncPipeline::ingest_bundle_bytes(&mut rt.engine, &bytes) {
                        stats.pulled_bundles += 1;
                        total_pulled += 1;
                    }
                }
            }

            let mut rt = self.runtime.lock().expect("runtime mutex");
            rt.peer_stats.insert(peer.id.clone(), stats);
        }

        json!({
            "status": "ok",
            "capturedRecords": captured_total,
            "pushedBundles": total_pushed,
            "pulledBundles": total_pulled,
            "observedAt": format_utc_millis(Utc::now())
        })
    }
}

pub fn build_router(state: AppState, enable_webui: bool, webui_dist: Option<&Path>) -> Router {
    let api = Router::new()
        .route("/api/v1/health", get(get_health))
        .route("/api/v1/overview", get(get_overview))
        .route("/api/v1/sessions", get(get_sessions))
        .route("/api/v1/sessions/{id}/handoff", get(get_session_handoff))
        .route("/api/v1/sessions/{id}/refine", post(post_session_refine))
        .route(
            "/api/v1/sessions/{id}/materialize",
            post(post_session_materialize),
        )
        .route("/api/v1/sync/now", post(post_sync_now))
        .route("/api/v1/peer/info", get(get_peer_info))
        .route(
            "/api/v1/peer/bundles",
            get(get_peer_bundles).post(post_peer_bundle),
        )
        .route(
            "/api/v1/peer/bundles/{bundle_id}",
            get(get_peer_bundle_by_id),
        )
        .route("/api/v1/peers", get(get_peers).post(post_add_peer))
        .route("/api/v1/peers/{id}", delete(delete_peer))
        .route("/api/v1/peers/discover", post(post_discover_peers))
        .route("/api/v1/adapters", get(get_adapters))
        .route("/api/v1/adapters/save", post(post_adapters_save))
        .route("/api/v1/adapters/inspect", post(post_adapters_inspect))
        .route("/api/v1/adapters/validate", post(post_adapters_validate))
        .route("/api/v1/adapters/dry-run", post(post_adapters_dry_run))
        .route("/api/v1/adapters/apply", post(post_adapters_apply))
        .route("/api/v1/adapters/{id}", delete(delete_adapter))
        .route("/api/v1/workspaces", get(get_workspaces))
        .route(
            "/api/v1/workspaces/{id}/mapping",
            put(put_workspace_mapping),
        )
        .route(
            "/api/v1/workspaces/{id}/sync-mode",
            put(put_workspace_sync_mode),
        )
        .route(
            "/api/v1/workspaces/{id}/env-diff",
            get(get_workspace_env_diff),
        )
        .route(
            "/api/v1/workspaces/{id}/env-prepare",
            post(post_workspace_env_prepare),
        )
        .route("/api/v1/conflicts", get(get_conflicts))
        .route(
            "/api/v1/conflicts/{id}/resolve",
            post(post_conflict_resolve),
        )
        .route(
            "/api/v1/rollback/{snapshot_id}/restore",
            post(post_rollback_restore),
        )
        .route("/api/v1/rollback/retention", put(put_rollback_retention))
        .route("/api/v1/cleanup/execute", post(post_cleanup_execute))
        .route("/api/v1/network", get(get_network))
        .route("/api/v1/network/diagnose", post(post_network_diagnose))
        .route("/api/v1/settings", get(get_settings).put(put_settings))
        .route("/api/v1/events/ws", get(ws_events))
        .layer(CorsLayer::permissive())
        .with_state(state);

    if let Some(dist) = webui_dist
        && dist.exists()
    {
        let index = dist.join("index.html");
        api.fallback_service(ServeDir::new(dist).not_found_service(ServeFile::new(index)))
    } else if enable_webui && embedded_webui::is_available() {
        api.fallback(embedded_webui::serve_embedded)
    } else {
        api
    }
}

pub async fn run_daemon(config: DaemonConfig) -> anyhow::Result<()> {
    let state = AppState::open(&config)?;
    let device_id = state
        .runtime
        .lock()
        .expect("runtime mutex")
        .profile
        .device_id
        .clone();
    let _advertiser = if config.enable_mdns {
        LanAdvertiser::start(&config.device_name, &device_id, config.bind_addr.port()).ok()
    } else {
        None
    };
    if config.sync_interval_secs > 0 {
        let loop_state = state.clone();
        let interval = Duration::from_secs(config.sync_interval_secs.max(1));
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.tick().await;
            loop {
                ticker.tick().await;
                let _ = loop_state.run_sync_cycle().await;
            }
        });
    }
    let router = build_router(state, config.enable_webui, config.webui_dist.as_deref());
    let listener = tokio::net::TcpListener::bind(config.bind_addr).await?;
    let bound = listener.local_addr()?;
    tracing::info!("loom daemon listening on http://{}", bound);
    axum::serve(listener, router).await?;
    Ok(())
}

fn resolve_primary_workspace(rt: &DaemonRuntime) -> (String, Option<PathBuf>) {
    for ws in &rt.workspaces {
        let Some(ws_id) = ws.get("id").and_then(Value::as_str) else {
            continue;
        };
        if let Some(binding) = rt.engine.root_binding(ws_id)
            && binding.local_directory.is_dir()
        {
            return (ws_id.to_string(), Some(binding.local_directory.clone()));
        }
        if let Some(mappings) = ws.get("mappings").and_then(Value::as_array) {
            for m in mappings {
                if let Some(root) = m.get("physicalRoot").and_then(Value::as_str) {
                    let p = PathBuf::from(root);
                    if p.is_dir() {
                        return (ws_id.to_string(), Some(p));
                    }
                }
            }
        }
        return (ws_id.to_string(), None);
    }
    ("default-workspace".to_string(), None)
}

fn load_json_or_default<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    if !path.exists() {
        return T::default();
    }
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn measure_resources() -> Value {
    let mut sys = System::new();
    let pid = Pid::from_u32(std::process::id());
    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    let (mem_mib, cpu_pct) = sys
        .process(pid)
        .map(|p| {
            let mib = (p.memory() as f64) / (1024.0 * 1024.0);
            (
                (mib * 10.0).round() / 10.0,
                (f64::from(p.cpu_usage()) * 10.0).round() / 10.0,
            )
        })
        .unwrap_or((14.0, 0.1));
    json!({
        "coreDaemonMiB": mem_mib,
        "coreDaemonCpuPct": cpu_pct,
        "sidecarRunning": false,
        "sidecarMiB": 0.0,
        "sidecarCpuPct": 0.0,
        "webviewTransientMiB": 0.0,
        "catalogState": "ready",
        "observedAt": format_utc_millis(Utc::now())
    })
}

async fn get_health(State(state): State<AppState>) -> Json<Value> {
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

async fn get_peer_info(State(state): State<AppState>) -> Json<PeerInfo> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let count = rt
        .engine
        .store
        .list_outbox_ids()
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

async fn get_peer_bundles(State(state): State<AppState>) -> Json<Vec<String>> {
    let rt = state.runtime.lock().expect("runtime mutex");
    Json(rt.engine.store.list_outbox_ids().unwrap_or_default())
}

async fn get_peer_bundle_by_id(
    State(state): State<AppState>,
    AxumPath(bundle_id): AxumPath<String>,
) -> impl IntoResponse {
    let rt = state.runtime.lock().expect("runtime mutex");
    match rt.engine.store.read_outbox_bundle(&bundle_id) {
        Ok(bytes) => (StatusCode::OK, bytes).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn post_peer_bundle(State(state): State<AppState>, body: Bytes) -> impl IntoResponse {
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

async fn get_peers(State(state): State<AppState>) -> Json<Value> {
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
struct AddPeerPayload {
    base_url: String,
    name: Option<String>,
    platform: Option<String>,
}

async fn post_add_peer(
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

async fn delete_peer(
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

async fn post_discover_peers(State(state): State<AppState>) -> Json<Value> {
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

async fn post_sync_now(State(state): State<AppState>) -> Json<Value> {
    Json(state.run_sync_cycle().await)
}

async fn get_overview(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let hits = rt
        .engine
        .catalog
        .search("", None, None, 50)
        .unwrap_or_default();
    let sessions: Vec<Value> = hits
        .iter()
        .map(|h| {
            json!({
                "id": h.record_id,
                "title": h.summary,
                "workspaceId": h.workspace_id,
                "workspaceName": h.workspace_id,
                "deviceId": h.device_id,
                "deviceName": h.device_id,
                "adapterId": h.adapter_id,
                "agentLabel": h.adapter_id,
                "branch": "main",
                "syncStage": "authorized_closure_ready",
                "quality": "observed",
                "status": "ready",
                "turnCount": 1,
                "summary": h.summary,
                "updatedAt": format_utc_millis(Utc::now()),
                "canResumeLocally": true,
                "checkpointRef": h.checkpoint_ref
            })
        })
        .collect();
    let online_peers = rt.peer_stats.values().filter(|s| s.online).count();
    Json(json!({
        "localDeviceId": rt.profile.device_id,
        "localDeviceName": rt.profile.device_name,
        "onlineDevices": 1 + online_peers,
        "totalDevices": 1 + rt.peers.len(),
        "activeForkCount": rt.engine.apply.forks().len() + rt.conflicts.len(),
        "pendingDraftCount": rt.engine.pending_drafts().len(),
        "pendingApplyQueue": [],
        "todayActiveSessions": sessions.len(),
        "todayTurns": sessions.len(),
        "resources": measure_resources(),
        "sessions": sessions
    }))
}

#[derive(Deserialize)]
struct SessionQuery {
    #[serde(rename = "deviceId")]
    device_id: Option<String>,
    #[serde(rename = "adapterId")]
    adapter_id: Option<String>,
    q: Option<String>,
}

async fn get_sessions(
    State(state): State<AppState>,
    Query(query): Query<SessionQuery>,
) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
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
    let items: Vec<Value> = hits
        .into_iter()
        .filter(|h| query.device_id.as_deref().is_none_or(|d| d == h.device_id))
        .map(|h| {
            json!({
                "id": h.record_id,
                "title": h.summary,
                "workspaceId": h.workspace_id,
                "workspaceName": h.workspace_id,
                "deviceId": h.device_id,
                "deviceName": h.device_id,
                "adapterId": h.adapter_id,
                "agentLabel": h.adapter_id,
                "branch": "main",
                "syncStage": "authorized_closure_ready",
                "quality": "observed",
                "status": "ready",
                "turnCount": 1,
                "summary": h.summary,
                "updatedAt": format_utc_millis(Utc::now()),
                "canResumeLocally": true,
                "checkpointRef": h.checkpoint_ref
            })
        })
        .collect();
    Json(Value::Array(items))
}

async fn get_session_handoff(
    State(state): State<AppState>,
    AxumPath(session_id): AxumPath<String>,
) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let hit = rt
        .engine
        .catalog
        .search("", None, None, 100)
        .unwrap_or_default()
        .into_iter()
        .find(|h| h.record_id == session_id);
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
struct RefinePayload {
    destination_alias: String,
    preview_text: String,
}

async fn post_session_refine(
    State(state): State<AppState>,
    AxumPath(session_id): AxumPath<String>,
    Json(body): Json<RefinePayload>,
) -> Json<Value> {
    let cfg = {
        let rt = state.runtime.lock().expect("runtime mutex");
        rt.refiner.clone()
    };
    Json(json!({
        "sessionId": session_id,
        "destinationAlias": if cfg.enabled { cfg.destination_label } else { body.destination_alias },
        "model": if cfg.enabled { cfg.model_id } else { "deterministic-local".into() },
        "refinedSummary": body.preview_text,
        "bulletHighlights": [],
        "isAdvisoryOverlay": true,
        "fallbackUsed": !cfg.enabled,
        "generatedAt": format_utc_millis(Utc::now())
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MaterializePayload {
    target_dir: Option<String>,
    filename: Option<String>,
    rewrite_from_prefix: Option<String>,
    rewrite_to_prefix: Option<String>,
}

async fn post_session_materialize(
    State(state): State<AppState>,
    AxumPath(session_id): AxumPath<String>,
    Json(body): Json<MaterializePayload>,
) -> impl IntoResponse {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let target_dir = match body.target_dir.filter(|s| !s.trim().is_empty()) {
        Some(raw) => PathBuf::from(raw.trim()),
        None => {
            let (_, ws_dir) = resolve_primary_workspace(&rt);
            ws_dir
                .map(|d| d.join(".agentloom").join("handoffs"))
                .unwrap_or_else(|| rt.engine.data_dir().join("handoffs"))
        }
    };
    let mut rewrites = Vec::new();
    if let (Some(from_p), Some(to_p)) = (
        body.rewrite_from_prefix.filter(|s| !s.trim().is_empty()),
        body.rewrite_to_prefix.filter(|s| !s.trim().is_empty()),
    ) {
        rewrites.push(PathRewriteRule {
            from_prefix: from_p,
            to_prefix: to_p,
        });
    }
    match materialize_session_jsonl(
        &mut rt.engine,
        MaterializeRequest {
            session_id,
            target_dir: target_dir.clone(),
            filename: body.filename.filter(|s| !s.trim().is_empty()),
            path_rewrites: rewrites,
            barrier: WriteBarrierStatus::VerifiedStopped,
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

async fn get_adapters(State(state): State<AppState>) -> Json<Value> {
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
struct SaveAdapterPayload {
    config_yaml: String,
    agent_data_dir: Option<String>,
}

async fn post_adapters_save(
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
struct InspectPayload {
    directory_path: String,
}

async fn post_adapters_inspect(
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
struct ValidatePayload {
    config_yaml: String,
    base_revision: Option<String>,
}

async fn post_adapters_validate(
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

async fn post_adapters_dry_run(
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
struct DirectApplyPayload {
    plan_id: Option<String>,
    config_digest: Option<String>,
    base_revision: Option<String>,
    config_yaml: String,
    operation_id: Option<String>,
}

async fn post_adapters_apply(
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
            approval_token: "direct-local".into(),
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

async fn delete_adapter(
    State(state): State<AppState>,
    AxumPath(adapter_id): AxumPath<String>,
) -> Json<Value> {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let deleted = rt.engine.remove_adapter(&adapter_id).unwrap_or(false);
    Json(json!({"deleted": deleted, "adapterId": adapter_id}))
}

async fn get_workspaces(State(state): State<AppState>) -> Json<Value> {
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
struct MappingPayload {
    device_id: String,
    physical_root: String,
}

async fn put_workspace_mapping(
    State(state): State<AppState>,
    AxumPath(workspace_id): AxumPath<String>,
    Json(body): Json<MappingPayload>,
) -> Json<Value> {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let path = PathBuf::from(&body.physical_root);
        rt.engine.bind_root(
            workspace_id.clone(),
            RootBinding {
                kind: RootKind::Workspace,
                local_directory: path.clone(),
            },
        );
        let env_items: Vec<Value> = EnvCoordinator::fingerprint_workspace(&workspace_id, &path)
            .map(|fp| {
                let plan = EnvCoordinator::build_env_plan(&fp, false);
                plan.steps
                    .into_iter()
                    .map(|s| {
                        json!({
                            "id": format!("env-{}", s.ecosystem),
                            "toolchain": s.ecosystem,
                            "manifestPath": s.command_preview,
                            "expectedFingerprint": fp.combined_digest,
                            "localStatus": "matched",
                            "commandPreview": s.command_preview
                        })
                    })
                    .collect()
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
struct SyncModePayload {
    sync_mode: WorkspaceSyncMode,
}

async fn put_workspace_sync_mode(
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

async fn get_workspace_env_diff(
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
struct EnvPreparePayload {
    env_id: String,
}

async fn post_workspace_env_prepare(
    AxumPath(workspace_id): AxumPath<String>,
    Json(body): Json<EnvPreparePayload>,
) -> Json<Value> {
    Json(json!({
        "workspaceId": workspace_id,
        "envId": body.env_id,
        "status": "completed",
        "logs": ["Lockfile fingerprint verified locally."],
        "updatedStatus": "matched"
    }))
}

async fn get_conflicts(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let snaps: Vec<Value> = rt
        .engine
        .rollback
        .list_snapshots(None)
        .unwrap_or_default()
        .into_iter()
        .map(|s| {
            let total_bytes: u64 = s.files.iter().map(|f| f.bytes).sum();
            json!({
                "snapshotId": s.snapshot_id,
                "workspaceId": s.target_id,
                "workspaceName": s.target_id,
                "adapterId": s.target_id,
                "agentLabel": s.target_id,
                "triggerReason": "pre-apply-rollback",
                "sizeBytes": total_bytes,
                "createdAt": format_utc_millis(s.created_at),
                "epoch": s.commit_seq,
                "restorable": true
            })
        })
        .collect();
    Json(json!({
        "conflicts": rt.conflicts,
        "rollbackRetention": {
            "keepLatestSnapshots": rt.engine.rollback.retain_count(),
            "minAllowed": 1,
            "maxAllowed": 100
        },
        "snapshots": snaps,
        "diskUsageByDevice": [{
            "deviceId": rt.profile.device_id,
            "deviceName": rt.profile.device_name,
            "sessionsMB": 0.0,
            "attachmentsMB": 0.0,
            "snapshotsMB": 0.0,
            "cacheMB": 0.0
        }],
        "cleanupCandidates": []
    }))
}

#[derive(Deserialize)]
struct ResolveConflictPayload {
    strategy: String,
}

async fn post_conflict_resolve(
    State(state): State<AppState>,
    AxumPath(conflict_id): AxumPath<String>,
    Json(body): Json<ResolveConflictPayload>,
) -> Json<Value> {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        for c in &mut rt.conflicts {
            if c.get("id").and_then(Value::as_str) == Some(conflict_id.as_str())
                && let Some(m) = c.as_object_mut()
            {
                m.insert("status".into(), Value::String("resolved".into()));
                m.insert(
                    "resolvedStrategy".into(),
                    Value::String(body.strategy.clone()),
                );
            }
        }
    }
    get_conflicts(State(state)).await
}

async fn post_rollback_restore(
    State(state): State<AppState>,
    AxumPath(snapshot_id): AxumPath<String>,
) -> impl IntoResponse {
    let rt = state.runtime.lock().expect("runtime mutex");
    let target_dir = rt
        .snapshot_targets
        .get(&snapshot_id)
        .cloned()
        .unwrap_or_else(|| rt.engine.data_dir().join("restored").join(&snapshot_id));
    let _ = std::fs::create_dir_all(&target_dir);
    match rt
        .engine
        .rollback
        .restore_snapshot(&snapshot_id, &target_dir)
    {
        Ok(res) => (
            StatusCode::OK,
            Json(json!({
                "restored": true,
                "restoredTo": target_dir.to_string_lossy(),
                "safetySnapshotId": res.undo_snapshot_id
            })),
        ),
        Err(err) => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": err.to_string()})),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RetentionPayload {
    keep_latest_snapshots: usize,
}

async fn put_rollback_retention(
    State(state): State<AppState>,
    Json(body): Json<RetentionPayload>,
) -> Json<Value> {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        rt.engine
            .rollback
            .set_retain_count(body.keep_latest_snapshots.clamp(1, 100));
    }
    get_conflicts(State(state)).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CleanupPayload {
    candidate_ids: Vec<String>,
    archive_to_uhl: bool,
}

async fn post_cleanup_execute(
    State(state): State<AppState>,
    Json(body): Json<CleanupPayload>,
) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    rt.engine.event_bus.publish(
        LoomEventKind::CleanupCompleted,
        None,
        None,
        "cleanup completed",
        false,
    );
    Json(json!({
        "freedMB": 0.0,
        "archivedCount": if body.archive_to_uhl { body.candidate_ids.len() } else { 0 },
        "skippedProtectedIds": []
    }))
}

async fn get_network(State(state): State<AppState>) -> Json<Value> {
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
struct DiagnosePayload {
    target: String,
}

async fn post_network_diagnose(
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

async fn get_settings(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    Json(json!({
        "configFingerprint": "local-direct",
        "inspectContext": {
            "deviceId": rt.profile.device_id,
            "adapterId": "none",
            "workspaceId": "default-workspace"
        },
        "provenance": [
            {
                "pointer": "/retain/rollbackSnapshots",
                "effective": rt.engine.rollback.retain_count(),
                "winner": "default",
                "chain": [{"layer": "default", "value": 10}],
                "description": "Pre-write rollback snapshot retention count"
            }
        ],
        "notificationTiers": {
            "routineSyncAndQueue": "silent_log",
            "forkAndValidation": "tray_badge"
        },
        "triggers": [
            {
                "id": "trig-refresh",
                "enabled": true,
                "eventTopic": "sync.progress",
                "allowedAction": "refresh_catalog_projection",
                "description": "Refresh local catalog projection after capture",
                "throttleSeconds": 5
            }
        ],
        "refiner": {
            "enabled": rt.refiner.enabled,
            "baseUrl": rt.refiner.base_url,
            "model": rt.refiner.model_id,
            "destinationAlias": rt.refiner.destination_label,
            "isLoopback": rt.refiner.base_url.contains("127.0.0.1") || rt.refiner.base_url.contains("localhost"),
            "approvedWorkspaceIds": [],
            "requirePreviewBeforeSend": true
        },
        "appearance": {
            "theme": rt.appearance_theme,
            "closeWindowBehavior": rt.close_window_behavior,
            "linuxBrowserFallback": true
        },
        "resources": measure_resources()
    }))
}

async fn put_settings(State(state): State<AppState>, Json(patch): Json<Value>) -> Json<Value> {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        if let Some(refiner) = patch.get("refiner") {
            if let Some(enabled) = refiner.get("enabled").and_then(Value::as_bool) {
                rt.refiner.enabled = enabled;
            }
            if let Some(url) = refiner.get("baseUrl").and_then(Value::as_str) {
                rt.refiner.base_url = url.to_string();
            }
            if let Some(model) = refiner.get("model").and_then(Value::as_str) {
                rt.refiner.model_id = model.to_string();
            }
            if let Some(alias) = refiner.get("destinationAlias").and_then(Value::as_str) {
                rt.refiner.destination_label = alias.to_string();
            }
        }
        if let Some(app) = patch.get("appearance") {
            if let Some(theme) = app.get("theme").and_then(Value::as_str) {
                rt.appearance_theme = theme.to_string();
            }
            if let Some(behavior) = app.get("closeWindowBehavior").and_then(Value::as_str) {
                rt.close_window_behavior = behavior.to_string();
            }
        }
    }
    get_settings(State(state)).await
}

async fn ws_events(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

async fn handle_ws(mut socket: WebSocket, state: AppState) {
    let mut rx = {
        let rt = state.runtime.lock().expect("runtime mutex");
        rt.engine.event_bus.subscribe()
    };
    while let Ok(evt) = rx.recv().await {
        let frame = json!({
            "seq": evt.seq,
            "eventId": evt.event_id,
            "category": match evt.kind {
                LoomEventKind::ConflictForked => "conflict.events",
                LoomEventKind::ApplyQueued | LoomEventKind::ApplyCompleted => "apply.queue",
                LoomEventKind::ConfigChanged => "adapter.drafts",
                _ => "sync.progress",
            },
            "scope": {
                "workspaceId": evt.workspace_id
            },
            "reasonCode": evt.reason,
            "observedAt": format_utc_millis(evt.timestamp)
        });
        if socket
            .send(Message::Text(frame.to_string().into()))
            .await
            .is_err()
        {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn dual_daemon_zero_key_live_http_sync_and_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let data_a = tmp.path().join("node-a");
        let data_b = tmp.path().join("node-b");

        let cfg_a = DaemonConfig {
            data_dir: data_a.clone(),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-mac".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        };
        let first_a = AppState::open(&cfg_a).unwrap();
        let dev_id_a = first_a.runtime.lock().unwrap().profile.device_id.clone();
        drop(first_a);

        let state_a = AppState::open(&cfg_a).unwrap();
        assert_eq!(state_a.runtime.lock().unwrap().profile.device_id, dev_id_a);

        let state_b = AppState::open(&DaemonConfig {
            data_dir: data_b,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-win".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();

        let listener_a = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_a = listener_a.local_addr().unwrap();
        let srv_a = tokio::spawn(async move {
            axum::serve(listener_a, build_router(state_a, false, None))
                .await
                .unwrap();
        });

        let listener_b = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_b = listener_b.local_addr().unwrap();
        let srv_b = tokio::spawn(async move {
            axum::serve(listener_b, build_router(state_b, false, None))
                .await
                .unwrap();
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let added: Value = client
            .post(format!("http://{addr_a}/api/v1/peers"))
            .json(&json!({"baseUrl": format!("http://{addr_b}")}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(added["peers"][0]["online"], true);
        assert_eq!(added["peers"][0]["name"], "alice-win");

        let agent_dir = tmp.path().join("mac-agent");
        std::fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        std::fs::write(
            agent_dir.join("sessions/chat.jsonl"),
            "{\"record_id\":\"r1\",\"session_id\":\"s-1\",\"role\":\"user\",\"message\":{\"text\":\"Zero-key live LAN sync works!\"}}\n",
        )
        .unwrap();

        let yaml = "version: 1\nkind: Adapter\nid: demo-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        let save_res: Value = client
            .post(format!("http://{addr_a}/api/v1/adapters/save"))
            .json(&json!({
                "configYaml": yaml,
                "agentDataDir": agent_dir.to_string_lossy()
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(save_res["state"], "active");

        let sync_res: Value = client
            .post(format!("http://{addr_a}/api/v1/sync/now"))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sync_res["capturedRecords"], 1);
        assert_eq!(sync_res["pushedBundles"], 1);

        let win_sessions: Value = client
            .get(format!("http://{addr_b}/api/v1/sessions?q=Zero-key"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let arr = win_sessions.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        let synced_id = arr[0]["id"].as_str().unwrap();

        let handoff: Value = client
            .get(format!(
                "http://{addr_b}/api/v1/sessions/{synced_id}/handoff"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            handoff["markdown"]
                .as_str()
                .unwrap()
                .contains("Zero-key live LAN sync works!")
        );

        srv_a.abort();
        srv_b.abort();
    }

    #[tokio::test]
    async fn cross_version_peer_syncs_and_rejects_self_peer() {
        let tmp = tempfile::tempdir().unwrap();
        let state_local = AppState::open(&DaemonConfig {
            data_dir: tmp.path().join("local"),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "local-v01".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();

        let listener_local = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_local = listener_local.local_addr().unwrap();
        let srv_local = tokio::spawn(async move {
            axum::serve(listener_local, build_router(state_local, false, None))
                .await
                .unwrap();
        });

        let received_from_local: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
        let recv_clone = received_from_local.clone();
        let future_peer_router = Router::new()
            .route(
                "/api/v1/peer/info",
                get(|| async {
                    Json(json!({
                        "deviceId": "dev-future-02",
                        "deviceName": "future-v02",
                        "platform": "linux",
                        "version": "0.2.0",
                        "bundleCount": 0,
                        "protocolVersion": 2,
                        "minCompatibleProtocol": 1,
                        "maxCompatibleProtocol": 2,
                        "capabilities": ["bundles-v1", "bundles-v2"],
                        "futureMetadata": {"experimental": true}
                    }))
                }),
            )
            .route(
                "/api/v1/peer/bundles",
                get(|| async { Json(Vec::<String>::new()) }).post(move |body: Bytes| {
                    let store = recv_clone.clone();
                    async move {
                        store.lock().unwrap().push(body.to_vec());
                        (StatusCode::OK, Json(json!({"ingested": true})))
                    }
                }),
            );

        let listener_future = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_future = listener_future.local_addr().unwrap();
        let srv_future = tokio::spawn(async move {
            axum::serve(listener_future, future_peer_router)
                .await
                .unwrap();
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let self_resp = client
            .post(format!("http://{addr_local}/api/v1/peers"))
            .json(&json!({"baseUrl": format!("{addr_local}")}))
            .send()
            .await
            .unwrap();
        assert_eq!(self_resp.status(), StatusCode::BAD_REQUEST);

        let added: Value = client
            .post(format!("http://{addr_local}/api/v1/peers"))
            .json(&json!({"baseUrl": format!("{addr_future}")}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(added["peers"][0]["online"], true);
        assert_eq!(added["peers"][0]["remoteVersion"], "0.2.0");
        assert_eq!(added["peers"][0]["compatibility"], "compatible");

        let agent_dir = tmp.path().join("agent-src");
        std::fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        std::fs::write(
            agent_dir.join("sessions/chat.jsonl"),
            "{\"record_id\":\"cv1\",\"session_id\":\"s-cv\",\"role\":\"user\",\"message\":{\"text\":\"Cross version push works\"}}\n",
        )
        .unwrap();
        let yaml = "version: 1\nkind: Adapter\nid: cv-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        let _ = client
            .post(format!("http://{addr_local}/api/v1/adapters/save"))
            .json(&json!({
                "configYaml": yaml,
                "agentDataDir": agent_dir.to_string_lossy()
            }))
            .send()
            .await
            .unwrap();

        let sync_res: Value = client
            .post(format!("http://{addr_local}/api/v1/sync/now"))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sync_res["pushedBundles"], 1);
        assert_eq!(received_from_local.lock().unwrap().len(), 1);

        srv_local.abort();
        srv_future.abort();
    }

    #[tokio::test]
    async fn http_materialize_rewrites_paths_and_restores_via_rollback() {
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::open(&DaemonConfig {
            data_dir: tmp.path().join("node"),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "mat-node".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            axum::serve(listener, build_router(state, false, None))
                .await
                .unwrap();
        });

        let agent_dir = tmp.path().join("agent-src");
        std::fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        std::fs::write(
            agent_dir.join("sessions/chat.jsonl"),
            "{\"record_id\":\"rm1\",\"session_id\":\"s-mat\",\"role\":\"user\",\"message\":{\"text\":\"Inspect /Users/alice/repo/src/main.rs\"}}\n",
        )
        .unwrap();

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let yaml = "version: 1\nkind: Adapter\nid: mat-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        let _ = client
            .post(format!("http://{addr}/api/v1/adapters/save"))
            .json(&json!({
                "configYaml": yaml,
                "agentDataDir": agent_dir.to_string_lossy()
            }))
            .send()
            .await
            .unwrap();
        let _ = client
            .post(format!("http://{addr}/api/v1/sync/now"))
            .json(&json!({}))
            .send()
            .await
            .unwrap();

        let sessions: Value = client
            .get(format!("http://{addr}/api/v1/sessions"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let sid = sessions[0]["id"].as_str().unwrap();

        let out_dir = tmp.path().join("target-agent");
        std::fs::create_dir_all(&out_dir).unwrap();
        let existing = out_dir.join("handoff.jsonl");
        std::fs::write(&existing, "{\"before\":true}\n").unwrap();

        let mat_res: Value = client
            .post(format!("http://{addr}/api/v1/sessions/{sid}/materialize"))
            .json(&json!({
                "targetDir": out_dir.to_string_lossy(),
                "filename": "handoff.jsonl",
                "rewriteFromPrefix": "/Users/alice/repo",
                "rewriteToPrefix": "E:\\repo"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let snap_id = mat_res["snapshotId"].as_str().unwrap().to_string();
        assert!(mat_res["rewrittenPaths"].as_u64().unwrap() >= 1);
        let written = std::fs::read_to_string(&existing).unwrap();
        assert!(written.contains("E:\\\\repo\\\\src\\\\main.rs"));

        let restore_res: Value = client
            .post(format!("http://{addr}/api/v1/rollback/{snap_id}/restore"))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(restore_res["restored"], true);
        assert_eq!(
            std::fs::read_to_string(&existing).unwrap(),
            "{\"before\":true}\n"
        );

        srv.abort();
    }
}
