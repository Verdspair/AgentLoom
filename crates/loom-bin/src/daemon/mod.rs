mod adapters;
mod consolidate;
mod delivery;
mod peers;
mod policies;
mod routes;
mod sessions;
mod settings;
mod workspaces;

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, post, put};
use chrono::DateTime;
use chrono::Utc;
use loom_core::engine::LoomEngine;
use loom_core::env_coord::WorkspaceSyncMode;
use loom_core::pipeline::{SyncBundle, SyncPipeline};
use loom_core::policy::{CatalogSummaryResponse, MeshPolicyStore};
use loom_core::rollback::DEFAULT_RETAIN_SNAPSHOTS;
use loom_core::uhl::{RefinementConfig, format_utc_millis};
use loom_net::discovery::{LanAdvertiser, UdpBeaconResponder, discover_lan_peers_comprehensive};
use loom_net::lan_ip::resolve_advertised_urls;
use loom_net::peer::{
    CompatibilityLevel, LocalPeerIdentity, PeerClient, PeerConfig, PeerSyncStats,
    evaluate_compatibility,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sysinfo::{Pid, ProcessesToUpdate, System};
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};

use crate::embedded_webui;
use crate::state_io::{DeviceProfile, load_or_create_device_profile, write_json_atomic};

pub const DEFAULT_SYNC_INTERVAL_SECS: u64 = 30;
pub const MAX_SYNC_INTERVAL_SECS: u64 = 3600;

pub struct DaemonConfig {
    pub data_dir: PathBuf,
    pub bind_addr: SocketAddr,
    pub enable_webui: bool,
    pub webui_dist: Option<PathBuf>,
    pub device_name: String,
    pub sync_interval_secs: u64,
    pub enable_mdns: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PersistedSettings {
    #[serde(default)]
    pub refiner: RefinementConfig,
    #[serde(default = "default_theme")]
    pub appearance_theme: String,
    #[serde(default = "default_close_behavior")]
    pub close_window_behavior: String,
    #[serde(default = "default_retain_snapshots")]
    pub rollback_retain_snapshots: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_interval_secs: Option<u64>,
}

fn default_theme() -> String {
    "system".into()
}

fn default_close_behavior() -> String {
    "destroy_webview_keep_tray".into()
}

fn default_retain_snapshots() -> usize {
    DEFAULT_RETAIN_SNAPSHOTS
}

impl Default for PersistedSettings {
    fn default() -> Self {
        Self {
            refiner: RefinementConfig::default(),
            appearance_theme: default_theme(),
            close_window_behavior: default_close_behavior(),
            rollback_retain_snapshots: default_retain_snapshots(),
            sync_interval_secs: None,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct InboundPeerSeen {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub version: Option<String>,
    pub protocol_version: Option<u16>,
    pub listen_url: String,
    pub first_seen_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub received_bundles: usize,
    pub served_bundles: usize,
}

pub(super) struct DaemonRuntime {
    pub engine: LoomEngine,
    pub profile: DeviceProfile,
    pub bind_addr: SocketAddr,
    pub peers: Vec<PeerConfig>,
    pub peer_stats: BTreeMap<String, PeerSyncStats>,
    pub inbound_peers: BTreeMap<String, InboundPeerSeen>,
    pub workspace_modes: BTreeMap<String, WorkspaceSyncMode>,
    pub workspaces: Vec<Value>,
    pub snapshot_targets: BTreeMap<String, PathBuf>,
    pub conflicts: Vec<Value>,
    pub refiner: RefinementConfig,
    pub appearance_theme: String,
    pub close_window_behavior: String,
    pub sync_interval_secs: u64,
    pub persisted_sync_interval_secs: Option<u64>,
    pub last_diagnostic_target: String,
    pub last_diagnostic_steps: Vec<Value>,
    pub last_roam_scan_at: Option<DateTime<Utc>>,
    pub remote_catalog_cache: BTreeMap<String, (DateTime<Utc>, CatalogSummaryResponse)>,
    pub pushed_catalog_digest: BTreeMap<String, (String, DateTime<Utc>)>,
    pub(self) bundle_index_cache: Option<(Vec<String>, delivery::BundleMetadataIndex)>,
}

impl DaemonRuntime {
    pub(super) fn persist_settings(&self) {
        let settings = PersistedSettings {
            refiner: self.refiner.clone(),
            appearance_theme: self.appearance_theme.clone(),
            close_window_behavior: self.close_window_behavior.clone(),
            rollback_retain_snapshots: self.engine.rollback.retain_count(),
            sync_interval_secs: self.persisted_sync_interval_secs,
        };
        let _ = write_json_atomic(&self.engine.data_dir().join("settings.json"), &settings);
    }
}

#[derive(Clone)]
pub struct AppState {
    pub(super) runtime: Arc<Mutex<DaemonRuntime>>,
    pub(super) peer_client: Arc<PeerClient>,
    pub sync_cadence_notify: Arc<tokio::sync::Notify>,
}

impl AppState {
    pub fn open(config: &DaemonConfig) -> anyhow::Result<Self> {
        let mut engine = LoomEngine::open(&config.data_dir)?;
        let profile = load_or_create_device_profile(&config.data_dir, &config.device_name)?;
        let peers: Vec<PeerConfig> = load_json_or_default(&config.data_dir.join("peers.json"));
        let workspaces: Vec<Value> = load_json_or_default(&config.data_dir.join("workspaces.json"));
        let workspace_modes: BTreeMap<String, WorkspaceSyncMode> =
            load_json_or_default(&config.data_dir.join("workspace-modes.json"));
        let snapshot_targets: BTreeMap<String, PathBuf> =
            load_json_or_default(&config.data_dir.join("snapshot-targets.json"));
        let persisted_settings: PersistedSettings =
            load_json_or_default(&config.data_dir.join("settings.json"));
        engine
            .rollback
            .set_retain_count(persisted_settings.rollback_retain_snapshots.clamp(1, 100));
        let persisted_sync_interval_secs = persisted_settings
            .sync_interval_secs
            .map(|secs| secs.min(MAX_SYNC_INTERVAL_SECS));
        let sync_interval_secs = persisted_sync_interval_secs
            .unwrap_or_else(|| config.sync_interval_secs.min(MAX_SYNC_INTERVAL_SECS));

        let last_diagnostic_target = peers
            .first()
            .map(|p| p.base_url.clone())
            .unwrap_or_else(|| format!("http://127.0.0.1:{}", config.bind_addr.port()));

        let (primary_url, _) = resolve_advertised_urls(config.bind_addr);
        let local_identity = LocalPeerIdentity {
            device_id: profile.device_id.clone(),
            device_name: profile.device_name.clone(),
            platform: profile.platform.clone(),
            listen_url: primary_url,
        };
        let runtime = DaemonRuntime {
            engine,
            profile,
            bind_addr: config.bind_addr,
            peers,
            peer_stats: BTreeMap::new(),
            inbound_peers: BTreeMap::new(),
            workspace_modes,
            workspaces,
            snapshot_targets,
            conflicts: Vec::new(),
            refiner: persisted_settings.refiner,
            appearance_theme: persisted_settings.appearance_theme,
            close_window_behavior: persisted_settings.close_window_behavior,
            sync_interval_secs,
            persisted_sync_interval_secs,
            last_diagnostic_target,
            last_diagnostic_steps: Vec::new(),
            last_roam_scan_at: None,
            remote_catalog_cache: BTreeMap::new(),
            pushed_catalog_digest: BTreeMap::new(),
            bundle_index_cache: None,
        };
        Ok(Self {
            runtime: Arc::new(Mutex::new(runtime)),
            peer_client: Arc::new(PeerClient::with_identity(
                Duration::from_secs(5),
                Some(local_identity),
            )),
            sync_cadence_notify: Arc::new(tokio::sync::Notify::new()),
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
            delivery::retry_queued_deliveries(&mut rt);
            delivery::apply_local_same_device_routes(&mut rt);
            let known_bundle_ids = rt.engine.store.list_all_bundle_ids().unwrap_or_default();
            let peers = rt.peers.clone();
            (captured, known_bundle_ids, peers)
        };

        let mut total_pushed = 0usize;
        let mut total_pulled = 0usize;
        let mut offline_peer_ids = Vec::new();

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

            let remote_policy_digest: Option<String>;
            match self.peer_client.fetch_info(&peer.base_url).await {
                Ok((info, rtt_ms)) => {
                    let compat = evaluate_compatibility(env!("CARGO_PKG_VERSION"), &info);
                    stats.online = true;
                    stats.latency_ms = Some(rtt_ms);
                    stats.remote_version = Some(info.version.clone());
                    stats.protocol_version = Some(info.protocol_version);
                    stats.compatibility = Some(compat.level);
                    stats.compatibility_detail = Some(compat.detail.clone());
                    remote_policy_digest = info.policy_digest.clone();
                    if compat.level == CompatibilityLevel::Incompatible {
                        stats.last_error = Some(compat.detail);
                        let mut rt = self.runtime.lock().expect("runtime mutex");
                        rt.peer_stats.insert(peer.id.clone(), stats);
                        continue;
                    }
                }
                Err(err) => {
                    stats.last_error = Some(err.to_string());
                    offline_peer_ids.push(peer.id.clone());
                    let mut rt = self.runtime.lock().expect("runtime mutex");
                    rt.peer_stats.insert(peer.id.clone(), stats);
                    continue;
                }
            }

            let (local_device_id, local_policy_digest, local_policy_val) = {
                let rt = self.runtime.lock().expect("runtime mutex");
                let store = rt.engine.mesh_policies();
                (
                    rt.profile.device_id.clone(),
                    store.policy_digest(),
                    serde_json::to_value(store).unwrap_or(Value::Null),
                )
            };

            if remote_policy_digest.as_deref() != Some(local_policy_digest.as_str()) {
                if let Ok(Some(remote_val)) =
                    self.peer_client.fetch_policies_json(&peer.base_url).await
                    && let Ok(remote_store) = serde_json::from_value::<MeshPolicyStore>(remote_val)
                {
                    let mut rt = self.runtime.lock().expect("runtime mutex");
                    let before_pairs = rt.engine.mesh_policies().pair_policies.clone();
                    let before_routes = rt.engine.mesh_policies().sync_routes.clone();
                    if rt
                        .engine
                        .merge_remote_policies(&local_device_id, &remote_store)
                        .unwrap_or(false)
                    {
                        let _ = SyncPipeline::reconcile_catalog_with_policies(
                            &mut rt.engine,
                            &local_device_id,
                        );
                        let after_pairs = rt.engine.mesh_policies().pair_policies.clone();
                        let after_routes = rt.engine.mesh_policies().sync_routes.clone();
                        let changed_peers = delivery::changed_peer_ids_for_local(
                            &local_device_id,
                            &before_pairs,
                            &after_pairs,
                        );
                        for changed_peer_id in changed_peers {
                            delivery::replay_auto_delivery_for_peer(&mut rt, &changed_peer_id);
                        }
                        let changed_routes = delivery::changed_routes_for_local(
                            &local_device_id,
                            &before_routes,
                            &after_routes,
                        );
                        for route in changed_routes {
                            delivery::replay_auto_delivery_for_route(&mut rt, &route);
                        }
                    }
                }
                let updated_local_val = {
                    let rt = self.runtime.lock().expect("runtime mutex");
                    serde_json::to_value(rt.engine.mesh_policies()).unwrap_or(local_policy_val)
                };
                let _ = self
                    .peer_client
                    .push_policies_json(&peer.base_url, &updated_local_val)
                    .await;
            }

            let catalog_push_payload = {
                let mut rt = self.runtime.lock().expect("runtime mutex");
                let local_device_name = rt.profile.device_name.clone();
                let summary = policies::build_catalog_summary_for_device(
                    &mut rt,
                    &local_device_id,
                    &local_device_name,
                    Some(&local_device_id),
                );
                let val = serde_json::to_value(&summary).unwrap_or(Value::Null);
                let digest = loom_core::store::sha256_prefixed(val.to_string().as_bytes());
                let now = Utc::now();
                let needs_push = match rt.pushed_catalog_digest.get(&peer.id) {
                    Some((prev_digest, last_pushed_at)) => {
                        prev_digest.as_str() != digest.as_str()
                            || (now - *last_pushed_at).num_seconds() >= 90
                    }
                    None => true,
                };
                if needs_push {
                    Some((digest, val))
                } else {
                    None
                }
            };
            if let Some((cat_digest, cat_val)) = catalog_push_payload
                && self
                    .peer_client
                    .push_catalog_summary_json(&peer.base_url, &cat_val)
                    .await
                    .unwrap_or(false)
            {
                let mut rt = self.runtime.lock().expect("runtime mutex");
                rt.pushed_catalog_digest
                    .insert(peer.id.clone(), (cat_digest, Utc::now()));
            }

            let mut remote_catalog_summary: Option<CatalogSummaryResponse> = None;
            if let Ok(Some(remote_cat_val)) = self
                .peer_client
                .fetch_catalog_summary_json(&peer.base_url)
                .await
                && let Ok(mut parsed_cat) =
                    serde_json::from_value::<CatalogSummaryResponse>(remote_cat_val)
            {
                parsed_cat.cached_offline = false;
                remote_catalog_summary = Some(parsed_cat.clone());
                let mut rt = self.runtime.lock().expect("runtime mutex");
                rt.remote_catalog_cache
                    .insert(peer.id.clone(), (Utc::now(), parsed_cat));
            }

            let pair_policy = {
                let rt = self.runtime.lock().expect("runtime mutex");
                rt.engine
                    .mesh_policies()
                    .effective_pair(&local_device_id, &peer.id)
            };
            let outbound_enabled = pair_policy.outbound_for(&local_device_id).enabled;
            let inbound_rule = pair_policy.inbound_for(&local_device_id).clone();
            let inbound_enabled = inbound_rule.enabled;

            if !outbound_enabled && !inbound_enabled {
                let mut rt = self.runtime.lock().expect("runtime mutex");
                rt.peer_stats.insert(peer.id.clone(), stats);
                continue;
            }

            let remote_ids = self
                .peer_client
                .list_bundle_ids(&peer.base_url)
                .await
                .unwrap_or_default();

            if outbound_enabled {
                for local_id in &local_outbox_ids {
                    if !remote_ids.contains(local_id) {
                        let bytes_opt = {
                            let rt = self.runtime.lock().expect("runtime mutex");
                            let Ok(bytes) = rt.engine.store.read_bundle(local_id) else {
                                continue;
                            };
                            let allowed = serde_json::from_slice::<SyncBundle>(&bytes)
                                .map(|b| {
                                    SyncPipeline::bundle_allowed_outbound(
                                        rt.engine.mesh_policies(),
                                        &local_device_id,
                                        &peer.id,
                                        &b,
                                    )
                                })
                                .unwrap_or(false);
                            if allowed { Some(bytes) } else { None }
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
            }

            if inbound_enabled {
                let prefiltered_allowed_bundles: Option<std::collections::BTreeSet<String>> =
                    if inbound_rule.mode == "selected" && !pair_policy.relay_enabled {
                        remote_catalog_summary.as_ref().map(|summary| {
                            let rt = self.runtime.lock().expect("runtime mutex");
                            let policies = rt.engine.mesh_policies();
                            let summary_origin = if summary.device_id.is_empty() {
                                peer.id.as_str()
                            } else {
                                summary.device_id.as_str()
                            };
                            let mut allowed = std::collections::BTreeSet::new();
                            for app in &summary.apps {
                                for ws in &app.workspaces {
                                    for sess in &ws.sessions {
                                        if policies.allows_record_inbound_for_catalog(
                                            &local_device_id,
                                            &peer.id,
                                            summary_origin,
                                            &app.adapter_id,
                                            &ws.workspace_id,
                                            Some(&sess.session_ref),
                                        ) && let Some(ref bid) = sess.bundle_id
                                        {
                                            allowed.insert(bid.clone());
                                        }
                                    }
                                }
                                for sess in &app.standalone_sessions {
                                    if policies.allows_record_inbound_for_catalog(
                                        &local_device_id,
                                        &peer.id,
                                        summary_origin,
                                        &app.adapter_id,
                                        &sess.workspace_id,
                                        Some(&sess.session_ref),
                                    ) && let Some(ref bid) = sess.bundle_id
                                    {
                                        allowed.insert(bid.clone());
                                    }
                                }
                            }
                            allowed
                        })
                    } else {
                        None
                    };

                for remote_id in &remote_ids {
                    if let Some(ref allowed_set) = prefiltered_allowed_bundles
                        && !allowed_set.contains(remote_id)
                    {
                        continue;
                    }
                    if !local_outbox_ids.contains(remote_id)
                        && let Ok(bytes) = self
                            .peer_client
                            .download_bundle(&peer.base_url, remote_id)
                            .await
                    {
                        let mut rt = self.runtime.lock().expect("runtime mutex");
                        if let Ok((Some(bundle), _)) = SyncPipeline::ingest_bundle_bytes_with_policy(
                            &mut rt.engine,
                            &local_device_id,
                            &peer.id,
                            &bytes,
                        ) {
                            delivery::apply_auto_delivery_for_bundle(&mut rt, &peer.id, &bundle);
                            stats.pulled_bundles += 1;
                            total_pulled += 1;
                        }
                    }
                }
            }

            let mut rt = self.runtime.lock().expect("runtime mutex");
            rt.peer_stats.insert(peer.id.clone(), stats);
        }

        if !offline_peer_ids.is_empty() {
            let roam_ctx = {
                let mut rt = self.runtime.lock().expect("runtime mutex");
                let now = Utc::now();
                let due = rt
                    .last_roam_scan_at
                    .is_none_or(|t| (now - t).num_seconds() >= 60);
                if due && rt.bind_addr.port() != 0 {
                    rt.last_roam_scan_at = Some(now);
                    let (_, local_urls) = resolve_advertised_urls(rt.bind_addr);
                    Some((
                        rt.profile.device_id.clone(),
                        rt.bind_addr.port(),
                        local_urls,
                    ))
                } else {
                    None
                }
            };
            if let Some((local_id, port, local_urls)) = roam_ctx {
                let discovered = discover_lan_peers_comprehensive(
                    port,
                    &local_id,
                    &local_urls,
                    Duration::from_millis(900),
                )
                .await;
                if !discovered.is_empty() {
                    let mut rt = self.runtime.lock().expect("runtime mutex");
                    let mut updated = false;
                    for peer in &mut rt.peers {
                        if !offline_peer_ids.contains(&peer.id) {
                            continue;
                        }
                        if let Some(found) = discovered
                            .iter()
                            .find(|d| d.device_id.as_deref() == Some(peer.id.as_str()))
                            && found.base_url != peer.base_url
                        {
                            peer.base_url = found.base_url.clone();
                            updated = true;
                        }
                    }
                    if updated {
                        let _ =
                            write_json_atomic(&rt.engine.data_dir().join("peers.json"), &rt.peers);
                    }
                }
            }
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
        .route("/api/v1/health", get(peers::get_health))
        .route("/api/v1/overview", get(sessions::get_overview))
        .route("/api/v1/sessions", get(sessions::get_sessions))
        .route(
            "/api/v1/sessions/{id}/handoff",
            get(sessions::get_session_handoff),
        )
        .route(
            "/api/v1/sessions/{id}/refine",
            post(sessions::post_session_refine),
        )
        .route(
            "/api/v1/sessions/{id}/materialize",
            post(sessions::post_session_materialize),
        )
        .route("/api/v1/sync/now", post(peers::post_sync_now))
        .route("/api/v1/peer/info", get(peers::get_peer_info))
        .route(
            "/api/v1/peer/policies",
            get(policies::get_peer_policies).post(policies::post_peer_policies),
        )
        .route(
            "/api/v1/peer/catalog-summary",
            get(policies::get_peer_catalog_summary).post(policies::post_peer_catalog_summary),
        )
        .route(
            "/api/v1/peer/adapter-templates",
            get(peers::get_peer_adapter_templates),
        )
        .route(
            "/api/v1/peer/bundles",
            get(peers::get_peer_bundles).post(peers::post_peer_bundle),
        )
        .route(
            "/api/v1/peer/bundles/{bundle_id}",
            get(peers::get_peer_bundle_by_id),
        )
        .route("/api/v1/policies", get(policies::get_policies))
        .route(
            "/api/v1/routes",
            get(routes::get_routes).post(routes::post_route),
        )
        .route(
            "/api/v1/routes/{id}",
            put(routes::put_route).delete(routes::delete_route),
        )
        .route(
            "/api/v1/catalog/summary",
            get(policies::get_local_catalog_summary),
        )
        .route(
            "/api/v1/peers",
            get(peers::get_peers).post(peers::post_add_peer),
        )
        .route("/api/v1/peers/{id}", delete(peers::delete_peer))
        .route(
            "/api/v1/peers/{id}/policy",
            get(policies::get_peer_policy).put(policies::put_peer_policy),
        )
        .route(
            "/api/v1/peers/{id}/catalog-summary",
            get(policies::get_peer_catalog_summary_proxy),
        )
        .route("/api/v1/peers/discover", post(peers::post_discover_peers))
        .route(
            "/api/v1/peers/adapter-templates",
            get(peers::get_peers_adapter_templates),
        )
        .route("/api/v1/adapters", get(adapters::get_adapters))
        .route(
            "/api/v1/adapters/schema",
            get(adapters::get_adapters_schema),
        )
        .route(
            "/api/v1/adapters/discover-apps",
            post(adapters::post_adapters_discover_apps),
        )
        .route(
            "/api/v1/adapters/preview-scope",
            post(adapters::post_adapters_preview_scope),
        )
        .route("/api/v1/adapters/save", post(adapters::post_adapters_save))
        .route(
            "/api/v1/adapters/{id}/scope",
            put(adapters::put_adapter_scope),
        )
        .route(
            "/api/v1/adapters/inspect",
            post(adapters::post_adapters_inspect),
        )
        .route(
            "/api/v1/adapters/validate",
            post(adapters::post_adapters_validate),
        )
        .route(
            "/api/v1/adapters/dry-run",
            post(adapters::post_adapters_dry_run),
        )
        .route(
            "/api/v1/adapters/apply",
            post(adapters::post_adapters_apply),
        )
        .route("/api/v1/adapters/{id}", delete(adapters::delete_adapter))
        .route("/api/v1/workspaces", get(workspaces::get_workspaces))
        .route(
            "/api/v1/workspaces/{id}/mapping",
            put(workspaces::put_workspace_mapping),
        )
        .route(
            "/api/v1/workspaces/{id}/sync-mode",
            put(workspaces::put_workspace_sync_mode),
        )
        .route(
            "/api/v1/workspaces/{id}/env-diff",
            get(workspaces::get_workspace_env_diff),
        )
        .route(
            "/api/v1/workspaces/{id}/env-prepare",
            post(workspaces::post_workspace_env_prepare),
        )
        .route(
            "/api/v1/workspaces/{id}/multi-device-context",
            get(workspaces::get_workspace_multi_device_context),
        )
        .route(
            "/api/v1/workspaces/{id}/consolidate",
            post(workspaces::post_workspace_consolidate),
        )
        .route("/api/v1/conflicts", get(settings::get_conflicts))
        .route(
            "/api/v1/conflicts/{id}/resolve",
            post(settings::post_conflict_resolve),
        )
        .route(
            "/api/v1/rollback/{snapshot_id}/restore",
            post(settings::post_rollback_restore),
        )
        .route(
            "/api/v1/rollback/retention",
            put(settings::put_rollback_retention),
        )
        .route(
            "/api/v1/cleanup/execute",
            post(settings::post_cleanup_execute),
        )
        .route("/api/v1/network", get(peers::get_network))
        .route(
            "/api/v1/network/diagnose",
            post(peers::post_network_diagnose),
        )
        .route(
            "/api/v1/settings",
            get(settings::get_settings).put(settings::put_settings),
        )
        .route("/api/v1/events/ws", get(settings::ws_events))
        .layer(DefaultBodyLimit::max(32 * 1024 * 1024))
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
    let (device_id, device_name, platform) = {
        let rt = state.runtime.lock().expect("runtime mutex");
        (
            rt.profile.device_id.clone(),
            rt.profile.device_name.clone(),
            rt.profile.platform.clone(),
        )
    };
    let _advertiser = if config.enable_mdns {
        LanAdvertiser::start(&device_name, &device_id, config.bind_addr.port()).ok()
    } else {
        None
    };
    let _udp_beacon =
        UdpBeaconResponder::start(device_id, device_name, platform, config.bind_addr.port())
            .await
            .ok();
    let router = build_router(
        state.clone(),
        config.enable_webui,
        config.webui_dist.as_deref(),
    );
    let listener = tokio::net::TcpListener::bind(config.bind_addr).await?;
    let bound = listener.local_addr()?;
    let sync_task = spawn_sync_loop(state);
    tracing::info!("loom daemon listening on http://{}", bound);
    let serve_result = axum::serve(listener, router).await;
    sync_task.abort();
    serve_result?;
    Ok(())
}

pub(super) fn spawn_sync_loop(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let notified = state.sync_cadence_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let interval_secs = {
                let rt = state.runtime.lock().expect("runtime mutex");
                rt.sync_interval_secs
            };
            if interval_secs == 0 {
                notified.await;
                continue;
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(interval_secs)) => {
                    let still_enabled = {
                        let rt = state.runtime.lock().expect("runtime mutex");
                        rt.sync_interval_secs > 0
                    };
                    if still_enabled {
                        let _ = state.run_sync_cycle().await;
                    }
                }
                _ = &mut notified => {}
            }
        }
    })
}

pub(super) fn resolve_primary_workspace(rt: &DaemonRuntime) -> (String, Option<PathBuf>) {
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

pub(super) fn load_json_or_default<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    if !path.exists() {
        return T::default();
    }
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub(super) fn measure_resources() -> Value {
    let mut sys = System::new();
    let pid = Pid::from_u32(std::process::id());
    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    let (mem_mib, cpu_pct) = sys
        .process(pid)
        .map(|p| {
            (
                (p.memory() as f64 / (1024.0 * 1024.0) * 10.0).round() / 10.0,
                (p.cpu_usage() as f64 * 10.0).round() / 10.0,
            )
        })
        .unwrap_or((12.0, 0.2));
    json!({
        "coreDaemonMiB": mem_mib,
        "coreDaemonCpuPct": cpu_pct,
        "sidecarMiB": 0.0,
        "sidecarCpuPct": 0.0,
        "sidecarRunning": false,
        "webviewTransientMiB": 0.0,
        "catalogState": "ready",
        "observedAt": format_utc_millis(Utc::now())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Json;
    use axum::body::Bytes;
    use axum::http::StatusCode;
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

        let b_peers: Value = client
            .get(format!("http://{addr_b}/api/v1/peers"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(b_peers["peers"][0]["online"], true);
        assert_eq!(b_peers["peers"][0]["name"], "alice-mac");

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

    #[tokio::test]
    async fn settings_and_rollback_retention_persist_across_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("persist-node");
        let cfg = DaemonConfig {
            data_dir: data_dir.clone(),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "persist-mac".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        };
        let state = AppState::open(&cfg).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            axum::serve(listener, build_router(state, false, None))
                .await
                .unwrap();
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let updated: Value = client
            .put(format!("http://{addr}/api/v1/settings"))
            .json(&json!({
                "appearance": {
                    "theme": "dark",
                    "closeWindowBehavior": "minimize_to_tray"
                },
                "refiner": {
                    "enabled": true,
                    "baseUrl": "http://127.0.0.1:11434",
                    "model": "qwen2.5",
                    "destinationAlias": "local-ollama"
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(updated["appearance"]["theme"], "dark");

        let ret: Value = client
            .put(format!("http://{addr}/api/v1/rollback/retention"))
            .json(&json!({"keepLatestSnapshots": 25}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ret["rollbackRetention"]["keepLatestSnapshots"], 25);

        srv.abort();

        let reloaded = AppState::open(&cfg).unwrap();
        let rt = reloaded.runtime.lock().unwrap();
        assert_eq!(rt.appearance_theme, "dark");
        assert_eq!(rt.close_window_behavior, "minimize_to_tray");
        assert!(rt.refiner.enabled);
        assert_eq!(rt.refiner.model_id, "qwen2.5");
        assert_eq!(rt.engine.rollback.retain_count(), 25);
    }

    #[tokio::test]
    async fn three_node_decentralized_multihop_gossip_converges_without_loops() {
        let tmp = tempfile::tempdir().unwrap();
        let make_node = |dir_name: &str, name: &str| {
            AppState::open(&DaemonConfig {
                data_dir: tmp.path().join(dir_name),
                bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
                enable_webui: false,
                webui_dist: None,
                device_name: name.into(),
                sync_interval_secs: 0,
                enable_mdns: false,
            })
            .unwrap()
        };

        let state_a = make_node("node-a", "peer-a");
        let state_b = make_node("node-b", "peer-b");
        let state_c = make_node("node-c", "peer-c");

        let la = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_a = la.local_addr().unwrap();
        let sa = tokio::spawn(async move {
            axum::serve(la, build_router(state_a, false, None))
                .await
                .unwrap();
        });

        let lb = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_b = lb.local_addr().unwrap();
        let sb = tokio::spawn(async move {
            axum::serve(lb, build_router(state_b, false, None))
                .await
                .unwrap();
        });

        let lc = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_c = lc.local_addr().unwrap();
        let sc = tokio::spawn(async move {
            axum::serve(lc, build_router(state_c, false, None))
                .await
                .unwrap();
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let _ = client
            .post(format!("http://{addr_a}/api/v1/peers"))
            .json(&json!({"baseUrl": format!("http://{addr_b}")}))
            .send()
            .await
            .unwrap();
        let _ = client
            .post(format!("http://{addr_b}/api/v1/peers"))
            .json(&json!({"baseUrl": format!("http://{addr_c}")}))
            .send()
            .await
            .unwrap();

        let agent_dir = tmp.path().join("agent-a");
        std::fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        std::fs::write(
            agent_dir.join("sessions/chat.jsonl"),
            "{\"record_id\":\"mh1\",\"session_id\":\"s-gossip\",\"role\":\"user\",\"message\":{\"text\":\"Decentralized multihop gossip from A via B to C\"}}\n",
        )
        .unwrap();
        let yaml = "version: 1\nkind: Adapter\nid: gossip-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        let _ = client
            .post(format!("http://{addr_a}/api/v1/adapters/save"))
            .json(&json!({
                "configYaml": yaml,
                "agentDataDir": agent_dir.to_string_lossy()
            }))
            .send()
            .await
            .unwrap();

        let sync_ab: Value = client
            .post(format!("http://{addr_a}/api/v1/sync/now"))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sync_ab["pushedBundles"], 1);

        let sync_bc: Value = client
            .post(format!("http://{addr_b}/api/v1/sync/now"))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sync_bc["pushedBundles"], 1);

        let c_sessions: Value = client
            .get(format!("http://{addr_c}/api/v1/sessions?q=multihop"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(c_sessions.as_array().unwrap().len(), 1);

        let repeat_ab: Value = client
            .post(format!("http://{addr_a}/api/v1/sync/now"))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(repeat_ab["pushedBundles"], 0);
        assert_eq!(repeat_ab["pulledBundles"], 0);

        let repeat_bc: Value = client
            .post(format!("http://{addr_b}/api/v1/sync/now"))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(repeat_bc["pushedBundles"], 0);
        assert_eq!(repeat_bc["pulledBundles"], 0);

        sa.abort();
        sb.abort();
        sc.abort();
    }

    #[tokio::test]
    async fn peer_adapter_templates_are_shared_without_leaking_local_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let state_a = AppState::open(&DaemonConfig {
            data_dir: tmp.path().join("node-a"),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "source-mac".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();
        let state_b = AppState::open(&DaemonConfig {
            data_dir: tmp.path().join("node-b"),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "fresh-win".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();

        let la = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_a = la.local_addr().unwrap();
        let sa = tokio::spawn(async move {
            axum::serve(la, build_router(state_a, false, None))
                .await
                .unwrap();
        });
        let lb = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_b = lb.local_addr().unwrap();
        let sb = tokio::spawn(async move {
            axum::serve(lb, build_router(state_b, false, None))
                .await
                .unwrap();
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let secret_local_dir = tmp.path().join("private-local-agent-dir");
        std::fs::create_dir_all(&secret_local_dir).unwrap();
        let yaml = "version: 1\nkind: Adapter\nid: shared-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        let _ = client
            .post(format!("http://{addr_a}/api/v1/adapters/save"))
            .json(&json!({
                "configYaml": yaml,
                "agentDataDir": secret_local_dir.to_string_lossy()
            }))
            .send()
            .await
            .unwrap();

        let _ = client
            .post(format!("http://{addr_b}/api/v1/peers"))
            .json(&json!({"baseUrl": format!("http://{addr_a}")}))
            .send()
            .await
            .unwrap();

        let resp: Value = client
            .get(format!("http://{addr_b}/api/v1/peers/adapter-templates"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let templates = resp["templates"].as_array().unwrap();
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0]["id"], "shared-cli");
        assert_eq!(templates[0]["fromPeerName"], "source-mac");
        assert!(!resp.to_string().contains("private-local-agent-dir"));

        sa.abort();
        sb.abort();
    }

    #[tokio::test]
    async fn inspect_handles_quoted_paths_non_null_selectors_and_distinct_adapter_roots() {
        let dir_daemon = tempfile::tempdir().unwrap();
        let dir_tool_a = tempfile::tempdir().unwrap();
        let dir_tool_b = tempfile::tempdir().unwrap();
        let sub_a = dir_tool_a.path().join(".alpha-tool");
        let sub_b = dir_tool_b.path().join(".beta-tool");
        std::fs::create_dir_all(sub_a.join("sessions")).unwrap();
        std::fs::create_dir_all(sub_b.join("sessions")).unwrap();
        std::fs::write(
            sub_a.join("sessions/s1.jsonl"),
            "{\"record_id\":\"r1\",\"session_id\":\"s1\",\"role\":\"user\",\"message\":{\"text\":\"hello a\"}}\n",
        )
        .unwrap();
        std::fs::write(
            sub_b.join("sessions/s2.jsonl"),
            "{\"record_id\":\"r2\",\"session_id\":\"s2\",\"role\":\"user\",\"message\":{\"text\":\"hello b\"}}\n",
        )
        .unwrap();

        let state = AppState::open(&DaemonConfig {
            data_dir: dir_daemon.path().to_path_buf(),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "inspect-node".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = build_router(state.clone(), false, None);
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let base = format!("http://{addr}");

        let schema_resp = client
            .get(format!("{base}/api/v1/adapters/schema"))
            .send()
            .await
            .unwrap();
        assert_eq!(schema_resp.status(), reqwest::StatusCode::OK);
        let schema_val: Value = schema_resp.json().await.unwrap();
        assert_eq!(schema_val["schemaVersion"], 1);
        assert!(schema_val["schema"].is_object());

        let quoted = format!("\"{}\"", sub_a.display());
        let resp = client
            .post(format!("{base}/api/v1/adapters/inspect"))
            .json(&json!({"directoryPath": quoted}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        let payload: Value = resp.json().await.unwrap();
        let findings = payload["findings"].as_array().unwrap();
        assert!(!findings.is_empty());
        for finding in findings {
            assert!(finding["safeSelectors"].is_array());
            assert!(!finding["safeSelectors"].as_array().unwrap().is_empty());
        }
        let yaml_a = payload["suggestedYaml"].as_str().unwrap().to_string();
        assert!(yaml_a.contains("id: alpha-tool"));
        assert!(yaml_a.contains("data-alpha-tool: agentData"));

        let save_a = client
            .post(format!("{base}/api/v1/adapters/save"))
            .json(&json!({
                "configYaml": yaml_a,
                "agentDataDir": quoted
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(save_a.status(), reqwest::StatusCode::OK);

        let resp_b = client
            .post(format!("{base}/api/v1/adapters/inspect"))
            .json(&json!({"directoryPath": sub_b.to_string_lossy()}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp_b.status(), reqwest::StatusCode::OK);
        let payload_b: Value = resp_b.json().await.unwrap();
        let yaml_b = payload_b["suggestedYaml"].as_str().unwrap().to_string();
        let save_b = client
            .post(format!("{base}/api/v1/adapters/save"))
            .json(&json!({
                "configYaml": yaml_b,
                "agentDataDir": sub_b.to_string_lossy()
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(save_b.status(), reqwest::StatusCode::OK);

        let bad_resp = client
            .post(format!("{base}/api/v1/adapters/inspect"))
            .json(&json!({"directoryPath": ""}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_resp.status(), reqwest::StatusCode::BAD_REQUEST);
        let bad_payload: Value = bad_resp.json().await.unwrap();
        assert_eq!(bad_payload["error"], "directory path cannot be empty");

        let rt = state.runtime.lock().unwrap();
        assert_eq!(
            rt.engine
                .root_binding("data-alpha-tool")
                .unwrap()
                .local_directory,
            sub_a
        );
        assert_eq!(
            rt.engine
                .root_binding("data-beta-tool")
                .unwrap()
                .local_directory,
            sub_b
        );
        server.abort();
    }

    #[tokio::test]
    async fn dual_node_lww_policy_sync_enforces_unidirectional_and_workspace_filtering() {
        let tmp = tempfile::tempdir().unwrap();
        let data_a = tmp.path().join("node-a");
        let data_b = tmp.path().join("node-b");
        let tool_a = tmp.path().join("tool-a");
        std::fs::create_dir_all(tool_a.join("sessions")).unwrap();
        std::fs::write(
            tool_a.join("sessions/keep.jsonl"),
            concat!(
                "{\"type\":\"session\",\"id\":\"s-keep\",\"cwd\":\"/Users/alice/work/AlphaApp\"}\n",
                "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":\"Alpha sync item\"}}\n"
            ),
        )
        .unwrap();
        std::fs::write(
            tool_a.join("sessions/skip.jsonl"),
            concat!(
                "{\"type\":\"session\",\"id\":\"s-skip\",\"cwd\":\"/Users/alice/work/SecretApp\"}\n",
                "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":\"Secret blocked item\"}}\n"
            ),
        )
        .unwrap();

        let state_a = AppState::open(&DaemonConfig {
            data_dir: data_a,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "mac-node".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();
        let state_b = AppState::open(&DaemonConfig {
            data_dir: data_b,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "win-node".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();

        let dev_a = state_a.runtime.lock().unwrap().profile.device_id.clone();
        let dev_b = state_b.runtime.lock().unwrap().profile.device_id.clone();

        let listener_a = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_a = listener_a.local_addr().unwrap();
        let srv_a = tokio::spawn(async move {
            let _ = axum::serve(listener_a, build_router(state_a.clone(), false, None)).await;
        });

        let listener_b = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_b = listener_b.local_addr().unwrap();
        let srv_b = tokio::spawn(async move {
            let _ = axum::serve(listener_b, build_router(state_b.clone(), false, None)).await;
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let base_a = format!("http://{addr_a}");
        let base_b = format!("http://{addr_b}");

        let yaml = r#"
version: 1
kind: Adapter
id: tool-a
roots:
  data-tool-a: agentData
sources:
  session-log:
    kind: textLog
    encoding: utf8-lines
    rootId: data-tool-a
    glob:
      - '**'
      - '*.jsonl'
"#;
        let save_res = client
            .post(format!("{base_a}/api/v1/adapters/save"))
            .json(&json!({
                "configYaml": yaml,
                "agentDataDir": tool_a.to_string_lossy(),
                "displayName": "Tool A"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(save_res.status(), reqwest::StatusCode::OK);

        let add_peer = client
            .post(format!("{base_a}/api/v1/peers"))
            .json(&json!({ "baseUrl": base_b }))
            .send()
            .await
            .unwrap();
        assert_eq!(add_peer.status(), reqwest::StatusCode::OK);

        let put_pol = client
            .put(format!("{base_a}/api/v1/peers/{dev_b}/policy"))
            .json(&json!({
                "direction": "send_only",
                "inbound": { "enabled": false, "mode": "all" },
                "outbound": {
                    "enabled": true,
                    "mode": "selected",
                    "includeAdapters": [],
                    "includeWorkspaces": ["tool-a::alphaapp"],
                    "includeStandaloneAdapters": [],
                    "includeSessions": []
                },
                "relayEnabled": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(put_pol.status(), reqwest::StatusCode::OK);

        let win_pol: Value = client
            .get(format!("{base_b}/api/v1/peers/{dev_a}/policy"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(win_pol["direction"], "receive_only");
        assert_eq!(win_pol["relayEnabled"], false);

        let sync_res = client
            .post(format!("{base_a}/api/v1/sync/now"))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(sync_res.status(), reqwest::StatusCode::OK);

        let b_sessions: Vec<Value> = client
            .get(format!("{base_b}/api/v1/sessions"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(b_sessions.len(), 1);
        assert_eq!(b_sessions[0]["workspaceId"], "alphaapp");
        assert!(
            b_sessions[0]["title"]
                .as_str()
                .unwrap()
                .contains("Alpha sync item")
        );

        let flip_on_b = client
            .put(format!("{base_b}/api/v1/peers/{dev_a}/policy"))
            .json(&json!({
                "direction": "paused",
                "inbound": { "enabled": false, "mode": "all" },
                "outbound": { "enabled": false, "mode": "all" },
                "relayEnabled": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(flip_on_b.status(), reqwest::StatusCode::OK);

        let b_after_pause: Vec<Value> = client
            .get(format!("{base_b}/api/v1/sessions"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(b_after_pause.is_empty());

        let _ = client
            .post(format!("{base_a}/api/v1/sync/now"))
            .json(&json!({}))
            .send()
            .await
            .unwrap();

        let mac_pol: Value = client
            .get(format!("{base_a}/api/v1/peers/{dev_b}/policy"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(mac_pol["direction"], "paused");

        srv_a.abort();
        srv_b.abort();
    }

    #[tokio::test]
    async fn dual_node_auto_delivery_wait_mapping_rewrite_no_echo_and_consolidate() {
        let tmp = tempfile::tempdir().unwrap();
        let data_a = tmp.path().join("node-a");
        let data_b = tmp.path().join("node-b");

        let win_repo = tmp.path().join("WinProjName");
        std::fs::create_dir_all(win_repo.join(".git")).unwrap();
        std::fs::write(
            win_repo.join(".git/config"),
            "[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = https://github.com/alice/shared-repo.git\n",
        )
        .unwrap();

        let mac_repo = tmp.path().join("MacDifferentName");
        std::fs::create_dir_all(mac_repo.join(".git")).unwrap();
        std::fs::write(
            mac_repo.join(".git/config"),
            "[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = git@github.com:alice/shared-repo.git\n",
        )
        .unwrap();

        let agent_a = tmp.path().join("agent-a");
        let agent_b = tmp.path().join("agent-b");
        std::fs::create_dir_all(&agent_a).unwrap();
        std::fs::create_dir_all(&agent_b).unwrap();

        let win_repo_str = win_repo.to_string_lossy().to_string();
        let mac_repo_str = mac_repo.to_string_lossy().to_string();
        let session_line = serde_json::to_string(&json!({
            "session_id": "sess-shared-1",
            "cwd": win_repo_str,
            "role": "user",
            "content": format!("Refactor parser inside {}/src/lib.rs", win_repo_str),
            "timestamp": "2026-04-12T08:30:00.000Z"
        }))
        .unwrap();
        std::fs::write(
            agent_a.join("chat-shared.jsonl"),
            format!("{session_line}\n"),
        )
        .unwrap();

        let state_a = AppState::open(&DaemonConfig {
            data_dir: data_a,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-win".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();
        let dev_a = state_a.runtime.lock().unwrap().profile.device_id.clone();

        let state_b = AppState::open(&DaemonConfig {
            data_dir: data_b,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-mac".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();
        let dev_b = state_b.runtime.lock().unwrap().profile.device_id.clone();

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

        let base_a = format!("http://{addr_a}");
        let base_b = format!("http://{addr_b}");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let adapter_yaml = "version: 1\nkind: Adapter\nid: shared-cli\nroots:\n  agentdata: agentData\nsources:\n  session-log:\n    kind: textLog\n    encoding: utf8-lines\n    rootId: agentdata\n    glob:\n      - '**'\n      - '*.jsonl'\n";

        let save_a = client
            .post(format!("{base_a}/api/v1/adapters/save"))
            .json(&json!({
                "displayName": "Shared CLI",
                "configYaml": adapter_yaml,
                "agentDataDir": agent_a.to_string_lossy()
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(save_a.status(), reqwest::StatusCode::OK);

        let save_b = client
            .post(format!("{base_b}/api/v1/adapters/save"))
            .json(&json!({
                "displayName": "Shared CLI",
                "configYaml": adapter_yaml,
                "agentDataDir": agent_b.to_string_lossy()
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(save_b.status(), reqwest::StatusCode::OK);

        let add_peer_b = client
            .post(format!("{base_b}/api/v1/peers"))
            .json(&json!({ "baseUrl": base_a }))
            .send()
            .await
            .unwrap();
        assert_eq!(add_peer_b.status(), reqwest::StatusCode::OK);

        let add_peer_a = client
            .post(format!("{base_a}/api/v1/peers"))
            .json(&json!({ "baseUrl": base_b }))
            .send()
            .await
            .unwrap();
        assert_eq!(add_peer_a.status(), reqwest::StatusCode::OK);

        let put_pol = client
            .put(format!("{base_b}/api/v1/peers/{dev_a}/policy"))
            .json(&json!({
                "direction": "bidirectional",
                "inbound": { "enabled": true, "mode": "all" },
                "outbound": { "enabled": true, "mode": "all" },
                "relayEnabled": true,
                "delivery": {
                    "mode": "overwrite",
                    "overwriteStrategy": "baseline_device",
                    "baselineDeviceId": dev_a,
                    "aiConsolidateMode": "discuss_first",
                    "missingWorkspaceAction": "wait_mapping",
                    "adapterTargetMap": {}
                }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(put_pol.status(), reqwest::StatusCode::OK);

        let sync_a = client
            .post(format!("{base_a}/api/v1/sync/now"))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(sync_a.status(), reqwest::StatusCode::OK);

        let b_sessions_before: Vec<Value> = client
            .get(format!("{base_b}/api/v1/sessions"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(b_sessions_before.len(), 1);
        assert_eq!(b_sessions_before[0]["workspaceId"], "shared-repo");
        assert_eq!(b_sessions_before[0]["deliveryStatus"], "waiting_mapping");
        assert_eq!(b_sessions_before[0]["hasRawNative"], true);
        assert_eq!(
            b_sessions_before[0]["repoFingerprint"],
            "github.com/alice/shared-repo"
        );
        assert!(!agent_b.join("chat-shared.jsonl").exists());

        let b_ws_before: Value = client
            .get(format!("{base_b}/api/v1/workspaces"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let ws_list = b_ws_before["workspaces"].as_array().unwrap();
        let unmapped_ws = ws_list
            .iter()
            .find(|w| w["id"] == "shared-repo")
            .expect("shared-repo surfaced in workspaces");
        assert_eq!(unmapped_ws["missingLocalMapping"], true);
        assert_eq!(
            unmapped_ws["repoFingerprint"],
            "github.com/alice/shared-repo"
        );
        assert!(
            unmapped_ws["originDevices"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d.as_str() == Some("alice-win"))
        );

        let map_res: Value = client
            .put(format!("{base_b}/api/v1/workspaces/shared-repo/mapping"))
            .json(&json!({
                "deviceId": dev_b,
                "physicalRoot": mac_repo_str
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let mapped_ws = map_res["workspaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["id"] == "shared-repo")
            .unwrap();
        assert_eq!(mapped_ws["missingLocalMapping"], false);

        let delivered_file = agent_b.join("chat-shared.jsonl");
        assert!(delivered_file.exists());
        let delivered_text = std::fs::read_to_string(&delivered_file).unwrap();
        assert!(delivered_text.contains("MacDifferentName"));
        assert!(!delivered_text.contains("WinProjName"));

        let b_sessions_after: Vec<Value> = client
            .get(format!("{base_b}/api/v1/sessions"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(b_sessions_after[0]["deliveryStatus"], "written_native");
        assert!(
            b_sessions_after[0]["deliveryTargetPath"]
                .as_str()
                .unwrap()
                .ends_with("chat-shared.jsonl")
        );

        let sync_b_echo: Value = client
            .post(format!("{base_b}/api/v1/sync/now"))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sync_b_echo["capturedRecords"], 0);

        let ctx_resp = client
            .get(format!(
                "{base_b}/api/v1/workspaces/shared-repo/multi-device-context"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(ctx_resp.status(), reqwest::StatusCode::OK);
        let ctx_val: Value = ctx_resp.json().await.unwrap();
        assert_eq!(ctx_val["workspaceId"], "shared-repo");
        assert_eq!(ctx_val["repoFingerprint"], "github.com/alice/shared-repo");
        assert!(
            ctx_val["localWorkspacePath"]
                .as_str()
                .unwrap()
                .contains("MacDifferentName")
        );
        assert!(!ctx_val["entries"].as_array().unwrap().is_empty());
        assert!(!ctx_val["aiDiscussPromptZh"].as_str().unwrap().is_empty());
        assert!(!ctx_val["aiDiscussPromptEn"].as_str().unwrap().is_empty());

        let cons_resp = client
            .post(format!(
                "{base_b}/api/v1/workspaces/shared-repo/consolidate"
            ))
            .json(&json!({
                "strategy": "ai_consolidate",
                "aiMode": "auto"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(cons_resp.status(), reqwest::StatusCode::OK);
        let cons_val: Value = cons_resp.json().await.unwrap();
        assert_eq!(cons_val["status"], "ok");
        assert_eq!(cons_val["strategy"], "ai_consolidate");
        let written_paths = cons_val["writtenPaths"].as_array().unwrap();
        assert_eq!(written_paths.len(), 1);
        assert!(Path::new(written_paths[0].as_str().unwrap()).exists());
        assert_eq!(cons_val["snapshotIds"].as_array().unwrap().len(), 1);
        assert!(!cons_val["summaryMarkdown"].as_str().unwrap().is_empty());

        srv_a.abort();
        srv_b.abort();
    }

    #[tokio::test]
    async fn settings_disk_usage_scans_authority_and_rollback_vault_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("node-disk");
        let state = AppState::open(&DaemonConfig {
            data_dir: data_dir.clone(),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "disk-node".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();

        let agent_dir = tmp.path().join("agent-disk");
        std::fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        let padding = "x".repeat(20_000);
        let line = serde_json::to_string(&json!({
            "record_id": "rd1",
            "session_id": "sess-disk-1",
            "role": "user",
            "message": { "text": format!("Inspect /Users/alice/diskproj/src/lib.rs {padding}") }
        }))
        .unwrap();
        std::fs::write(agent_dir.join("sessions/chat.jsonl"), format!("{line}\n")).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            axum::serve(listener, build_router(state, false, None))
                .await
                .unwrap();
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let yaml = "version: 1\nkind: Adapter\nid: disk-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        assert_eq!(
            client
                .post(format!("http://{addr}/api/v1/adapters/save"))
                .json(&json!({
                    "configYaml": yaml,
                    "agentDataDir": agent_dir.to_string_lossy()
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .post(format!("http://{addr}/api/v1/sync/now"))
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );

        let sessions: Value = client
            .get(format!("http://{addr}/api/v1/sessions"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let sid = sessions[0]["id"].as_str().unwrap();

        let out_dir = tmp.path().join("mat-out");
        std::fs::create_dir_all(&out_dir).unwrap();
        std::fs::write(out_dir.join("handoff.jsonl"), format!("{padding}\n")).unwrap();
        assert_eq!(
            client
                .post(format!("http://{addr}/api/v1/sessions/{sid}/materialize"))
                .json(&json!({
                    "targetDir": out_dir.to_string_lossy(),
                    "filename": "handoff.jsonl"
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );

        let (sessions_bytes, snapshots_bytes, cache_bytes) =
            settings::measure_disk_usage_bytes(&data_dir);
        assert!(sessions_bytes > 0);
        assert!(snapshots_bytes > 0);
        assert!(cache_bytes > 0);

        let conflicts: Value = client
            .get(format!("http://{addr}/api/v1/conflicts"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let usage = &conflicts["diskUsageByDevice"][0];
        assert!(usage["sessionsMB"].as_f64().unwrap() > 0.0);
        assert!(usage["snapshotsMB"].as_f64().unwrap() > 0.0);
        assert!(usage["cacheMB"].as_f64().unwrap() > 0.0);

        srv.abort();
    }

    #[tokio::test]
    async fn policy_switch_from_library_only_to_new_copy_replays_synced_bundles_idempotently() {
        let tmp = tempfile::tempdir().unwrap();
        let data_a = tmp.path().join("node-a");
        let data_b = tmp.path().join("node-b");
        let agent_a = tmp.path().join("agent-a");
        let agent_b = tmp.path().join("agent-b");
        std::fs::create_dir_all(&agent_a).unwrap();
        std::fs::create_dir_all(&agent_b).unwrap();

        let session_line = serde_json::to_string(&json!({
            "session_id": "sess-replay-1",
            "role": "user",
            "content": "Discuss architecture trade-offs",
            "timestamp": "2026-04-12T09:00:00.000Z"
        }))
        .unwrap();
        std::fs::write(
            agent_a.join("chat-replay.jsonl"),
            format!("{session_line}\n"),
        )
        .unwrap();

        let state_a = AppState::open(&DaemonConfig {
            data_dir: data_a,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-win".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();
        let dev_a = state_a.runtime.lock().unwrap().profile.device_id.clone();

        let state_b = AppState::open(&DaemonConfig {
            data_dir: data_b,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-mac".into(),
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

        let base_a = format!("http://{addr_a}");
        let base_b = format!("http://{addr_b}");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let adapter_yaml = "version: 1\nkind: Adapter\nid: replay-cli\nroots:\n  agentdata: agentData\nsources:\n  session-log:\n    kind: textLog\n    encoding: utf8-lines\n    rootId: agentdata\n    glob:\n      - '**'\n      - '*.jsonl'\n";

        assert_eq!(
            client
                .post(format!("{base_a}/api/v1/adapters/save"))
                .json(&json!({
                    "displayName": "Replay CLI",
                    "configYaml": adapter_yaml,
                    "agentDataDir": agent_a.to_string_lossy()
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .post(format!("{base_b}/api/v1/adapters/save"))
                .json(&json!({
                    "displayName": "Replay CLI",
                    "configYaml": adapter_yaml,
                    "agentDataDir": agent_b.to_string_lossy()
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .post(format!("{base_a}/api/v1/peers"))
                .json(&json!({ "baseUrl": base_b }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .post(format!("{base_a}/api/v1/sync/now"))
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );

        assert!(!agent_b.join("chat-replay.jsonl").exists());

        let policy_body = json!({
            "direction": "bidirectional",
            "inbound": { "enabled": true, "mode": "all" },
            "outbound": { "enabled": true, "mode": "all" },
            "relayEnabled": true,
            "delivery": {
                "mode": "new_copy",
                "overwriteStrategy": "baseline_device",
                "baselineDeviceId": null,
                "aiConsolidateMode": "discuss_first",
                "missingWorkspaceAction": "wait_mapping",
                "adapterTargetMap": {}
            }
        });
        assert_eq!(
            client
                .put(format!("{base_b}/api/v1/peers/{dev_a}/policy"))
                .json(&policy_body)
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );

        let delivered = agent_b.join("chat-replay.jsonl");
        assert!(delivered.exists());
        assert_eq!(std::fs::read_dir(&agent_b).unwrap().count(), 1);

        assert_eq!(
            client
                .put(format!("{base_b}/api/v1/peers/{dev_a}/policy"))
                .json(&policy_body)
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(std::fs::read_dir(&agent_b).unwrap().count(), 1);

        srv_a.abort();
        srv_b.abort();
    }

    #[tokio::test]
    async fn auto_delivery_ai_consolidate_auto_writes_consolidated_handoff_not_raw_overwrite() {
        let tmp = tempfile::tempdir().unwrap();
        let data_a = tmp.path().join("node-a");
        let data_b = tmp.path().join("node-b");
        let repo_a = tmp.path().join("RepoWin");
        let repo_b = tmp.path().join("RepoMac");
        std::fs::create_dir_all(repo_a.join(".git")).unwrap();
        std::fs::write(
            repo_a.join(".git/config"),
            "[remote \"origin\"]\n\turl = https://github.com/alice/ai-auto-repo.git\n",
        )
        .unwrap();
        std::fs::create_dir_all(repo_b.join(".git")).unwrap();
        std::fs::write(
            repo_b.join(".git/config"),
            "[remote \"origin\"]\n\turl = https://github.com/alice/ai-auto-repo.git\n",
        )
        .unwrap();

        let agent_a = tmp.path().join("agent-a");
        let agent_b = tmp.path().join("agent-b");
        std::fs::create_dir_all(&agent_a).unwrap();
        std::fs::create_dir_all(&agent_b).unwrap();

        let line_a = serde_json::to_string(&json!({
            "session_id": "sess-auto-1",
            "cwd": repo_a.to_string_lossy(),
            "role": "user",
            "content": "Implemented parser step on device A",
            "timestamp": "2026-04-12T10:00:00.000Z"
        }))
        .unwrap();
        std::fs::write(agent_a.join("chat-auto.jsonl"), format!("{line_a}\n")).unwrap();

        let original_b = "{\"session_id\":\"local-b\",\"role\":\"user\",\"content\":\"Keep local raw file intact\"}\n";
        std::fs::write(agent_b.join("chat-auto.jsonl"), original_b).unwrap();

        let state_a = AppState::open(&DaemonConfig {
            data_dir: data_a,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-win".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();
        let dev_a = state_a.runtime.lock().unwrap().profile.device_id.clone();

        let state_b = AppState::open(&DaemonConfig {
            data_dir: data_b,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-mac".into(),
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

        let base_a = format!("http://{addr_a}");
        let base_b = format!("http://{addr_b}");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let adapter_yaml = "version: 1\nkind: Adapter\nid: auto-cli\nroots:\n  agentdata: agentData\nsources:\n  session-log:\n    kind: textLog\n    encoding: utf8-lines\n    rootId: agentdata\n    glob:\n      - '**'\n      - '*.jsonl'\n";

        assert_eq!(
            client
                .post(format!("{base_a}/api/v1/adapters/save"))
                .json(&json!({
                    "displayName": "Auto CLI",
                    "configYaml": adapter_yaml,
                    "agentDataDir": agent_a.to_string_lossy()
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .post(format!("{base_b}/api/v1/adapters/save"))
                .json(&json!({
                    "displayName": "Auto CLI",
                    "configYaml": adapter_yaml,
                    "agentDataDir": agent_b.to_string_lossy()
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .put(format!("{base_b}/api/v1/workspaces/ai-auto-repo/mapping"))
                .json(&json!({
                    "deviceId": "",
                    "physicalRoot": repo_b.to_string_lossy()
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .post(format!("{base_a}/api/v1/peers"))
                .json(&json!({ "baseUrl": base_b }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .put(format!("{base_b}/api/v1/peers/{dev_a}/policy"))
                .json(&json!({
                    "direction": "bidirectional",
                    "inbound": { "enabled": true, "mode": "all" },
                    "outbound": { "enabled": true, "mode": "all" },
                    "relayEnabled": true,
                    "delivery": {
                        "mode": "overwrite",
                        "overwriteStrategy": "ai_consolidate",
                        "baselineDeviceId": null,
                        "aiConsolidateMode": "auto",
                        "missingWorkspaceAction": "wait_mapping",
                        "adapterTargetMap": {}
                    }
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .post(format!("{base_a}/api/v1/sync/now"))
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );

        assert_eq!(
            std::fs::read_to_string(agent_b.join("chat-auto.jsonl")).unwrap(),
            original_b
        );
        let consolidated_path = repo_b
            .join(".agentloom")
            .join("handoffs")
            .join("agentloom-consolidated-ai-auto-repo.md");
        assert!(consolidated_path.exists());
        let consolidated_md = std::fs::read_to_string(&consolidated_path).unwrap();
        assert!(consolidated_md.contains("Consolidated Handoff: ai-auto-repo"));

        let b_sessions: Vec<Value> = client
            .get(format!("{base_b}/api/v1/sessions"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let remote_sess = b_sessions
            .iter()
            .find(|s| s["deviceId"] == dev_a)
            .expect("synced remote session");
        assert_eq!(remote_sess["deliveryStatus"], "written_handoff");

        srv_a.abort();
        srv_b.abort();
    }

    #[tokio::test]
    async fn workspace_mapping_preserves_name_and_other_devices_and_retries_queued_barrier() {
        let tmp = tempfile::tempdir().unwrap();
        let data_b = tmp.path().join("node-b");
        let state_b = AppState::open(&DaemonConfig {
            data_dir: data_b.clone(),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-mac".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();
        let local_dev_b = state_b.runtime.lock().unwrap().profile.device_id.clone();

        {
            let mut rt = state_b.runtime.lock().unwrap();
            rt.workspaces.push(json!({
                "id": "proj-alpha",
                "name": "Alpha Display Name",
                "rootId": "proj-alpha",
                "defaultBranch": "develop",
                "mappings": [{
                    "deviceId": "dev-remote-1",
                    "deviceName": "alice-win",
                    "platform": "windows",
                    "physicalRoot": "E:\\Projects\\Alpha",
                    "verified": true
                }],
                "environments": []
            }));
        }

        let listener_b = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_b = listener_b.local_addr().unwrap();
        let srv_b = tokio::spawn(async move {
            axum::serve(listener_b, build_router(state_b, false, None))
                .await
                .unwrap();
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let local_dir = tmp.path().join("AlphaLocal");
        std::fs::create_dir_all(&local_dir).unwrap();
        let mapped_resp: Value = client
            .put(format!(
                "http://{addr_b}/api/v1/workspaces/proj-alpha/mapping"
            ))
            .json(&json!({
                "deviceId": "",
                "physicalRoot": local_dir.to_string_lossy()
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let ws = mapped_resp["workspaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["id"] == "proj-alpha")
            .unwrap();
        assert_eq!(ws["name"], "Alpha Display Name");
        let mappings = ws["mappings"].as_array().unwrap();
        assert_eq!(mappings.len(), 2);
        assert!(mappings.iter().any(|m| m["deviceId"] == "dev-remote-1"));
        assert!(mappings.iter().any(|m| m["deviceId"] == local_dev_b));

        delivery::record_pending_status(
            &data_b,
            "queued_running",
            "cli-a",
            "proj-alpha",
            "sess-queued-1",
            "dev-remote-1",
            "sha256:abc",
        );
        let overview: Value = client
            .get(format!("http://{addr_b}/api/v1/overview"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let queue = overview["pendingApplyQueue"].as_array().unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0]["workspaceId"], "proj-alpha");
        assert_eq!(queue[0]["sessionId"], "sess-queued-1");

        let active_file = tmp.path().join("active.jsonl");
        std::fs::write(&active_file, "{\"running\":true}\n").unwrap();
        assert!(matches!(
            delivery::check_write_barrier(&data_b, &active_file),
            loom_core::apply::WriteBarrierStatus::TargetRunning { .. }
        ));
        let old_time = std::time::SystemTime::now() - Duration::from_secs(10);
        std::fs::File::options()
            .write(true)
            .open(&active_file)
            .unwrap()
            .set_modified(old_time)
            .unwrap();
        assert!(matches!(
            delivery::check_write_barrier(&data_b, &active_file),
            loom_core::apply::WriteBarrierStatus::VerifiedStopped
        ));

        srv_b.abort();
    }

    #[tokio::test]
    async fn asymmetric_nat_inbound_peer_stays_online_diagnoses_ok_and_serves_pushed_catalog() {
        let tmp = tempfile::tempdir().unwrap();
        let data_upstream = tmp.path().join("upstream-win");
        let state = AppState::open(&DaemonConfig {
            data_dir: data_upstream,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "win-upstream".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, build_router(state.clone(), false, None)).await;
        });

        let base = format!("http://{addr}");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let nat_mac_url = "http://192.0.2.153:18790";

        let pushed_summary = json!({
            "deviceId": "dev-mac-nat",
            "deviceName": "mac-behind-nat",
            "totalSessions": 1,
            "cachedOffline": false,
            "apps": [{
                "adapterId": "demo-cli",
                "displayName": "Demo CLI",
                "sessionCount": 1,
                "latestUpdatedAt": "2026-12-08T12:00:00.000Z",
                "workspaces": [{
                    "workspaceId": "alpha",
                    "workspaceName": "Alpha",
                    "sessionCount": 1,
                    "latestUpdatedAt": "2026-12-08T12:00:00.000Z",
                    "sessions": [{
                        "sessionRef": "s-1",
                        "recordId": "r-1",
                        "title": "NAT pushed session",
                        "workspaceId": "alpha",
                        "isStandalone": false,
                        "updatedAt": "2026-12-08T12:00:00.000Z",
                        "bundleId": null
                    }]
                }],
                "standaloneSessions": []
            }]
        });

        let push_res = client
            .post(format!("{base}/api/v1/peer/catalog-summary"))
            .header("X-AgentLoom-Device-Id", "dev-mac-nat")
            .header("X-AgentLoom-Device-Name", "mac-behind-nat")
            .header("X-AgentLoom-Platform", "macos")
            .header("X-AgentLoom-Version", env!("CARGO_PKG_VERSION"))
            .header("X-AgentLoom-Listen-Url", nat_mac_url)
            .json(&pushed_summary)
            .send()
            .await
            .unwrap();
        assert_eq!(push_res.status(), reqwest::StatusCode::OK);

        let cat_res: Value = client
            .get(format!("{base}/api/v1/peers/dev-mac-nat/catalog-summary"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cat_res["cachedOffline"], false);
        assert_eq!(cat_res["totalSessions"], 1);

        let diag_res: Value = client
            .post(format!("{base}/api/v1/network/diagnose"))
            .json(&json!({ "target": nat_mac_url }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let steps = diag_res["diagnosticSteps"].as_array().unwrap();
        assert!(steps.iter().all(|s| s["status"] == "ok"));
        assert!(
            steps
                .iter()
                .any(|s| s["layerName"] == "Inbound Bidirectional Channel")
        );

        let add_res: Value = client
            .post(format!("{base}/api/v1/peers"))
            .json(&json!({ "baseUrl": nat_mac_url }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let peers = add_res["peers"].as_array().unwrap();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0]["id"], "dev-mac-nat");
        assert_eq!(peers[0]["online"], true);

        srv.abort();
    }

    #[tokio::test]
    async fn sync_routes_one_to_many_cross_app_new_dir_and_same_device_e2e() {
        let tmp = tempfile::tempdir().unwrap();
        let data_win = tmp.path().join("node-win");
        let data_mac = tmp.path().join("node-mac");
        let agent_a_win = tmp.path().join("agent-a-win");
        let agent_a_mac = tmp.path().join("agent-a-mac");
        let agent_b_mac = tmp.path().join("agent-b-mac");
        let mac_alpha_ws = tmp.path().join("mac-projects").join("proj-alpha");
        let mac_local_ws = tmp.path().join("mac-projects").join("mac-local");
        let mac_projects_parent = tmp.path().join("mac-projects");
        std::fs::create_dir_all(&agent_a_win).unwrap();
        std::fs::create_dir_all(&agent_a_mac).unwrap();
        std::fs::create_dir_all(&agent_b_mac).unwrap();
        std::fs::create_dir_all(&mac_alpha_ws).unwrap();
        std::fs::create_dir_all(&mac_local_ws).unwrap();

        let state_win = AppState::open(&DaemonConfig {
            data_dir: data_win,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-win".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();
        let state_mac = AppState::open(&DaemonConfig {
            data_dir: data_mac,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-mac".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();

        let win_id = state_win.runtime.lock().unwrap().profile.device_id.clone();
        let mac_id = state_mac.runtime.lock().unwrap().profile.device_id.clone();

        let listener_win = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_win = listener_win.local_addr().unwrap();
        let srv_win = tokio::spawn(async move {
            let _ = axum::serve(listener_win, build_router(state_win, false, None)).await;
        });

        let listener_mac = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_mac = listener_mac.local_addr().unwrap();
        let srv_mac = tokio::spawn(async move {
            let _ = axum::serve(listener_mac, build_router(state_mac, false, None)).await;
        });

        let base_win = format!("http://{addr_win}");
        let base_mac = format!("http://{addr_mac}");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let agent_a_yaml = "version: 1\nkind: Adapter\nid: demo-agent-a\nroots:\n  agent-a-data: agentData\nsources:\n  session-log:\n    kind: textLog\n    encoding: utf8-lines\n    rootId: agent-a-data\n    glob:\n      - '**'\n      - '*.jsonl'\n";
        let agent_b_yaml = "version: 1\nkind: Adapter\nid: demo-agent-b\nroots:\n  agent-b-data: agentData\nsources:\n  session-log:\n    kind: textLog\n    encoding: utf8-lines\n    rootId: agent-b-data\n    glob:\n      - '**'\n      - '*.jsonl'\n";

        assert_eq!(
            client
                .post(format!("{base_win}/api/v1/adapters/save"))
                .json(&json!({
                    "displayName": "Demo Agent A",
                    "configYaml": agent_a_yaml,
                    "agentDataDir": agent_a_win.to_string_lossy(),
                    "syncScope": {
                        "mode": "selected",
                        "includeWorkspaces": [],
                        "includeStandalone": false,
                        "includeSessions": []
                    }
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::BAD_REQUEST
        );

        assert_eq!(
            client
                .post(format!("{base_win}/api/v1/adapters/save"))
                .json(&json!({
                    "displayName": "Demo Agent A",
                    "configYaml": agent_a_yaml,
                    "agentDataDir": agent_a_win.to_string_lossy()
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .put(format!("{base_win}/api/v1/adapters/demo-agent-a/scope"))
                .json(&json!({
                    "mode": "selected",
                    "includeWorkspaces": [],
                    "includeStandalone": false,
                    "includeSessions": []
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::BAD_REQUEST
        );
        assert_eq!(
            client
                .post(format!("{base_mac}/api/v1/adapters/save"))
                .json(&json!({
                    "displayName": "Demo Agent A",
                    "configYaml": agent_a_yaml,
                    "agentDataDir": agent_a_mac.to_string_lossy()
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .post(format!("{base_mac}/api/v1/adapters/save"))
                .json(&json!({
                    "displayName": "Demo Agent B",
                    "configYaml": agent_b_yaml,
                    "agentDataDir": agent_b_mac.to_string_lossy()
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );

        assert_eq!(
            client
                .put(format!("{base_mac}/api/v1/workspaces/proj-alpha/mapping"))
                .json(&json!({
                    "physicalRoot": mac_alpha_ws.to_string_lossy()
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );

        assert_eq!(
            client
                .post(format!("{base_win}/api/v1/peers"))
                .json(&json!({ "baseUrl": base_mac }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .post(format!("{base_mac}/api/v1/peers"))
                .json(&json!({ "baseUrl": base_win }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );

        assert_eq!(
            client
                .post(format!("{base_mac}/api/v1/sync/now"))
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );

        let routes_view_win: Value = client
            .get(format!("{base_win}/api/v1/routes"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let catalogs = routes_view_win["catalogs"].as_array().unwrap();
        assert!(catalogs.len() >= 2);
        assert_eq!(catalogs[0]["deviceId"], win_id);
        assert_eq!(catalogs[0]["isLocal"], true);
        let mac_catalog = catalogs
            .iter()
            .find(|c| c["deviceId"] == mac_id)
            .expect("mac catalog visible on win");
        assert_eq!(mac_catalog["isLocal"], false);
        assert_eq!(mac_catalog["online"], true);
        let mac_apps = mac_catalog["apps"].as_array().unwrap();
        let agent_b_app = mac_apps
            .iter()
            .find(|a| a["adapterId"] == "demo-agent-b")
            .expect("mac demo-agent-b visible on win even with 0 sessions");
        assert_eq!(agent_b_app["sessionCount"], 0);
        assert!(mac_apps.iter().any(|a| a["adapterId"] == "demo-agent-a"));

        assert_eq!(
            client
                .post(format!("{base_win}/api/v1/routes"))
                .json(&json!({
                    "source": {
                        "deviceId": win_id,
                        "adapterId": "demo-agent-a",
                        "scopeMode": "selected",
                        "includeWorkspaces": [],
                        "includeStandalone": false,
                        "includeSessions": []
                    },
                    "target": {
                        "deviceId": mac_id,
                        "targetKind": "adapter",
                        "targetAdapterId": "demo-agent-a"
                    }
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::BAD_REQUEST
        );
        assert_eq!(
            client
                .post(format!("{base_mac}/api/v1/routes"))
                .json(&json!({
                    "source": {
                        "deviceId": mac_id,
                        "adapterId": "demo-agent-a",
                        "scopeMode": "all"
                    },
                    "target": {
                        "deviceId": mac_id,
                        "targetKind": "adapter",
                        "targetAdapterId": "demo-agent-a"
                    }
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::BAD_REQUEST
        );
        assert_eq!(
            client
                .post(format!("{base_mac}/api/v1/routes"))
                .json(&json!({
                    "source": {
                        "deviceId": mac_id,
                        "adapterId": "demo-agent-a",
                        "scopeMode": "all"
                    },
                    "target": {
                        "deviceId": mac_id,
                        "targetKind": "adapter"
                    }
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::BAD_REQUEST
        );
        assert_eq!(
            client
                .post(format!("{base_win}/api/v1/routes"))
                .json(&json!({
                    "source": {
                        "deviceId": win_id,
                        "adapterId": "demo-agent-a",
                        "scopeMode": "all"
                    },
                    "target": {
                        "deviceId": mac_id,
                        "targetKind": "adapter",
                        "targetAdapterId": "demo-agent-b",
                        "workspaceMode": "new_dir",
                        "targetWorkspacePath": mac_projects_parent.to_string_lossy(),
                        "newWorkspaceName": "../escape"
                    }
                }))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::BAD_REQUEST
        );

        let route1_res: Value = client
            .post(format!("{base_win}/api/v1/routes"))
            .json(&json!({
                "name": "Win Demo Agent A proj-alpha -> Mac Demo Agent A",
                "source": {
                    "deviceId": win_id,
                    "adapterId": "demo-agent-a",
                    "scopeMode": "selected",
                    "includeWorkspaces": ["proj-alpha"],
                    "includeStandalone": false,
                    "includeSessions": []
                },
                "target": {
                    "deviceId": mac_id,
                    "targetKind": "adapter",
                    "targetAdapterId": "demo-agent-a",
                    "workspaceMode": "auto_match"
                },
                "direction": "bidirectional",
                "writeMode": "overwrite",
                "overwriteStrategy": "baseline_device",
                "baselineDeviceId": win_id
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let route1_id = route1_res["route"]["routeId"].as_str().unwrap().to_string();
        assert!(!route1_id.is_empty());

        let route2_res: Value = client
            .post(format!("{base_win}/api/v1/routes"))
            .json(&json!({
                "name": "Win Demo Agent A proj-alpha -> Mac Demo Agent B proj-alpha-v2",
                "source": {
                    "deviceId": win_id,
                    "adapterId": "demo-agent-a",
                    "scopeMode": "selected",
                    "includeWorkspaces": ["proj-alpha"],
                    "includeStandalone": false,
                    "includeSessions": []
                },
                "target": {
                    "deviceId": mac_id,
                    "targetKind": "adapter",
                    "targetAdapterId": "demo-agent-b",
                    "workspaceMode": "new_dir",
                    "targetWorkspacePath": mac_projects_parent.to_string_lossy(),
                    "newWorkspaceName": "proj-alpha-v2"
                },
                "direction": "one_way",
                "writeMode": "new_copy"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let route2_id = route2_res["route"]["routeId"].as_str().unwrap().to_string();
        assert!(!route2_id.is_empty());

        let route3_res: Value = client
            .post(format!("{base_mac}/api/v1/routes"))
            .json(&json!({
                "name": "Mac Demo Agent A -> Mac Demo Agent B local-handoff",
                "source": {
                    "deviceId": mac_id,
                    "adapterId": "demo-agent-a",
                    "scopeMode": "selected",
                    "includeWorkspaces": ["mac-local"],
                    "includeStandalone": false,
                    "includeSessions": []
                },
                "target": {
                    "deviceId": mac_id,
                    "targetKind": "adapter",
                    "targetAdapterId": "demo-agent-b",
                    "workspaceMode": "new_dir",
                    "targetWorkspacePath": mac_projects_parent.to_string_lossy(),
                    "newWorkspaceName": "local-handoff"
                },
                "direction": "one_way",
                "writeMode": "new_copy"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let route3_id = route3_res["route"]["routeId"].as_str().unwrap().to_string();
        assert!(!route3_id.is_empty());
        let mac_local_handoff_dir = mac_projects_parent.join("local-handoff");
        assert!(mac_local_handoff_dir.is_dir());

        let peers_win: Value = client
            .get(format!("{base_win}/api/v1/peers"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let mac_peer_entry = peers_win["peers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == mac_id)
            .unwrap();
        assert_eq!(mac_peer_entry["routeCount"], 3);

        let win_alpha_line1 = serde_json::to_string(&json!({
            "type": "session",
            "id": "sess-win-alpha",
            "cwd": r"C:\Users\alice\work\proj-alpha"
        }))
        .unwrap();
        let win_alpha_line2 = serde_json::to_string(&json!({
            "type": "message",
            "message": {
                "role": "user",
                "content": r"Inspect C:\Users\alice\work\proj-alpha\src\main.rs for Alpha alignment"
            }
        }))
        .unwrap();
        std::fs::write(
            agent_a_win.join("chat-alpha.jsonl"),
            format!("{win_alpha_line1}\n{win_alpha_line2}\n"),
        )
        .unwrap();

        let win_other_line1 = serde_json::to_string(&json!({
            "type": "session",
            "id": "sess-win-other",
            "cwd": r"C:\Users\alice\work\secret-other"
        }))
        .unwrap();
        let win_other_line2 = serde_json::to_string(&json!({
            "type": "message",
            "message": {
                "role": "user",
                "content": "Private non-alpha note must never leak"
            }
        }))
        .unwrap();
        std::fs::write(
            agent_a_win.join("chat-other.jsonl"),
            format!("{win_other_line1}\n{win_other_line2}\n"),
        )
        .unwrap();

        let mac_local_line1 = serde_json::to_string(&json!({
            "type": "session",
            "id": "sess-mac-local",
            "cwd": mac_local_ws.to_string_lossy()
        }))
        .unwrap();
        let mac_local_line2 = serde_json::to_string(&json!({
            "type": "message",
            "message": {
                "role": "user",
                "content": "Same-machine cross-app handoff test"
            }
        }))
        .unwrap();
        std::fs::write(
            agent_a_mac.join("chat-mac-local.jsonl"),
            format!("{mac_local_line1}\n{mac_local_line2}\n"),
        )
        .unwrap();

        assert_eq!(
            client
                .post(format!("{base_win}/api/v1/sync/now"))
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .post(format!("{base_mac}/api/v1/sync/now"))
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .post(format!("{base_win}/api/v1/sync/now"))
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            client
                .post(format!("{base_mac}/api/v1/sync/now"))
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );

        let delivered_native = agent_a_mac.join("chat-alpha.jsonl");
        assert!(delivered_native.exists());
        let native_content = std::fs::read_to_string(&delivered_native).unwrap();
        let first_line: Value =
            serde_json::from_str(native_content.lines().next().expect("delivered jsonl line"))
                .unwrap();
        let expected_mac_prefix = mac_alpha_ws.to_string_lossy().to_string();
        assert_eq!(
            first_line["cwd"].as_str(),
            Some(expected_mac_prefix.as_str())
        );
        assert!(!native_content.contains(r"C:\\Users\\alice\\work\\proj-alpha"));
        assert!(!agent_a_mac.join("chat-other.jsonl").exists());

        let mac_sessions: Value = client
            .get(format!("{base_mac}/api/v1/sessions"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let mac_sess_list = mac_sessions.as_array().unwrap();
        assert!(
            mac_sess_list
                .iter()
                .any(|s| s["workspaceId"] == "proj-alpha")
        );
        assert!(
            !mac_sess_list
                .iter()
                .any(|s| s["workspaceId"] == "secret-other")
        );

        let alpha_v2_dir = mac_projects_parent.join("proj-alpha-v2");
        assert!(alpha_v2_dir.is_dir());
        let alpha_v2_handoffs = alpha_v2_dir.join(".agentloom").join("handoffs");
        assert!(alpha_v2_handoffs.is_dir());
        let alpha_v2_files: Vec<_> = std::fs::read_dir(&alpha_v2_handoffs)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(alpha_v2_files.len(), 1);
        let alpha_handoff_txt = std::fs::read_to_string(alpha_v2_files[0].path()).unwrap();
        assert!(alpha_handoff_txt.contains("agentloom_session_header"));
        assert!(alpha_handoff_txt.contains("agentloom_uhl_record"));

        let local_handoffs_dir = mac_local_handoff_dir.join(".agentloom").join("handoffs");
        assert!(local_handoffs_dir.is_dir());
        let local_handoff_files: Vec<_> = std::fs::read_dir(&local_handoffs_dir)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(local_handoff_files.len(), 1);
        let local_handoff_txt = std::fs::read_to_string(local_handoff_files[0].path()).unwrap();
        assert!(local_handoff_txt.contains("agentloom_session_header"));
        assert!(local_handoff_txt.contains("Same-machine cross-app handoff test"));

        assert_eq!(std::fs::read_dir(&agent_b_mac).unwrap().count(), 0);

        let mac_workspaces: Value = client
            .get(format!("{base_mac}/api/v1/workspaces"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let ws_items = mac_workspaces["workspaces"].as_array().unwrap();
        assert!(ws_items.iter().any(|w| w["id"] == "proj-alpha-v2"));
        assert!(ws_items.iter().any(|w| w["id"] == "local-handoff"));

        let put_res = client
            .put(format!("{base_win}/api/v1/routes/{route2_id}"))
            .json(&json!({
                "name": "Renamed Route 2",
                "source": {
                    "deviceId": win_id,
                    "adapterId": "demo-agent-a",
                    "scopeMode": "selected",
                    "includeWorkspaces": ["proj-alpha"],
                    "includeStandalone": false,
                    "includeSessions": []
                },
                "target": {
                    "deviceId": mac_id,
                    "targetKind": "adapter",
                    "targetAdapterId": "demo-agent-b",
                    "workspaceMode": "new_dir",
                    "targetWorkspacePath": mac_projects_parent.to_string_lossy(),
                    "newWorkspaceName": "proj-alpha-v2"
                },
                "direction": "one_way",
                "writeMode": "new_copy"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(put_res.status(), reqwest::StatusCode::OK);
        let put_body: Value = put_res.json().await.unwrap();
        assert_eq!(put_body["route"]["name"], "Renamed Route 2");

        let del_res = client
            .delete(format!("{base_win}/api/v1/routes/{route2_id}"))
            .send()
            .await
            .unwrap();
        assert_eq!(del_res.status(), reqwest::StatusCode::OK);
        let del_body: Value = del_res.json().await.unwrap();
        assert_eq!(del_body["deleted"], true);
        assert_eq!(del_body["routeId"], route2_id);

        assert_eq!(
            client
                .delete(format!("{base_win}/api/v1/routes/{route2_id}"))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::NOT_FOUND
        );

        let mac_routes_after: Value = client
            .get(format!("{base_mac}/api/v1/routes"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let mac_route_ids: Vec<&str> = mac_routes_after["routes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["routeId"].as_str())
            .collect();
        assert!(!mac_route_ids.contains(&route2_id.as_str()));
        assert!(mac_route_ids.contains(&route1_id.as_str()));
        assert!(mac_route_ids.contains(&route3_id.as_str()));

        srv_win.abort();
        srv_mac.abort();
    }

    #[tokio::test]
    async fn sync_interval_settings_validation_persistence_and_dynamic_wakeup() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("cadence-node");
        let cfg = DaemonConfig {
            data_dir: data_dir.clone(),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "cadence-mac".into(),
            sync_interval_secs: DEFAULT_SYNC_INTERVAL_SECS,
            enable_mdns: false,
        };
        let state = AppState::open(&cfg).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            axum::serve(listener, build_router(state, false, None))
                .await
                .unwrap();
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let initial: Value = client
            .get(format!("http://{addr}/api/v1/settings"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(initial["syncIntervalSecs"], 30);

        let updated_300: Value = client
            .put(format!("http://{addr}/api/v1/settings"))
            .json(&json!({"syncIntervalSecs": 300}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(updated_300["syncIntervalSecs"], 300);

        let updated_30: Value = client
            .put(format!("http://{addr}/api/v1/settings"))
            .json(&json!({"syncIntervalSecs": 30}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(updated_30["syncIntervalSecs"], 30);

        let invalid_high = client
            .put(format!("http://{addr}/api/v1/settings"))
            .json(&json!({"syncIntervalSecs": 99999}))
            .send()
            .await
            .unwrap();
        assert_eq!(invalid_high.status(), StatusCode::BAD_REQUEST);

        let invalid_neg = client
            .put(format!("http://{addr}/api/v1/settings"))
            .json(&json!({"syncIntervalSecs": -5}))
            .send()
            .await
            .unwrap();
        assert_eq!(invalid_neg.status(), StatusCode::BAD_REQUEST);

        let invalid_str = client
            .put(format!("http://{addr}/api/v1/settings"))
            .json(&json!({"syncIntervalSecs": "fast"}))
            .send()
            .await
            .unwrap();
        assert_eq!(invalid_str.status(), StatusCode::BAD_REQUEST);

        let after_invalid: Value = client
            .get(format!("http://{addr}/api/v1/settings"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(after_invalid["syncIntervalSecs"], 30);

        let updated_300_again: Value = client
            .put(format!("http://{addr}/api/v1/settings"))
            .json(&json!({"syncIntervalSecs": 300}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(updated_300_again["syncIntervalSecs"], 300);
        srv.abort();

        let reloaded_300 = AppState::open(&cfg).unwrap();
        assert_eq!(reloaded_300.runtime.lock().unwrap().sync_interval_secs, 300);
        let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let srv2 = tokio::spawn(async move {
            axum::serve(listener2, build_router(reloaded_300, false, None))
                .await
                .unwrap();
        });

        let updated_zero: Value = client
            .put(format!("http://{addr2}/api/v1/settings"))
            .json(&json!({"syncIntervalSecs": 0}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(updated_zero["syncIntervalSecs"], 0);
        srv2.abort();

        let reloaded_zero = AppState::open(&cfg).unwrap();
        assert_eq!(reloaded_zero.runtime.lock().unwrap().sync_interval_secs, 0);
        let sync_task = spawn_sync_loop(reloaded_zero.clone());
        let listener3 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr3 = listener3.local_addr().unwrap();
        let srv3 = tokio::spawn(async move {
            axum::serve(listener3, build_router(reloaded_zero, false, None))
                .await
                .unwrap();
        });

        let agent_dir = tmp.path().join("cadence-agent");
        std::fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        std::fs::write(
            agent_dir.join("sessions/chat.jsonl"),
            "{\"record_id\":\"cad1\",\"session_id\":\"s-cad\",\"role\":\"user\",\"message\":{\"text\":\"Dynamic cadence wakeup\"}}\n",
        )
        .unwrap();
        let yaml = "version: 1\nkind: Adapter\nid: cadence-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        let save_res = client
            .post(format!("http://{addr3}/api/v1/adapters/save"))
            .json(&json!({
                "configYaml": yaml,
                "agentDataDir": agent_dir.to_string_lossy()
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(save_res.status(), StatusCode::OK);

        tokio::time::sleep(Duration::from_millis(120)).await;
        let before_wake: Value = client
            .get(format!("http://{addr3}/api/v1/sessions"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(before_wake.as_array().unwrap().len(), 0);

        let wake_resp: Value = client
            .put(format!("http://{addr3}/api/v1/settings"))
            .json(&json!({"syncIntervalSecs": 1}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(wake_resp["syncIntervalSecs"], 1);

        let mut synced = false;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(60)).await;
            let sessions: Value = client
                .get(format!("http://{addr3}/api/v1/sessions"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if sessions.as_array().is_some_and(|arr| arr.len() == 1) {
                synced = true;
                break;
            }
        }
        assert!(synced);

        sync_task.abort();
        srv3.abort();
    }

    #[tokio::test]
    async fn adapter_add_and_delete_push_catalog_summary_and_routes_refresh_immediately() {
        let tmp = tempfile::tempdir().unwrap();
        let data_a = tmp.path().join("node-a");
        let data_b = tmp.path().join("node-b");

        let state_a = AppState::open(&DaemonConfig {
            data_dir: data_a,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-mac".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();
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

        let dev_id_a = state_a.runtime.lock().unwrap().profile.device_id.clone();
        let dev_id_b = state_b.runtime.lock().unwrap().profile.device_id.clone();
        let state_b_ref = state_b.clone();
        let mut rx_b = state_b_ref
            .runtime
            .lock()
            .unwrap()
            .engine
            .event_bus
            .subscribe();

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
        let add_peer_resp = client
            .post(format!("http://{addr_a}/api/v1/peers"))
            .json(&json!({"baseUrl": format!("http://{addr_b}")}))
            .send()
            .await
            .unwrap();
        assert_eq!(add_peer_resp.status(), StatusCode::OK);
        assert!(state_b_ref.runtime.lock().unwrap().peers.is_empty());

        let seq_before_add = state_b_ref
            .runtime
            .lock()
            .unwrap()
            .engine
            .event_bus
            .latest_seq();
        let yaml_x = "version: 1
kind: Adapter
id: demo-app-x
roots:
  agentdata: agentData
sources:
  s1:
    kind: textLog
    encoding: jsonl
    rootId: agentdata
    glob: [sessions, '*.jsonl']
    fields:
      id: /record_id
      sessionId: /session_id
      role: /role
      text: /message/text
";
        let save_x_resp = client
            .post(format!("http://{addr_a}/api/v1/adapters/save"))
            .json(&json!({"configYaml": yaml_x}))
            .send()
            .await
            .unwrap();
        assert_eq!(save_x_resp.status(), StatusCode::OK);

        let routes_b_after_add: Value = client
            .get(format!("http://{addr_b}/api/v1/routes"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let node_a_catalog_on_b = routes_b_after_add["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["deviceId"] == dev_id_a)
            .expect("node_a catalog present on node_b");
        assert!(
            node_a_catalog_on_b["apps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|app| app["adapterId"] == "demo-app-x")
        );

        let events_after_add = state_b_ref
            .runtime
            .lock()
            .unwrap()
            .engine
            .event_bus
            .events_since(seq_before_add);
        assert!(events_after_add.iter().any(|evt| {
            evt.kind == loom_core::event_bus::LoomEventKind::ConfigChanged
                && evt.reason.contains("peer catalog updated")
                && evt.reason.contains(&dev_id_a)
        }));
        let mut received_config_changed = false;
        while let Ok(evt) = rx_b.try_recv() {
            if evt.kind == loom_core::event_bus::LoomEventKind::ConfigChanged
                && evt.reason.contains("peer catalog updated")
            {
                received_config_changed = true;
            }
        }
        assert!(received_config_changed);

        let seq_before_del = state_b_ref
            .runtime
            .lock()
            .unwrap()
            .engine
            .event_bus
            .latest_seq();
        let del_x_resp: Value = client
            .delete(format!("http://{addr_a}/api/v1/adapters/demo-app-x"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(del_x_resp["deleted"], true);

        let routes_b_after_del: Value = client
            .get(format!("http://{addr_b}/api/v1/routes"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let node_a_catalog_after_del = routes_b_after_del["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["deviceId"] == dev_id_a)
            .expect("node_a catalog still present on node_b");
        assert!(
            !node_a_catalog_after_del["apps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|app| app["adapterId"] == "demo-app-x")
        );
        let events_after_del = state_b_ref
            .runtime
            .lock()
            .unwrap()
            .engine
            .event_bus
            .events_since(seq_before_del);
        assert!(events_after_del.iter().any(|evt| {
            evt.kind == loom_core::event_bus::LoomEventKind::ConfigChanged
                && evt.reason.contains("peer catalog updated")
        }));

        let yaml_y = "version: 1
kind: Adapter
id: demo-app-y
roots:
  agentdata: agentData
sources:
  s1:
    kind: textLog
    encoding: jsonl
    rootId: agentdata
    glob: [sessions, '*.jsonl']
    fields:
      id: /record_id
      sessionId: /session_id
      role: /role
      text: /message/text
";
        let save_y_resp = client
            .post(format!("http://{addr_b}/api/v1/adapters/save"))
            .json(&json!({"configYaml": yaml_y}))
            .send()
            .await
            .unwrap();
        assert_eq!(save_y_resp.status(), StatusCode::OK);

        let routes_a_before_refresh: Value = client
            .get(format!("http://{addr_a}/api/v1/routes"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let node_b_before_refresh = routes_a_before_refresh["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["deviceId"] == dev_id_b)
            .expect("node_b catalog present on node_a");
        assert!(
            !node_b_before_refresh["apps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|app| app["adapterId"] == "demo-app-y")
        );

        let routes_a_refreshed: Value = client
            .get(format!("http://{addr_a}/api/v1/routes?refresh=true"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let node_b_after_refresh = routes_a_refreshed["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["deviceId"] == dev_id_b)
            .expect("node_b catalog present on node_a after refresh");
        assert!(
            node_b_after_refresh["apps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|app| app["adapterId"] == "demo-app-y")
        );

        let del_y_resp = client
            .delete(format!("http://{addr_b}/api/v1/adapters/demo-app-y"))
            .send()
            .await
            .unwrap();
        assert_eq!(del_y_resp.status(), StatusCode::OK);

        let routes_a_refresh_num_resp = client
            .get(format!("http://{addr_a}/api/v1/routes?refresh=1"))
            .send()
            .await
            .unwrap();
        assert_eq!(routes_a_refresh_num_resp.status(), StatusCode::OK);
        let routes_a_refresh_num: Value = routes_a_refresh_num_resp.json().await.unwrap();
        let node_b_after_del_y = routes_a_refresh_num["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["deviceId"] == dev_id_b)
            .expect("node_b catalog present on node_a after refresh=1");
        assert!(
            !node_b_after_del_y["apps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|app| app["adapterId"] == "demo-app-y")
        );

        let agent_z_dir = tmp.path().join("app-z-data");
        std::fs::create_dir_all(agent_z_dir.join("sessions")).unwrap();
        std::fs::write(
            agent_z_dir.join("sessions/chat.jsonl"),
            "{\"record_id\":\"rz1\",\"session_id\":\"sz-1\",\"role\":\"user\",\"message\":{\"text\":\"captured session before delete\"}}\n",
        )
        .unwrap();
        let yaml_z = "version: 1
kind: Adapter
id: demo-app-z
roots:
  agentdata-z: agentData
sources:
  s1:
    kind: textLog
    encoding: jsonl
    rootId: agentdata-z
    glob: [sessions, '*.jsonl']
    fields:
      id: /record_id
      sessionId: /session_id
      role: /role
      text: /message/text
";
        let save_z_resp = client
            .post(format!("http://{addr_a}/api/v1/adapters/save"))
            .json(&json!({
                "configYaml": yaml_z,
                "agentDataDir": agent_z_dir.to_string_lossy(),
                "displayName": "Demo App Z"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(save_z_resp.status(), StatusCode::OK);

        let routes_a_with_z: Value = client
            .get(format!("http://{addr_a}/api/v1/routes"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let local_a_with_z = routes_a_with_z["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["deviceId"] == dev_id_a)
            .expect("local node_a catalog present");
        let app_z_local = local_a_with_z["apps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|app| app["adapterId"] == "demo-app-z")
            .expect("demo-app-z present locally");
        assert_eq!(app_z_local["sessionCount"], 1);
        assert_eq!(local_a_with_z["totalSessions"], 1);

        let routes_b_with_z: Value = client
            .get(format!("http://{addr_b}/api/v1/routes"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let remote_a_with_z = routes_b_with_z["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["deviceId"] == dev_id_a)
            .expect("remote node_a catalog present on node_b");
        let app_z_remote = remote_a_with_z["apps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|app| app["adapterId"] == "demo-app-z")
            .expect("demo-app-z pushed to node_b");
        assert_eq!(app_z_remote["sessionCount"], 1);
        assert_eq!(remote_a_with_z["totalSessions"], 1);

        let del_z_resp: Value = client
            .delete(format!("http://{addr_a}/api/v1/adapters/demo-app-z"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(del_z_resp["deleted"], true);

        let routes_a_after_del_z: Value = client
            .get(format!("http://{addr_a}/api/v1/routes"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let local_a_after_del_z = routes_a_after_del_z["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["deviceId"] == dev_id_a)
            .expect("local node_a catalog present after delete");
        assert!(
            !local_a_after_del_z["apps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|app| app["adapterId"] == "demo-app-z")
        );
        assert_eq!(local_a_after_del_z["totalSessions"], 0);

        let routes_b_after_del_z: Value = client
            .get(format!("http://{addr_b}/api/v1/routes"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let remote_a_after_del_z = routes_b_after_del_z["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["deviceId"] == dev_id_a)
            .expect("remote node_a catalog present on node_b after delete");
        assert!(
            !remote_a_after_del_z["apps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|app| app["adapterId"] == "demo-app-z")
        );
        assert_eq!(remote_a_after_del_z["totalSessions"], 0);

        let yaml_apply = "version: 1
kind: Adapter
id: demo-app-apply
roots:
  agentdata-apply: agentData
sources:
  s1:
    kind: textLog
    encoding: jsonl
    rootId: agentdata-apply
    glob: [sessions, '*.jsonl']
    fields:
      id: /record_id
      sessionId: /session_id
      role: /role
      text: /message/text
";
        let apply_resp = client
            .post(format!("http://{addr_a}/api/v1/adapters/apply"))
            .json(&json!({"configYaml": yaml_apply}))
            .send()
            .await
            .unwrap();
        assert_eq!(apply_resp.status(), StatusCode::OK);

        let routes_b_after_apply: Value = client
            .get(format!("http://{addr_b}/api/v1/routes"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let remote_a_after_apply = routes_b_after_apply["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["deviceId"] == dev_id_a)
            .expect("remote node_a catalog present on node_b after apply");
        assert!(
            remote_a_after_apply["apps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|app| app["adapterId"] == "demo-app-apply")
        );

        srv_a.abort();
        srv_b.abort();
    }

    #[tokio::test]
    async fn refresh_pull_preserves_fresher_inbound_push_and_push_targets_deduplicate_by_device_id()
    {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let tmp = tempfile::tempdir().unwrap();
        let state_a = AppState::open(&DaemonConfig {
            data_dir: tmp.path().join("node-a"),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            enable_webui: false,
            webui_dist: None,
            device_name: "alice-mac".into(),
            sync_interval_secs: 0,
            enable_mdns: false,
        })
        .unwrap();

        let pull_started = Arc::new(tokio::sync::Notify::new());
        let release_pull = Arc::new(tokio::sync::Notify::new());
        let primary_catalog_hits = Arc::new(AtomicUsize::new(0));
        let primary_policy_hits = Arc::new(AtomicUsize::new(0));
        let secondary_hits = Arc::new(AtomicUsize::new(0));

        let pull_started_srv = Arc::clone(&pull_started);
        let release_pull_srv = Arc::clone(&release_pull);
        let primary_catalog_srv = Arc::clone(&primary_catalog_hits);
        let primary_policy_srv = Arc::clone(&primary_policy_hits);
        let primary_router = Router::new()
            .route(
                "/api/v1/peer/catalog-summary",
                get(move || {
                    let pull_started = Arc::clone(&pull_started_srv);
                    let release_pull = Arc::clone(&release_pull_srv);
                    async move {
                        pull_started.notify_one();
                        release_pull.notified().await;
                        Json(json!({
                            "deviceId": "peer-race",
                            "deviceName": "peer-race",
                            "totalSessions": 0,
                            "cachedOffline": false,
                            "apps": [{
                                "adapterId": "stale-app",
                                "displayName": "Stale App",
                                "sessionCount": 0,
                                "latestUpdatedAt": "",
                                "workspaces": [],
                                "standaloneSessions": []
                            }]
                        }))
                    }
                })
                .post(move || {
                    let hits = Arc::clone(&primary_catalog_srv);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        Json(json!({"stored": true}))
                    }
                }),
            )
            .route(
                "/api/v1/peer/policies",
                post(move || {
                    let hits = Arc::clone(&primary_policy_srv);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        Json(json!({"merged": false}))
                    }
                }),
            );

        let secondary_cat_srv = Arc::clone(&secondary_hits);
        let secondary_pol_srv = Arc::clone(&secondary_hits);
        let secondary_router = Router::new()
            .route(
                "/api/v1/peer/catalog-summary",
                post(move || {
                    let hits = Arc::clone(&secondary_cat_srv);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        Json(json!({"stored": true}))
                    }
                }),
            )
            .route(
                "/api/v1/peer/policies",
                post(move || {
                    let hits = Arc::clone(&secondary_pol_srv);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        Json(json!({"merged": false}))
                    }
                }),
            );

        let primary_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let primary_addr = primary_listener.local_addr().unwrap();
        let primary_srv = tokio::spawn(async move {
            axum::serve(primary_listener, primary_router).await.unwrap();
        });

        let secondary_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let secondary_addr = secondary_listener.local_addr().unwrap();
        let secondary_srv = tokio::spawn(async move {
            axum::serve(secondary_listener, secondary_router)
                .await
                .unwrap();
        });

        let now = Utc::now();
        {
            let mut rt = state_a.runtime.lock().unwrap();
            rt.peers.push(PeerConfig {
                id: "peer-race".into(),
                name: "peer-race".into(),
                base_url: format!("http://{primary_addr}"),
                platform: "linux".into(),
                added_at: now,
            });
            rt.inbound_peers.insert(
                "peer-race".into(),
                InboundPeerSeen {
                    device_id: "peer-race".into(),
                    device_name: "peer-race".into(),
                    platform: "linux".into(),
                    version: None,
                    protocol_version: None,
                    listen_url: format!("http://{secondary_addr}"),
                    first_seen_at: now,
                    last_seen_at: now,
                    received_bundles: 0,
                    served_bundles: 0,
                },
            );
        }

        let listener_a = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_a = listener_a.local_addr().unwrap();
        let srv_a = tokio::spawn(async move {
            axum::serve(listener_a, build_router(state_a, false, None))
                .await
                .unwrap();
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let pull_client = client.clone();
        let refresh_task = tokio::spawn(async move {
            pull_client
                .get(format!("http://{addr_a}/api/v1/routes?refresh=true"))
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        });

        pull_started.notified().await;

        let push_resp = client
            .post(format!("http://{addr_a}/api/v1/peer/catalog-summary"))
            .header("x-agentloom-device-id", "peer-race")
            .header("x-agentloom-device-name", "peer-race")
            .header("x-agentloom-platform", "linux")
            .header("x-agentloom-listen-url", format!("http://{secondary_addr}"))
            .json(&json!({
                "deviceId": "peer-race",
                "deviceName": "peer-race",
                "totalSessions": 0,
                "cachedOffline": false,
                "apps": [{
                    "adapterId": "fresh-app",
                    "displayName": "Fresh App",
                    "sessionCount": 0,
                    "latestUpdatedAt": "",
                    "workspaces": [],
                    "standaloneSessions": []
                }]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(push_resp.status(), StatusCode::OK);

        release_pull.notify_one();

        let refreshed_routes = refresh_task.await.unwrap();
        let peer_catalog = refreshed_routes["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["deviceId"] == "peer-race")
            .expect("peer-race catalog present");
        let apps = peer_catalog["apps"].as_array().unwrap();
        assert!(apps.iter().any(|app| app["adapterId"] == "fresh-app"));
        assert!(!apps.iter().any(|app| app["adapterId"] == "stale-app"));

        let yaml = "version: 1
kind: Adapter
id: dedup-test-app
roots:
  agentdata-dedup: agentData
sources:
  s1:
    kind: textLog
    encoding: jsonl
    rootId: agentdata-dedup
    glob: [sessions, '*.jsonl']
    fields:
      id: /record_id
      sessionId: /session_id
      role: /role
      text: /message/text
";
        let save_resp = client
            .post(format!("http://{addr_a}/api/v1/adapters/save"))
            .json(&json!({"configYaml": yaml}))
            .send()
            .await
            .unwrap();
        assert_eq!(save_resp.status(), StatusCode::OK);
        assert_eq!(primary_catalog_hits.load(Ordering::SeqCst), 1);
        assert_eq!(primary_policy_hits.load(Ordering::SeqCst), 1);
        tokio::task::yield_now().await;
        assert_eq!(secondary_hits.load(Ordering::SeqCst), 0);

        srv_a.abort();
        primary_srv.abort();
        secondary_srv.abort();
    }
}
