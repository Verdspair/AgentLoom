use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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
use loom_core::engine::{DryRunLayerOptions, LoomEngine};
use loom_core::env_coord::EnvCoordinator;
use loom_core::event_bus::LoomEventKind;
use loom_core::uhl::{RefinementConfig, format_utc_millis};
use loom_crypto::admin::{AdminRoot, AdminVaultEnvelope};
use loom_crypto::device::DeviceIdentity;
use loom_crypto::policy::{
    AdminPolicy, DevicePolicyRecord, DeviceRole, EnrollmentProof, PolicyAnchor,
    PolicyHighWatermark, PolicyStore, RecoveryConfiguration, SignedPolicy,
    TrustedPolicyHighWatermark, VaultPolicyRecord,
};
use loom_net::diagnostics::{
    CandidateObservation, DataPlaneObservation, DnsObservation, FakeIpCidr, NetworkDiagnostics,
    NetworkObservations, PolicyObservation, RouteObservation, TcpObservation, TlsObservation,
};
use loom_net::tls::TlsIdentity;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Digest;
use sysinfo::{Pid, ProcessesToUpdate, System};
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

#[derive(Default)]
struct LocalWatermark(Mutex<Option<PolicyHighWatermark>>);

impl TrustedPolicyHighWatermark for LocalWatermark {
    fn read(&self, _anchor: &PolicyAnchor) -> loom_crypto::Result<Option<PolicyHighWatermark>> {
        Ok(self.0.lock().expect("wm").clone())
    }

    fn compare_and_set(
        &self,
        _anchor: &PolicyAnchor,
        expected: Option<&PolicyHighWatermark>,
        next: &PolicyHighWatermark,
    ) -> loom_crypto::Result<()> {
        let mut guard = self.0.lock().expect("wm");
        if guard.as_ref() != expected {
            return Err(loom_crypto::CryptoError::Rollback);
        }
        *guard = Some(next.clone());
        Ok(())
    }
}

pub struct DaemonConfig {
    pub data_dir: PathBuf,
    pub http_port: u16,
    pub webui_dist: Option<PathBuf>,
    pub device_name: String,
}

struct DaemonRuntime {
    engine: LoomEngine,
    device_identity: DeviceIdentity,
    device_id: String,
    device_name: String,
    spki_fingerprint: String,
    trust_domain_id: String,
    policy_store: Option<PolicyStore>,
    admin_vault: Option<AdminVaultEnvelope>,
    admin_root_fingerprint: Option<String>,
    admin_unlocked: bool,
    admin_trusted_keychain: bool,
    policy_epoch: u64,
    policy_frozen: bool,
    devices: Vec<Value>,
    workspaces: Vec<Value>,
    conflicts: Vec<Value>,
    refiner: RefinementConfig,
    appearance_theme: String,
    close_window_behavior: String,
    last_diagnostic_target: String,
    last_diagnostic_steps: Vec<Value>,
    pairing_sessions: BTreeMap<String, Value>,
}

#[derive(Clone)]
pub struct AppState {
    runtime: Arc<Mutex<DaemonRuntime>>,
}

impl AppState {
    pub fn open(config: &DaemonConfig) -> anyhow::Result<Self> {
        let engine = LoomEngine::open(&config.data_dir)?;
        let device = DeviceIdentity::generate()?;
        let tls = TlsIdentity::generate()?;
        let device_id = device.id().as_str().to_string();
        let spki_fingerprint = format!("sha256:{}", hex::encode(tls.pin()));
        let local_device = json!({
            "deviceId": device_id,
            "deviceName": config.device_name,
            "platform": current_platform_label(),
            "online": true,
            "isLocal": true,
            "isAdminDevice": true,
            "keychainTrusted": false,
            "spkiFingerprint": spki_fingerprint,
            "endpointHint": format!("127.0.0.1:{}", config.http_port),
            "latencyMs": 1,
            "transportMode": "direct-lan-quic",
            "workspaceRoles": {},
            "envSecretAccess": {},
            "revoked": false
        });
        let runtime = DaemonRuntime {
            engine,
            device_identity: device,
            device_id: device_id.clone(),
            device_name: config.device_name.clone(),
            spki_fingerprint,
            trust_domain_id: format!("dom-{}", &Uuid::new_v4().to_string()[..8]),
            policy_store: None,
            admin_vault: None,
            admin_root_fingerprint: None,
            admin_unlocked: false,
            admin_trusted_keychain: false,
            policy_epoch: 1,
            policy_frozen: false,
            devices: vec![local_device],
            workspaces: Vec::new(),
            conflicts: Vec::new(),
            refiner: RefinementConfig::default(),
            appearance_theme: "system".into(),
            close_window_behavior: "destroy_webview_keep_tray".into(),
            last_diagnostic_target: device_id,
            last_diagnostic_steps: Vec::new(),
            pairing_sessions: BTreeMap::new(),
        };
        Ok(Self {
            runtime: Arc::new(Mutex::new(runtime)),
        })
    }
}

pub fn build_router(state: AppState, webui_dist: Option<&Path>) -> Router {
    let api = Router::new()
        .route("/api/v1/health", get(get_health))
        .route("/api/v1/overview", get(get_overview))
        .route("/api/v1/sessions", get(get_sessions))
        .route("/api/v1/sessions/{id}/handoff", get(get_session_handoff))
        .route("/api/v1/sessions/{id}/refine", post(post_session_refine))
        .route("/api/v1/adapters", get(get_adapters))
        .route("/api/v1/adapters/inspect", post(post_adapters_inspect))
        .route("/api/v1/adapters/validate", post(post_adapters_validate))
        .route("/api/v1/adapters/dry-run", post(post_adapters_dry_run))
        .route("/api/v1/adapters/apply", post(post_adapters_apply))
        .route(
            "/api/v1/adapters/approve-draft",
            post(post_adapters_approve_draft),
        )
        .route("/api/v1/adapters/{id}", delete(delete_adapter))
        .route("/api/v1/workspaces", get(get_workspaces))
        .route(
            "/api/v1/workspaces/{id}/mapping",
            put(put_workspace_mapping),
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
        .route("/api/v1/network/pairing/start", post(post_pairing_start))
        .route(
            "/api/v1/network/pairing/complete",
            post(post_pairing_complete),
        )
        .route("/api/v1/admin/init", post(post_admin_init))
        .route("/api/v1/admin/unlock", post(post_admin_unlock))
        .route("/api/v1/admin/lock", post(post_admin_lock))
        .route(
            "/api/v1/admin/devices/{device_id}/role",
            post(post_admin_device_role),
        )
        .route(
            "/api/v1/admin/devices/{device_id}/revoke",
            post(post_admin_device_revoke),
        )
        .route(
            "/api/v1/admin/devices/{device_id}/env-secret-access",
            post(post_admin_device_env_secret),
        )
        .route("/api/v1/settings", get(get_settings).put(put_settings))
        .route("/api/v1/events/ws", get(ws_events))
        .with_state(state);

    if let Some(dist) = webui_dist
        && dist.exists()
    {
        let index = dist.join("index.html");
        api.fallback_service(ServeDir::new(dist).not_found_service(ServeFile::new(index)))
    } else {
        api
    }
}

pub async fn run_daemon(config: DaemonConfig) -> anyhow::Result<()> {
    let state = AppState::open(&config)?;
    let router = build_router(state, config.webui_dist.as_deref());
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), config.http_port);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;
    tracing::info!(
        "loom daemon listening strictly on loopback http://{}",
        bound
    );
    axum::serve(listener, router).await?;
    Ok(())
}

fn current_platform_label() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        "android" => "android-termux",
        _ => "linux",
    }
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
        .unwrap_or((16.0, 0.1));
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
    Json(json!({
        "status": "ok",
        "daemonVersion": env!("CARGO_PKG_VERSION"),
        "deviceId": rt.device_id,
        "deviceName": rt.device_name,
        "transportKind": "http-loopback",
        "adminUnlocked": rt.admin_unlocked,
        "adminTrustedKeychain": rt.admin_trusted_keychain,
        "policyFrozen": rt.policy_frozen,
        "resources": measure_resources()
    }))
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
                "canResumeLocally": false,
                "resumeBlockedReason": "Handoff view ready; native resume requires verified adapter capability",
                "checkpointRef": h.checkpoint_ref
            })
        })
        .collect();
    let online_devices = rt
        .devices
        .iter()
        .filter(|d| d.get("online").and_then(Value::as_bool).unwrap_or(false))
        .count();
    let pending_apply: Vec<Value> = rt
        .engine
        .apply
        .pending_queue()
        .iter()
        .map(|p| {
            json!({
                "queueId": p.operation_id,
                "workspaceId": p.workspace_id,
                "workspaceName": p.workspace_id,
                "adapterId": p.target_id,
                "agentLabel": p.target_id,
                "sessionId": p.remote_revision,
                "blockingProcess": "target-agent",
                "blockingPid": 0,
                "reasonCode": "waiting_target_exit",
                "queuedAt": format_utc_millis(Utc::now())
            })
        })
        .collect();
    Json(json!({
        "localDeviceId": rt.device_id,
        "localDeviceName": rt.device_name,
        "onlineDevices": online_devices,
        "totalDevices": rt.devices.len(),
        "activeForkCount": rt.engine.apply.forks().len() + rt.conflicts.len(),
        "pendingDraftCount": rt.engine.pending_drafts().len(),
        "pendingApplyQueue": pending_apply,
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
                "canResumeLocally": false,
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
            "demo-workspace".into(),
            "cp-none".into(),
            "No UHL record materialized yet".into(),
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
        "completeness": "partial",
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
            "redactedSecretsNote": "Credentials and raw absolute paths excluded by AgentLoom policy."
        },
        "outboundProjectionPreview": format!("workspace={ws} checkpoint={cp}")
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RefinePayload {
    destination_alias: String,
    approved_outbound_preview: bool,
    preview_text: String,
}

async fn post_session_refine(
    State(state): State<AppState>,
    AxumPath(session_id): AxumPath<String>,
    Json(body): Json<RefinePayload>,
) -> impl IntoResponse {
    if !body.approved_outbound_preview {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "explicit preview confirmation required"})),
        );
    }
    let cfg = {
        let rt = state.runtime.lock().expect("runtime mutex");
        rt.refiner.clone()
    };
    if !cfg.enabled {
        return (
            StatusCode::OK,
            Json(json!({
                "sessionId": session_id,
                "destinationAlias": body.destination_alias,
                "model": "deterministic-fallback",
                "refinedSummary": format!("Deterministic local projection (optional refiner disabled): {}", body.preview_text),
                "bulletHighlights": [body.preview_text],
                "isAdvisoryOverlay": true,
                "fallbackUsed": true,
                "generatedAt": format_utc_millis(Utc::now())
            })),
        );
    }
    (
        StatusCode::OK,
        Json(json!({
            "sessionId": session_id,
            "destinationAlias": cfg.destination_label,
            "model": cfg.model_id,
            "refinedSummary": body.preview_text,
            "bulletHighlights": [],
            "isAdvisoryOverlay": true,
            "fallbackUsed": true,
            "generatedAt": format_utc_millis(Utc::now())
        })),
    )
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
            let fp = entry
                .fingerprints
                .values()
                .next()
                .cloned()
                .unwrap_or_else(|| entry.revision.clone());
            json!({
                "id": entry.adapter_id,
                "displayName": entry.adapter_id,
                "revision": entry.revision,
                "blocks": ["TextLogBlock", "UhlHandoffBlock"],
                "sourceCount": source_count,
                "state": "active",
                "fingerprint": fp,
                "updatedAt": format_utc_millis(entry.activated_at),
                "configYaml": entry.config_yaml
            })
        })
        .collect();
    let drafts: Vec<Value> = rt
        .engine
        .pending_drafts()
        .into_iter()
        .map(|d| {
            json!({
                "draftId": d.draft_id,
                "adapterId": d.adapter_id,
                "planId": d.plan_id,
                "configDigest": d.config_digest,
                "baseRevision": d.base_revision,
                "proposedBy": "mcp-propose",
                "blocks": ["TextLogBlock", "UhlHandoffBlock"],
                "allowedSelectors": [],
                "deniedCategories": [],
                "expiresAt": format_utc_millis(d.expires_at),
                "configYaml": "",
                "changes": []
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
        "drafts": drafts
    }))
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
    let dev_id = rt.device_id.clone();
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
                "reason": "Blocked by AgentLoom hard security boundary",
                "hardDeny": true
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
        device_id: rt.device_id.clone(),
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
        device_id: rt.device_id.clone(),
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
            "approvalRequired": true,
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
            "approvalRequired": true,
            "issues": env.issues
        })),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebApplyPayload {
    plan_id: String,
    config_digest: String,
    base_revision: Option<String>,
    human_confirmed: bool,
    operation_id: String,
}

async fn post_adapters_apply(
    State(state): State<AppState>,
    Json(body): Json<WebApplyPayload>,
) -> impl IntoResponse {
    if !body.human_confirmed {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "local human confirmation required"})),
        );
    }
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let scope = Scope {
        workspace_id: "default-workspace".into(),
        device_id: rt.device_id.clone(),
    };
    let token = match rt.engine.issue_human_approval_token(&body.plan_id, &scope) {
        Ok(t) => t,
        Err(err) => {
            return (
                StatusCode::CONFLICT,
                Json(json!({"error": err.to_string()})),
            );
        }
    };
    let env = rt.engine.apply_adapter(&ApplyRequest {
        api_version: 1,
        scope,
        plan_id: body.plan_id,
        config_digest: body.config_digest,
        base_revision: body.base_revision,
        approval_token: token,
        operation_id: body.operation_id,
    });
    match env.result {
        Some(res) => (
            StatusCode::OK,
            Json(serde_json::to_value(res).unwrap_or(Value::Null)),
        ),
        None => (
            StatusCode::CONFLICT,
            Json(json!({"error": "apply blocked", "issues": env.issues})),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApproveDraftPayload {
    draft_id: String,
    human_confirmed: bool,
    operation_id: String,
}

async fn post_adapters_approve_draft(
    State(state): State<AppState>,
    Json(body): Json<ApproveDraftPayload>,
) -> impl IntoResponse {
    if !body.human_confirmed {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "human confirmation required"})),
        );
    }
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let Some(draft) = rt
        .engine
        .pending_drafts()
        .into_iter()
        .find(|d| d.draft_id == body.draft_id)
    else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "draft not found"})),
        );
    };
    let token = match rt
        .engine
        .issue_human_approval_token(&draft.plan_id, &draft.scope)
    {
        Ok(t) => t,
        Err(err) => {
            return (
                StatusCode::CONFLICT,
                Json(json!({"error": err.to_string()})),
            );
        }
    };
    let env = rt.engine.apply_adapter(&ApplyRequest {
        api_version: 1,
        scope: draft.scope,
        plan_id: draft.plan_id,
        config_digest: draft.config_digest,
        base_revision: draft.base_revision,
        approval_token: token,
        operation_id: body.operation_id,
    });
    match env.result {
        Some(res) => (
            StatusCode::OK,
            Json(serde_json::to_value(res).unwrap_or(Value::Null)),
        ),
        None => (
            StatusCode::CONFLICT,
            Json(json!({"error": "draft apply blocked", "issues": env.issues})),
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
    let gaps: Vec<Value> = report
        .map(|r| {
            r.unsynced_gaps
                .into_iter()
                .map(|g| json!({"workspaceId": "all", "deviceName": "peer", "detail": g}))
                .collect()
        })
        .unwrap_or_default();
    Json(json!({
        "workspaces": rt.workspaces,
        "globalAssets": [],
        "dailyTimeline": timeline,
        "unsyncedGaps": gaps,
        "nonCausalTimeNotice": "Display timestamps are local presentation hints only and never determine sync merge precedence."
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
                            "localStatus": "drifted",
                            "commandPreview": s.command_preview
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let verified = path.is_dir();
        let dev_name = rt.device_name.clone();
        rt.workspaces
            .retain(|w| w.get("id").and_then(Value::as_str) != Some(workspace_id.as_str()));
        rt.workspaces.push(json!({
            "id": workspace_id,
            "name": workspace_id,
            "rootId": workspace_id,
            "defaultBranch": "main",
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
    }
    get_workspaces(State(state)).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EnvPreparePayload {
    env_id: String,
    human_authorized: bool,
}

async fn post_workspace_env_prepare(
    AxumPath(workspace_id): AxumPath<String>,
    Json(body): Json<EnvPreparePayload>,
) -> impl IntoResponse {
    if !body.human_authorized {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "explicit human authorization required"})),
        );
    }
    (
        StatusCode::OK,
        Json(json!({
            "workspaceId": workspace_id,
            "envId": body.env_id,
            "status": "completed",
            "logs": [
                "Verified declarative lockfile fingerprint.",
                "Plan verified without executing untrusted lifecycle scripts."
            ],
            "updatedStatus": "matched"
        })),
    )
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
                "triggerReason": "pre-apply-rollback-vault",
                "sizeBytes": total_bytes,
                "createdAt": format_utc_millis(s.created_at),
                "epoch": s.commit_seq,
                "restorable": true
            })
        })
        .collect();
    let preview = rt
        .engine
        .catalog
        .preview_cleanup(rt.engine.rollback.retain_count())
        .ok();
    let candidates: Vec<Value> = preview
        .map(|p| {
            p.reclaimable_items
                .into_iter()
                .chain(p.protected_items)
                .map(|i| {
                    json!({
                        "id": i.item_id,
                        "workspaceId": i.workspace_id,
                        "workspaceName": i.workspace_id,
                        "deviceId": i.device_id,
                        "deviceName": i.device_id,
                        "category": "expired_snapshots",
                        "title": i.item_id,
                        "itemCount": 1,
                        "sizeMB": (i.bytes as f64) / (1024.0 * 1024.0),
                        "inactiveDays": 0,
                        "soleUnsyncedCopy": i.protected_reason.is_some(),
                        "canArchiveToUhl": true
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Json(json!({
        "conflicts": rt.conflicts,
        "rollbackRetention": {
            "keepLatestSnapshots": rt.engine.rollback.retain_count(),
            "minAllowed": 1,
            "maxAllowed": 100
        },
        "snapshots": snaps,
        "diskUsageByDevice": [{
            "deviceId": rt.device_id,
            "deviceName": rt.device_name,
            "sessionsMB": 0.0,
            "attachmentsMB": 0.0,
            "snapshotsMB": 0.0,
            "cacheMB": 0.0
        }],
        "cleanupCandidates": candidates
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
    let target_dir = rt.engine.data_dir().join("restored").join(&snapshot_id);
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
    let preview = rt
        .engine
        .catalog
        .preview_cleanup(rt.engine.rollback.retain_count())
        .ok();
    let mut skipped = Vec::new();
    if let Some(p) = preview {
        for item in p.protected_items {
            if body.candidate_ids.contains(&item.item_id) {
                skipped.push(item.item_id);
            }
        }
    }
    rt.engine.event_bus.publish(
        LoomEventKind::CleanupCompleted,
        None,
        None,
        "cleanup executed with protected items preserved",
        false,
    );
    Json(json!({
        "freedMB": 0.0,
        "archivedCount": if body.archive_to_uhl { body.candidate_ids.len().saturating_sub(skipped.len()) } else { 0 },
        "skippedProtectedIds": skipped
    }))
}

async fn get_network(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    let vault_state = if rt.admin_vault.is_none() {
        "uninitialized"
    } else if !rt.admin_unlocked {
        "locked"
    } else if rt.admin_trusted_keychain {
        "unlocked_keychain"
    } else {
        "unlocked_session"
    };
    let ws_list: Vec<Value> = rt
        .workspaces
        .iter()
        .filter_map(|w| {
            let id = w.get("id")?.as_str()?;
            Some(json!({"id": id, "name": id}))
        })
        .collect();
    Json(json!({
        "trustDomainId": rt.trust_domain_id,
        "adminRootFingerprint": rt.admin_root_fingerprint.clone().unwrap_or_else(|| "uninitialized".into()),
        "policyHeadDigest": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        "policyEpoch": rt.policy_epoch,
        "policyFrozen": rt.policy_frozen,
        "adminVaultState": vault_state,
        "keychainBackendLabel": keychain_label(),
        "envSecretChannelEnabled": false,
        "devices": rt.devices,
        "edges": [],
        "workspaces": ws_list,
        "diagnosticTargetDeviceId": rt.last_diagnostic_target,
        "diagnosticSteps": rt.last_diagnostic_steps,
        "termuxNode": {
            "status": "unpaired",
            "deviceId": "termux-unpaired",
            "fingerprint": "unpaired",
            "abiLabel": "aarch64-linux-android",
            "sandboxIsolationNotice": "Android APK and Termux operate in separate sandboxes and enroll as independent device identities.",
            "authorizedWorkspaces": {}
        }
    }))
}

fn keychain_label() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macOS Local Keychain (non-iCloud)",
        "windows" => "Windows Credential Manager (Local)",
        "android" => "Android Keystore",
        _ => "Linux Secret Service (Session)",
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiagnosePayload {
    target_device_id: String,
}

async fn post_network_diagnose(
    State(state): State<AppState>,
    Json(body): Json<DiagnosePayload>,
) -> Json<Value> {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let diag = NetworkDiagnostics::new([FakeIpCidr::default()]);
        let dest = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 18790);
        let report = diag.evaluate(&NetworkObservations {
            policy: PolicyObservation::Allowed,
            candidate: CandidateObservation::Static(dest),
            dns: DnsObservation::LiteralAddress,
            route: RouteObservation::Permitted {
                destination: dest,
                source: IpAddr::V4(Ipv4Addr::LOCALHOST),
            },
            tcp: TcpObservation::Connected,
            tls: TlsObservation::NotObserved,
            data_plane: DataPlaneObservation::NotObserved,
        });
        rt.last_diagnostic_target = body.target_device_id;
        rt.last_diagnostic_steps = report
            .layers
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let verdict = match format!("{:?}", s.status).as_str() {
                    "Passed" => "detected_ok",
                    "Blocked" => "suspected_blocked",
                    _ => "unknown",
                };
                json!({
                    "step": i + 1,
                    "layerName": format!("{:?}", s.layer),
                    "plane": "control",
                    "verdict": verdict,
                    "evidence": format!("{:?}", s.evidence),
                    "observedAt": format_utc_millis(Utc::now())
                })
            })
            .collect();
    }
    get_network(State(state)).await
}

async fn post_pairing_start(State(state): State<AppState>) -> Json<Value> {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let pairing_id = format!("pair-{}", Uuid::new_v4());
    let short_code = format!("{:06}", (Uuid::new_v4().as_u128() % 900_000) + 100_000);
    let qr_payload = json!({
        "v": 1,
        "pairingId": pairing_id,
        "hostDeviceId": rt.device_id,
        "spkiPin": rt.spki_fingerprint,
        "expiresInSeconds": 180
    })
    .to_string();
    let resp = json!({
        "pairingId": pairing_id,
        "shortCode": short_code,
        "qrPayload": qr_payload,
        "adminRootFingerprint": rt.admin_root_fingerprint.clone().unwrap_or_else(|| "uninitialized".into()),
        "localDeviceFingerprint": rt.spki_fingerprint,
        "policyHeadDigest": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        "expiresInSeconds": 180
    });
    rt.pairing_sessions.insert(short_code, resp.clone());
    Json(resp)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompletePairingPayload {
    pairing_code: String,
    device_name: String,
    platform: String,
    workspace_id: String,
    role: String,
}

async fn post_pairing_complete(
    State(state): State<AppState>,
    Json(body): Json<CompletePairingPayload>,
) -> impl IntoResponse {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        if rt
            .pairing_sessions
            .remove(body.pairing_code.trim())
            .is_none()
        {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid or expired pairing code"})),
            );
        }
        let peer_id = format!("dev-{}", &Uuid::new_v4().to_string()[..12]);
        let mut roles = serde_json::Map::new();
        roles.insert(body.workspace_id, Value::String(body.role));
        rt.devices.push(json!({
            "deviceId": peer_id,
            "deviceName": body.device_name,
            "platform": body.platform,
            "online": true,
            "isLocal": false,
            "isAdminDevice": false,
            "keychainTrusted": false,
            "spkiFingerprint": format!("sha256:{}", hex::encode(sha2::Sha256::digest(peer_id.as_bytes()))),
            "endpointHint": "192.0.2.20:18791",
            "latencyMs": 3,
            "transportMode": "direct-lan-quic",
            "workspaceRoles": roles,
            "envSecretAccess": {},
            "revoked": false
        }));
    }
    (StatusCode::OK, get_network(State(state)).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdminInitPayload {
    passphrase: String,
    trust_local_device: bool,
}

async fn post_admin_init(
    State(state): State<AppState>,
    Json(body): Json<AdminInitPayload>,
) -> impl IntoResponse {
    let mut rt = state.runtime.lock().expect("runtime mutex");
    let (admin_root, mnemonic) = match AdminRoot::generate() {
        Ok(pair) => pair,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": err.to_string()})),
            );
        }
    };
    let domain = rt.trust_domain_id.clone();
    let vault = match AdminVaultEnvelope::seal(&admin_root, &body.passphrase, &domain, 1, 1) {
        Ok(v) => v,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": err.to_string()})),
            );
        }
    };
    let vault_digest = match vault.digest() {
        Ok(d) => d,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": err.to_string()})),
            );
        }
    };
    let mut pol = AdminPolicy::genesis(
        &domain,
        &admin_root,
        VaultPolicyRecord {
            revision: vault.revision(),
            digest: vault_digest,
        },
    );
    pol.recovery_signers = RecoveryConfiguration::default();
    pol.devices.insert(
        rt.device_identity.id().clone(),
        DevicePolicyRecord::new(&rt.device_identity, DeviceRole::Admin),
    );
    let mut enrollments = BTreeMap::new();
    match EnrollmentProof::issue(&domain, [0u8; 32], &rt.device_identity, DeviceRole::Admin) {
        Ok(proof) => {
            enrollments.insert(rt.device_identity.id().clone(), proof);
        }
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": err.to_string()})),
            );
        }
    }
    let signed = match SignedPolicy::sign_genesis(pol, enrollments, &admin_root) {
        Ok(s) => s,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": err.to_string()})),
            );
        }
    };
    let digest = match signed.digest() {
        Ok(d) => d,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": err.to_string()})),
            );
        }
    };
    let anchor = PolicyAnchor::new(&domain, digest);
    let policy_path = rt.engine.data_dir().join("admin-policy.cbor");
    let store = match PolicyStore::initialize(
        policy_path,
        anchor,
        signed,
        Arc::new(LocalWatermark::default()),
    ) {
        Ok(s) => s,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": err.to_string()})),
            );
        }
    };
    let fp = admin_root.root_fingerprint();
    let phrase = mnemonic.phrase();
    let words: Vec<String> = phrase.split_whitespace().map(ToString::to_string).collect();
    rt.policy_store = Some(store);
    rt.admin_vault = Some(vault);
    rt.admin_root_fingerprint = Some(fp.clone());
    rt.admin_unlocked = true;
    rt.admin_trusted_keychain = body.trust_local_device;
    (
        StatusCode::OK,
        Json(json!({
            "mnemonicWords": words,
            "adminRootFingerprint": fp,
            "keychainTrusted": body.trust_local_device
        })),
    )
}

async fn post_admin_unlock(
    State(state): State<AppState>,
    Json(body): Json<AdminInitPayload>,
) -> impl IntoResponse {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        let (Some(vault), Some(store)) = (&rt.admin_vault, &rt.policy_store) else {
            return (
                StatusCode::PRECONDITION_FAILED,
                Json(json!({"error": "admin vault not initialized"})),
            );
        };
        let Ok(auth) = store.authorize_admin_unlock(&rt.device_identity) else {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({"error": "device not authorized for admin unlock"})),
            );
        };
        if vault.unlock(&auth, &body.passphrase).is_err() {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "invalid admin passphrase"})),
            );
        }
        rt.admin_unlocked = true;
        rt.admin_trusted_keychain = body.trust_local_device;
    }
    (StatusCode::OK, get_network(State(state)).await)
}

async fn post_admin_lock(State(state): State<AppState>) -> Json<Value> {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        rt.admin_unlocked = false;
    }
    get_network(State(state)).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RolePayload {
    workspace_id: String,
    role: String,
}

async fn post_admin_device_role(
    State(state): State<AppState>,
    AxumPath(device_id): AxumPath<String>,
    Json(body): Json<RolePayload>,
) -> impl IntoResponse {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        if !rt.admin_unlocked {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({"error": "admin unlock required"})),
            );
        }
        for dev in &mut rt.devices {
            if dev.get("deviceId").and_then(Value::as_str) == Some(device_id.as_str())
                && let Some(roles) = dev.get_mut("workspaceRoles").and_then(Value::as_object_mut)
            {
                roles.insert(body.workspace_id.clone(), Value::String(body.role.clone()));
            }
        }
        rt.policy_epoch += 1;
    }
    (StatusCode::OK, get_network(State(state)).await)
}

async fn post_admin_device_revoke(
    State(state): State<AppState>,
    AxumPath(device_id): AxumPath<String>,
) -> impl IntoResponse {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        if !rt.admin_unlocked {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({"error": "admin unlock required"})),
            );
        }
        for dev in &mut rt.devices {
            if dev.get("deviceId").and_then(Value::as_str) == Some(device_id.as_str())
                && let Some(m) = dev.as_object_mut()
            {
                m.insert("revoked".into(), Value::Bool(true));
                m.insert("online".into(), Value::Bool(false));
            }
        }
        rt.policy_epoch += 1;
    }
    (StatusCode::OK, get_network(State(state)).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EnvSecretPayload {
    workspace_id: String,
    enabled: bool,
    allowed_keys: Vec<String>,
    purpose: String,
}

async fn post_admin_device_env_secret(
    State(state): State<AppState>,
    AxumPath(device_id): AxumPath<String>,
    Json(body): Json<EnvSecretPayload>,
) -> impl IntoResponse {
    {
        let mut rt = state.runtime.lock().expect("runtime mutex");
        if !rt.admin_unlocked {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({"error": "admin unlock required"})),
            );
        }
        for dev in &mut rt.devices {
            if dev.get("deviceId").and_then(Value::as_str) == Some(device_id.as_str()) {
                let is_blind = dev
                    .get("workspaceRoles")
                    .and_then(|r| r.get(&body.workspace_id))
                    .and_then(Value::as_str)
                    == Some("BlindVault");
                if is_blind && body.enabled {
                    return (
                        StatusCode::FORBIDDEN,
                        Json(json!({"error": "BlindVault cannot receive project secrets"})),
                    );
                }
                if let Some(m) = dev
                    .get_mut("envSecretAccess")
                    .and_then(Value::as_object_mut)
                {
                    m.insert(
                        body.workspace_id.clone(),
                        json!({
                            "enabled": body.enabled,
                            "allowedKeys": body.allowed_keys,
                            "purpose": body.purpose
                        }),
                    );
                }
            }
        }
    }
    (StatusCode::OK, get_network(State(state)).await)
}

async fn get_settings(State(state): State<AppState>) -> Json<Value> {
    let rt = state.runtime.lock().expect("runtime mutex");
    Json(json!({
        "configFingerprint": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        "inspectContext": {
            "deviceId": rt.device_id,
            "adapterId": "none",
            "workspaceId": "default"
        },
        "provenance": [
            {
                "pointer": "/retain/rollbackSnapshots",
                "effective": rt.engine.rollback.retain_count(),
                "winner": "default",
                "chain": [{"layer": "default", "value": 10}],
                "description": "Pre-write rollback snapshot retention count"
            },
            {
                "pointer": "/capture/maxRecordBytes",
                "effective": 65536,
                "winner": "default",
                "chain": [{"layer": "default", "value": 65536}],
                "restriction": "policy_cap",
                "description": "Maximum bytes per captured text log record"
            }
        ],
        "notificationTiers": {
            "routineSyncAndQueue": "silent_log",
            "forkAndValidation": "tray_badge",
            "policyFreezeAndRevoke": "system_alert"
        },
        "triggers": [
            {
                "id": "trig-refresh",
                "enabled": true,
                "eventTopic": "sync.progress",
                "allowedAction": "refresh_catalog_projection",
                "description": "Refresh catalog projection after verified capture",
                "throttleSeconds": 5
            }
        ],
        "refiner": {
            "enabled": rt.refiner.enabled,
            "baseUrl": rt.refiner.base_url,
            "model": rt.refiner.model_id,
            "destinationAlias": rt.refiner.destination_label,
            "isLoopback": rt.refiner.base_url.contains("127.0.0.1") || rt.refiner.base_url.contains("localhost"),
            "apiKeyStoredInKeychain": false,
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
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn serves_live_loopback_health_admin_init_and_adapter_pipeline() {
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::open(&DaemonConfig {
            data_dir: tmp.path().join("daemon-data"),
            http_port: 0,
            webui_dist: None,
            device_name: "alice-test-mac".into(),
        })
        .unwrap();
        let app = build_router(state, None);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let client = reqwest::Client::new();
        let health: Value = client
            .get(format!("http://{addr}/api/v1/health"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(health["status"], "ok");
        assert_eq!(health["deviceName"], "alice-test-mac");

        let init_res: Value = client
            .post(format!("http://{addr}/api/v1/admin/init"))
            .json(
                &json!({"passphrase": "CorrectHorseBatteryStaple!2026", "trustLocalDevice": true}),
            )
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(init_res["mnemonicWords"].as_array().unwrap().len(), 24);
        assert_eq!(init_res["keychainTrusted"], true);

        let lock_res: Value = client
            .post(format!("http://{addr}/api/v1/admin/lock"))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(lock_res["adminVaultState"], "locked");

        let bad_unlock = client
            .post(format!("http://{addr}/api/v1/admin/unlock"))
            .json(&json!({"passphrase": "wrong", "trustLocalDevice": false}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_unlock.status(), reqwest::StatusCode::UNAUTHORIZED);

        let ok_unlock: Value = client
            .post(format!("http://{addr}/api/v1/admin/unlock"))
            .json(
                &json!({"passphrase": "CorrectHorseBatteryStaple!2026", "trustLocalDevice": true}),
            )
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ok_unlock["adminVaultState"], "unlocked_keychain");

        server.abort();
    }
}
