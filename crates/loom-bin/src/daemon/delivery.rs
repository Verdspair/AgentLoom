use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use loom_adapter::{RootBinding, RootKind, parse_adapter_yaml};
use loom_core::apply::{ApplyOutcome, WriteBarrierStatus};
use loom_core::env_coord::EnvCoordinator;
use loom_core::materialize::{
    MaterializeOverwriteMode, MaterializeRequest, NativeMaterializeRequest, PathRewriteRule,
    build_deterministic_consolidated_markdown, materialize_native_session_jsonl,
    materialize_session_jsonl, rewrite_workspace_paths,
};
use loom_core::pipeline::{
    MaterializedLedgerEntry, RawSessionPayload, SyncBundle, SyncPipeline, load_materialized_ledger,
    record_materialized_entry, save_materialized_ledger,
};
use loom_core::policy::{
    AiConsolidateMode, DeliveryMode, MeshPolicyStore, MissingWorkspaceAction, OverwriteStrategy,
    PairSyncPolicy, ResolvedRouteDelivery, RouteDirection, RouteTargetKind, SyncRoute,
    WorkspaceTargetMode, is_standalone_workspace_id,
};
use loom_core::session_meta::{
    detect_git_origin_fingerprint, sanitize_workspace_slug, workspace_name_from_path,
};
use loom_core::store::{AuthorityStore, sha256_prefixed};
use loom_core::uhl::format_utc_millis;
use serde_json::{Value, json};

use super::DaemonRuntime;
use super::consolidate::{
    collect_workspace_context_entries, sanitize_markdown_filename, write_markdown_with_snapshot,
};
use crate::state_io::{current_platform_label, normalize_user_path, write_json_atomic};

const PENDING_TARGET_PREFIX: &str = "pending://";
const ACTIVE_WRITE_WINDOW_SECS: u64 = 3;

#[derive(Debug, Clone)]
pub(super) struct SessionBundleMeta {
    pub has_raw_native: bool,
    pub source_workspace_path: Option<String>,
    pub repo_fingerprint: Option<String>,
    pub relative_filename: String,
    pub published_at: DateTime<Utc>,
    pub turn_count: usize,
}

#[derive(Debug, Clone, Default)]
pub(super) struct WorkspaceBundleMeta {
    pub workspace_id: String,
    pub workspace_name: String,
    pub repo_fingerprint: Option<String>,
    pub origin_devices: BTreeSet<String>,
    pub latest_published_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct BundleMetadataIndex {
    pub by_adapter_session: BTreeMap<(String, String), SessionBundleMeta>,
    pub by_device_adapter_session: BTreeMap<(String, String, String), SessionBundleMeta>,
    pub by_record_id: BTreeMap<String, String>,
    pub by_workspace: BTreeMap<String, WorkspaceBundleMeta>,
    pub devices_by_session: BTreeMap<(String, String), BTreeSet<String>>,
    pub devices_by_workspace: BTreeMap<String, BTreeSet<String>>,
}

pub(super) fn resolve_device_display_name(rt: &DaemonRuntime, device_id: &str) -> String {
    if rt.profile.device_id == device_id {
        return rt.profile.device_name.clone();
    }
    if let Some(peer) = rt.peers.iter().find(|p| p.id == device_id) {
        return peer.name.clone();
    }
    if let Some(inbound) = rt.inbound_peers.get(device_id) {
        return inbound.device_name.clone();
    }
    device_id.to_string()
}

pub(super) fn resolve_adapter_display_name(rt: &DaemonRuntime, adapter_id: &str) -> String {
    if let Some(name) = rt
        .engine
        .adapter_scope(adapter_id)
        .and_then(|s| s.display_name.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return name.to_string();
    }
    for synced in rt.engine.mesh_policies().adapter_scopes.values() {
        if synced.scope.adapter_id == adapter_id
            && let Some(name) = synced
                .scope
                .display_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            return name.to_string();
        }
    }
    adapter_id.to_string()
}

pub(super) fn adapter_local_dir(rt: &DaemonRuntime, adapter_id: &str) -> Option<PathBuf> {
    let entry = rt.engine.active_adapters().get(adapter_id)?;
    let parsed = parse_adapter_yaml(&entry.config_yaml).ok();
    parsed
        .as_ref()
        .and_then(|p| {
            p.document
                .roots
                .iter()
                .filter(|(_, kind)| **kind == RootKind::AgentData)
                .find_map(|(root_id, _)| rt.engine.root_binding(root_id))
                .or_else(|| {
                    p.document
                        .roots
                        .keys()
                        .find_map(|root_id| rt.engine.root_binding(root_id))
                })
        })
        .or_else(|| rt.engine.root_binding("agentdata"))
        .map(|b| b.local_directory.clone())
}

pub(super) fn resolve_target_adapter_dir(
    rt: &DaemonRuntime,
    source_adapter_id: &str,
    adapter_target_map: &BTreeMap<String, String>,
) -> Option<(String, PathBuf)> {
    if let Some(mapped) = adapter_target_map.get(source_adapter_id) {
        let trimmed = mapped.trim();
        if !trimmed.is_empty()
            && let Some(dir) = adapter_local_dir(rt, trimmed)
        {
            return Some((trimmed.to_string(), dir));
        }
    }

    if let Some(dir) = adapter_local_dir(rt, source_adapter_id) {
        return Some((source_adapter_id.to_string(), dir));
    }

    let mut source_names: BTreeSet<String> = BTreeSet::new();
    let src_lower = source_adapter_id.trim().to_ascii_lowercase();
    if !src_lower.is_empty() {
        source_names.insert(src_lower);
    }
    if let Some(name) = rt
        .engine
        .adapter_scope(source_adapter_id)
        .and_then(|s| s.display_name.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        source_names.insert(name.to_ascii_lowercase());
    }
    for synced in rt.engine.mesh_policies().adapter_scopes.values() {
        if synced.scope.adapter_id == source_adapter_id
            && let Some(name) = synced
                .scope
                .display_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            source_names.insert(name.to_ascii_lowercase());
        }
    }

    for local_id in rt.engine.active_adapters().keys() {
        let id_matches = source_names.contains(&local_id.trim().to_ascii_lowercase());
        let name_matches = rt
            .engine
            .adapter_scope(local_id)
            .and_then(|s| s.display_name.as_deref())
            .or_else(|| {
                rt.engine
                    .mesh_policies()
                    .adapter_scope_for(&rt.profile.device_id, local_id)
                    .and_then(|s| s.display_name.as_deref())
            })
            .map(|n| source_names.contains(&n.trim().to_ascii_lowercase()))
            .unwrap_or(false);
        if (id_matches || name_matches)
            && let Some(dir) = adapter_local_dir(rt, local_id)
        {
            return Some((local_id.clone(), dir));
        }
    }

    None
}

pub(super) fn resolve_local_workspace_dir(
    rt: &DaemonRuntime,
    workspace_id: &str,
) -> Option<PathBuf> {
    for ws in &rt.workspaces {
        if ws.get("id").and_then(Value::as_str) != Some(workspace_id) {
            continue;
        }
        if let Some(mappings) = ws.get("mappings").and_then(Value::as_array) {
            for m in mappings {
                if m.get("deviceId").and_then(Value::as_str) == Some(rt.profile.device_id.as_str())
                    && let Some(root) = m.get("physicalRoot").and_then(Value::as_str)
                    && !root.trim().is_empty()
                {
                    return Some(normalize_user_path(root));
                }
            }
        }
    }
    rt.engine
        .root_binding(workspace_id)
        .map(|b| b.local_directory.clone())
}

pub(super) fn validate_new_workspace_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains(':')
        || trimmed.contains('\0')
    {
        return Err(
            "newWorkspaceName must be a single directory name without path separators or '..'"
                .to_string(),
        );
    }
    let mut comps = Path::new(trimmed).components();
    if !matches!(
        (comps.next(), comps.next()),
        (Some(Component::Normal(_)), None)
    ) {
        return Err("newWorkspaceName must be a single valid directory name".to_string());
    }
    Ok(trimmed.to_string())
}

pub(super) fn resolve_new_dir_path(parent_raw: &str, clean_name: &str) -> PathBuf {
    let base = normalize_user_path(parent_raw);
    if base.file_name().and_then(|s| s.to_str()) == Some(clean_name) && base.is_dir() {
        base
    } else {
        base.join(clean_name)
    }
}

pub(super) fn register_local_workspace_mapping(
    rt: &mut DaemonRuntime,
    workspace_id: &str,
    workspace_name: &str,
    dir: &Path,
) {
    let local_device_id = rt.profile.device_id.clone();
    rt.engine.bind_root(
        workspace_id,
        RootBinding {
            kind: RootKind::Workspace,
            local_directory: dir.to_path_buf(),
        },
    );
    let existing_ws = rt
        .workspaces
        .iter()
        .find(|w| w.get("id").and_then(Value::as_str) == Some(workspace_id))
        .cloned();
    let preserved_name = existing_ws
        .as_ref()
        .and_then(|w| w.get("name").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            let trimmed = workspace_name.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        })
        .unwrap_or_else(|| workspace_id.to_string());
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
    mappings
        .retain(|m| m.get("deviceId").and_then(Value::as_str) != Some(local_device_id.as_str()));
    let verified = dir.is_dir();
    let dev_name = resolve_device_display_name(rt, &local_device_id);
    mappings.push(json!({
        "deviceId": local_device_id,
        "deviceName": dev_name,
        "platform": current_platform_label(),
        "physicalRoot": dir.to_string_lossy().to_string(),
        "verified": verified
    }));
    let env_items = EnvCoordinator::fingerprint_workspace(workspace_id, dir)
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
    let sync_mode = rt
        .workspace_modes
        .get(workspace_id)
        .copied()
        .unwrap_or_default();
    let repo_fp = if verified {
        detect_git_origin_fingerprint(dir)
    } else {
        None
    }
    .or_else(|| {
        existing_ws
            .as_ref()
            .and_then(|w| w.get("repoFingerprint").and_then(Value::as_str))
            .map(ToString::to_string)
    });
    rt.workspaces
        .retain(|w| w.get("id").and_then(Value::as_str) != Some(workspace_id));
    rt.workspaces.push(json!({
        "id": workspace_id,
        "name": preserved_name,
        "rootId": workspace_id,
        "defaultBranch": preserved_branch,
        "syncMode": sync_mode,
        "repoFingerprint": repo_fp,
        "missingLocalMapping": false,
        "mappings": mappings,
        "environments": env_items,
        "lastCheckpointAt": format_utc_millis(Utc::now())
    }));
    let _ = write_json_atomic(
        &rt.engine.data_dir().join("workspaces.json"),
        &rt.workspaces,
    );
}

pub(super) fn is_pending_target_path(path: &str) -> bool {
    path.starts_with(PENDING_TARGET_PREFIX)
}

fn pending_target_path(
    status: &str,
    adapter_id: &str,
    workspace_id: &str,
    session_ref: &str,
) -> String {
    format!("{PENDING_TARGET_PREFIX}{status}/{adapter_id}/{workspace_id}/{session_ref}")
}

fn clear_pending_ledger_where<F>(data_dir: &Path, mut should_clear: F)
where
    F: FnMut(&MaterializedLedgerEntry) -> bool,
{
    let Ok(mut entries) = load_materialized_ledger(data_dir) else {
        return;
    };
    let before = entries.len();
    entries.retain(|e| !(is_pending_target_path(&e.target_path) && should_clear(e)));
    if entries.len() != before {
        let _ = save_materialized_ledger(data_dir, &entries);
    }
}

pub(super) fn clear_pending_ledger_entries(data_dir: &Path, adapter_id: &str, session_ref: &str) {
    clear_pending_ledger_where(data_dir, |e| {
        e.adapter_id == adapter_id && e.session_ref == session_ref
    });
}

pub(super) fn clear_pending_workspace_ai_review(data_dir: &Path, workspace_id: &str) {
    clear_pending_ledger_where(data_dir, |e| {
        e.workspace_id == workspace_id && e.delivery_status == "waiting_ai_review"
    });
}

pub(super) fn record_pending_status(
    data_dir: &Path,
    status: &str,
    adapter_id: &str,
    workspace_id: &str,
    session_ref: &str,
    origin_device: &str,
    content_digest: &str,
) {
    clear_pending_ledger_entries(data_dir, adapter_id, session_ref);
    let _ = record_materialized_entry(
        data_dir,
        MaterializedLedgerEntry {
            target_path: pending_target_path(status, adapter_id, workspace_id, session_ref),
            session_ref: session_ref.to_string(),
            origin_device: origin_device.to_string(),
            adapter_id: adapter_id.to_string(),
            workspace_id: workspace_id.to_string(),
            content_digest: content_digest.to_string(),
            file_bytes: 0,
            format: "native_jsonl".to_string(),
            delivery_status: status.to_string(),
            written_at: format_utc_millis(Utc::now()),
        },
    );
}

pub(super) fn check_write_barrier(data_dir: &Path, target_file: &Path) -> WriteBarrierStatus {
    let Ok(meta) = fs::metadata(target_file) else {
        return WriteBarrierStatus::VerifiedStopped;
    };
    let Ok(modified) = meta.modified() else {
        return WriteBarrierStatus::VerifiedStopped;
    };
    let Ok(elapsed) = SystemTime::now().duration_since(modified) else {
        return WriteBarrierStatus::VerifiedStopped;
    };
    if elapsed < Duration::from_secs(ACTIVE_WRITE_WINDOW_SECS) {
        let ledger = load_materialized_ledger(data_dir).unwrap_or_default();
        let is_our_write = ledger.iter().any(|e| {
            !is_pending_target_path(&e.target_path)
                && Path::new(&e.target_path) == target_file
                && e.file_bytes == meta.len()
        });
        if !is_our_write {
            return WriteBarrierStatus::TargetRunning { pids: Vec::new() };
        }
    }
    WriteBarrierStatus::VerifiedStopped
}

pub(super) fn build_workspace_path_rewrites(
    source_ws_path: Option<&str>,
    local_ws_dir: Option<&Path>,
) -> Vec<PathRewriteRule> {
    let mut rules = Vec::new();
    if let (Some(src), Some(local)) = (source_ws_path, local_ws_dir) {
        let from = src.trim();
        let to = local.to_string_lossy().to_string();
        if !from.is_empty() && !to.trim().is_empty() && from != to {
            rules.push(PathRewriteRule {
                from_prefix: from.to_string(),
                to_prefix: to,
            });
        }
    }
    rules
}

pub(super) fn persist_snapshot_target(
    rt: &mut DaemonRuntime,
    snapshot_id: Option<&str>,
    target_dir: &Path,
) {
    if let Some(snap_id) = snapshot_id {
        rt.snapshot_targets
            .insert(snap_id.to_string(), target_dir.to_path_buf());
        let _ = write_json_atomic(
            &rt.engine.data_dir().join("snapshot-targets.json"),
            &rt.snapshot_targets,
        );
    }
}

pub(super) fn find_uhl_record_id_for_session(bundle: &SyncBundle, session_ref: &str) -> String {
    for rec in &bundle.uhl_batch.records {
        if rec.get("sessionRef").and_then(Value::as_str) == Some(session_ref)
            && let Some(id) = rec.get("id").and_then(Value::as_str)
            && !id.trim().is_empty()
        {
            return id.to_string();
        }
    }
    bundle.checkpoint_ref.clone()
}

fn rewrite_json_for_digest(val: &Value, rules: &[PathRewriteRule]) -> Value {
    match val {
        Value::String(s) => Value::String(rewrite_workspace_paths(s, rules).0),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| rewrite_json_for_digest(item, rules))
                .collect(),
        ),
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), rewrite_json_for_digest(v, rules));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn compute_rewritten_native_digest(raw_jsonl: &str, rules: &[PathRewriteRule]) -> String {
    let mut out_lines = Vec::new();
    for line in raw_jsonl.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(trimmed) {
            Ok(val) => {
                let rewritten = rewrite_json_for_digest(&val, rules);
                if let Ok(s) = serde_json::to_string(&rewritten) {
                    out_lines.push(s);
                }
            }
            Err(_) => {
                out_lines.push(rewrite_workspace_paths(trimmed, rules).0);
            }
        }
    }
    if out_lines.is_empty() {
        return String::new();
    }
    let payload = format!("{}\n", out_lines.join("\n"));
    sha256_prefixed(payload.as_bytes())
}

fn is_native_already_delivered_in_dir(
    ledger: &[MaterializedLedgerEntry],
    origin_device: &str,
    adapter_id: &str,
    session_ref: &str,
    raw_digest: &str,
    rewritten_digest: &str,
    target_dir: &Path,
) -> bool {
    ledger.iter().any(|e| {
        !is_pending_target_path(&e.target_path)
            && e.delivery_status == "written_native"
            && e.origin_device == origin_device
            && e.adapter_id == adapter_id
            && e.session_ref == session_ref
            && Path::new(&e.target_path).starts_with(target_dir)
            && (e.content_digest == raw_digest
                || (!rewritten_digest.is_empty() && e.content_digest == rewritten_digest))
            && Path::new(&e.target_path).exists()
    })
}

fn is_handoff_already_delivered(
    ledger: &[MaterializedLedgerEntry],
    origin_device: &str,
    adapter_id: &str,
    session_ref: &str,
    target_path: &Path,
    expected_digest: &str,
    published_at_str: &str,
) -> bool {
    ledger.iter().any(|e| {
        !is_pending_target_path(&e.target_path)
            && e.delivery_status == "written_handoff"
            && e.origin_device == origin_device
            && e.adapter_id == adapter_id
            && e.session_ref == session_ref
            && Path::new(&e.target_path) == target_path
            && target_path.exists()
            && ((!expected_digest.is_empty() && e.content_digest == expected_digest)
                || e.written_at.as_str() >= published_at_str)
    })
}

fn uhl_record_refs(bundle: &SyncBundle) -> Vec<(String, String, String)> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for rec in &bundle.uhl_batch.records {
        let rec_id = rec
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&bundle.checkpoint_ref)
            .to_string();
        let sref = rec
            .get("sessionRef")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&rec_id)
            .to_string();
        if !seen.insert(sref.clone()) {
            continue;
        }
        let digest = serde_json::to_vec(rec)
            .map(|b| sha256_prefixed(&b))
            .unwrap_or_default();
        out.push((rec_id, sref, digest));
    }
    out
}

fn bundle_session_refs(bundle: &SyncBundle) -> Vec<(String, String, String)> {
    if !bundle.raw_sessions.is_empty() {
        return bundle
            .raw_sessions
            .iter()
            .map(|r| {
                (
                    r.workspace_id.clone(),
                    r.session_ref.clone(),
                    r.content_digest.clone(),
                )
            })
            .collect();
    }
    uhl_record_refs(bundle)
        .into_iter()
        .map(|(_, sref, digest)| (bundle.workspace_id.clone(), sref, digest))
        .collect()
}

struct ConsolidatedHandoffTarget<'a> {
    target_adapter_id: &'a str,
    target_workspace_id: &'a str,
    target_ws_dir: Option<&'a Path>,
    is_standalone_target: bool,
    use_adapter_subdir: bool,
    missing_workspace_action: MissingWorkspaceAction,
}

fn deliver_auto_consolidated_handoff_to_target(
    rt: &mut DaemonRuntime,
    bundle: &SyncBundle,
    target: &ConsolidatedHandoffTarget<'_>,
) {
    if !target.is_standalone_target
        && target.target_ws_dir.is_none()
        && target.missing_workspace_action == MissingWorkspaceAction::WaitMapping
    {
        let data_dir = rt.engine.data_dir().to_path_buf();
        for (_, sref, digest) in bundle_session_refs(bundle) {
            record_pending_status(
                &data_dir,
                "waiting_mapping",
                target.target_adapter_id,
                target.target_workspace_id,
                &sref,
                &bundle.origin_device,
                &digest,
            );
        }
        return;
    }

    let bundle_index = get_or_build_bundle_metadata_index(rt);
    let entries = collect_workspace_context_entries(rt, &bundle.workspace_id, &bundle_index);
    let local_ws_str = target
        .target_ws_dir
        .map(|p| p.to_string_lossy().to_string());
    let tuples: Vec<(String, String, String, String)> = entries
        .iter()
        .map(|e| {
            let mut detail = e.summary.clone();
            if !e.highlights.is_empty() {
                detail.push_str(" | ");
                detail.push_str(&e.highlights.join("; "));
            }
            (
                e.updated_at.clone(),
                e.device_name.clone(),
                e.title.clone(),
                detail,
            )
        })
        .collect();
    let markdown = build_deterministic_consolidated_markdown(
        target.target_workspace_id,
        local_ws_str.as_deref(),
        &tuples,
    );
    let md_digest = sha256_prefixed(markdown.as_bytes());
    let handoff_dir = route_handoff_dir(
        rt,
        target.target_ws_dir,
        target.target_adapter_id,
        target.use_adapter_subdir,
    );
    let filename = sanitize_markdown_filename(&format!(
        "agentloom-consolidated-{}.md",
        sanitize_workspace_slug(target.target_workspace_id)
    ));
    let expected_path = handoff_dir.join(&filename);
    let data_dir = rt.engine.data_dir().to_path_buf();
    let ledger = load_materialized_ledger(&data_dir).unwrap_or_default();
    let already_written = ledger.iter().any(|e| {
        !is_pending_target_path(&e.target_path)
            && e.delivery_status == "written_handoff"
            && e.workspace_id == target.target_workspace_id
            && Path::new(&e.target_path) == expected_path
            && e.content_digest == md_digest
            && expected_path.exists()
    });
    if already_written {
        for (_, sref, _) in bundle_session_refs(bundle) {
            clear_pending_ledger_entries(&data_dir, target.target_adapter_id, &sref);
        }
        clear_pending_workspace_ai_review(&data_dir, target.target_workspace_id);
        return;
    }

    let primary_sref = bundle_session_refs(bundle)
        .into_iter()
        .next()
        .map(|(_, sref, _)| sref)
        .unwrap_or_else(|| {
            format!(
                "consolidated-{}",
                sanitize_workspace_slug(target.target_workspace_id)
            )
        });

    if let Ok(write_res) = write_markdown_with_snapshot(
        rt,
        target.target_workspace_id,
        &handoff_dir,
        &filename,
        &markdown,
        MaterializeOverwriteMode::Overwrite,
    ) {
        if let Some(written_path) = write_res.written_path {
            for (_, sref, _) in bundle_session_refs(bundle) {
                clear_pending_ledger_entries(&data_dir, target.target_adapter_id, &sref);
            }
            clear_pending_workspace_ai_review(&data_dir, target.target_workspace_id);
            let _ = record_materialized_entry(
                &data_dir,
                MaterializedLedgerEntry {
                    target_path: written_path,
                    session_ref: primary_sref,
                    origin_device: bundle.origin_device.clone(),
                    adapter_id: target.target_adapter_id.to_string(),
                    workspace_id: target.target_workspace_id.to_string(),
                    content_digest: md_digest,
                    file_bytes: markdown.len() as u64,
                    format: "consolidated_markdown".to_string(),
                    delivery_status: "written_handoff".to_string(),
                    written_at: format_utc_millis(Utc::now().max(bundle.published_at)),
                },
            );
        } else if matches!(write_res.outcome, ApplyOutcome::QueuedWaitingExit { .. }) {
            record_pending_status(
                &data_dir,
                "queued_running",
                target.target_adapter_id,
                target.target_workspace_id,
                &primary_sref,
                &bundle.origin_device,
                &md_digest,
            );
        }
    }
}

struct UhlHandoffDeliveryArgs<'a> {
    origin_device: &'a str,
    target_adapter_id: &'a str,
    effective_workspace_id: &'a str,
    session_ref: &'a str,
    uhl_session_id: &'a str,
    content_digest: &'a str,
    published_at: DateTime<Utc>,
    handoff_dir: PathBuf,
    path_rewrites: Vec<PathRewriteRule>,
    overwrite_mode: MaterializeOverwriteMode,
}

fn deliver_uhl_handoff_for_session(rt: &mut DaemonRuntime, args: UhlHandoffDeliveryArgs<'_>) {
    let handoff_filename = format!(
        "agentloom-handoff-{}.jsonl",
        sanitize_workspace_slug(args.session_ref)
    );
    let handoff_target = args.handoff_dir.join(&handoff_filename);
    let data_dir = rt.engine.data_dir().to_path_buf();
    let published_at_str = format_utc_millis(args.published_at);
    let ledger = load_materialized_ledger(&data_dir).unwrap_or_default();
    if is_handoff_already_delivered(
        &ledger,
        args.origin_device,
        args.target_adapter_id,
        args.session_ref,
        &handoff_target,
        args.content_digest,
        &published_at_str,
    ) {
        clear_pending_ledger_entries(&data_dir, args.target_adapter_id, args.session_ref);
        return;
    }
    let barrier = if args.overwrite_mode == MaterializeOverwriteMode::Overwrite {
        check_write_barrier(&data_dir, &handoff_target)
    } else {
        WriteBarrierStatus::VerifiedStopped
    };
    let res = materialize_session_jsonl(
        &mut rt.engine,
        MaterializeRequest {
            session_id: args.uhl_session_id.to_string(),
            target_dir: args.handoff_dir.clone(),
            filename: Some(handoff_filename),
            path_rewrites: args.path_rewrites,
            barrier,
        },
    );
    if let Ok(mat_res) = res {
        if let Some(ref written_path) = mat_res.written_path {
            clear_pending_ledger_entries(&data_dir, args.target_adapter_id, args.session_ref);
            let (file_bytes, content_digest) = fs::read(written_path)
                .map(|b| (b.len() as u64, sha256_prefixed(&b)))
                .unwrap_or((0, args.content_digest.to_string()));
            let _ = record_materialized_entry(
                &data_dir,
                MaterializedLedgerEntry {
                    target_path: written_path.clone(),
                    session_ref: args.session_ref.to_string(),
                    origin_device: args.origin_device.to_string(),
                    adapter_id: args.target_adapter_id.to_string(),
                    workspace_id: args.effective_workspace_id.to_string(),
                    content_digest,
                    file_bytes,
                    format: "uhl_handoff".to_string(),
                    delivery_status: "written_handoff".to_string(),
                    written_at: format_utc_millis(Utc::now().max(args.published_at)),
                },
            );
        } else if matches!(mat_res.outcome, ApplyOutcome::QueuedWaitingExit { .. }) {
            record_pending_status(
                &data_dir,
                "queued_running",
                args.target_adapter_id,
                args.effective_workspace_id,
                args.session_ref,
                args.origin_device,
                args.content_digest,
            );
        }
        persist_snapshot_target(rt, mat_res.snapshot_id.as_deref(), &args.handoff_dir);
    }
}

fn matching_routes_for_bundle(
    policies: &MeshPolicyStore,
    local_device_id: &str,
    bundle: &SyncBundle,
) -> Vec<ResolvedRouteDelivery> {
    let mut by_route_id: BTreeMap<String, ResolvedRouteDelivery> = BTreeMap::new();
    let session_refs = bundle_session_refs(bundle);
    if session_refs.is_empty() {
        for resolved in policies.matching_delivery_routes(
            local_device_id,
            &bundle.origin_device,
            &bundle.adapter_id,
            &bundle.workspace_id,
            None,
        ) {
            by_route_id
                .entry(resolved.route_id.clone())
                .or_insert(resolved);
        }
    } else {
        for (ws_id, sref, _) in &session_refs {
            for resolved in policies.matching_delivery_routes(
                local_device_id,
                &bundle.origin_device,
                &bundle.adapter_id,
                ws_id,
                Some(sref.as_str()),
            ) {
                by_route_id
                    .entry(resolved.route_id.clone())
                    .or_insert(resolved);
            }
        }
    }
    by_route_id.into_values().collect()
}

fn matching_delivery_for_single_route(
    route: &SyncRoute,
    local_device_id: &str,
    bundle: &SyncBundle,
) -> Option<ResolvedRouteDelivery> {
    let session_refs = bundle_session_refs(bundle);
    if session_refs.is_empty() {
        let is_standalone = is_standalone_workspace_id(&bundle.workspace_id);
        return route.delivery_for_receiver(
            local_device_id,
            &bundle.origin_device,
            &bundle.adapter_id,
            &bundle.workspace_id,
            None,
            is_standalone,
        );
    }
    for (ws_id, sref, _) in &session_refs {
        let is_standalone = is_standalone_workspace_id(ws_id);
        if let Some(resolved) = route.delivery_for_receiver(
            local_device_id,
            &bundle.origin_device,
            &bundle.adapter_id,
            ws_id,
            Some(sref.as_str()),
            is_standalone,
        ) {
            return Some(resolved);
        }
    }
    None
}

fn route_matches_session(
    rt: &DaemonRuntime,
    route_id: &str,
    local_device_id: &str,
    bundle: &SyncBundle,
    workspace_id: &str,
    session_ref: &str,
) -> bool {
    let is_standalone = is_standalone_workspace_id(workspace_id);
    rt.engine
        .mesh_policies()
        .sync_routes
        .get(route_id)
        .is_some_and(|r| {
            r.matches_flow(
                &bundle.origin_device,
                local_device_id,
                &bundle.adapter_id,
                workspace_id,
                Some(session_ref),
                is_standalone,
            )
        })
}

fn resolve_route_target_workspace_dir(
    rt: &mut DaemonRuntime,
    route: &ResolvedRouteDelivery,
    source_workspace_id: &str,
) -> (String, Option<PathBuf>, bool) {
    match route.workspace_mode {
        WorkspaceTargetMode::Standalone => ("standalone".to_string(), None, true),
        WorkspaceTargetMode::SpecificDir => {
            let effective_ws_id = route
                .target_workspace_id
                .clone()
                .unwrap_or_else(|| source_workspace_id.to_string());
            let dir = route
                .target_workspace_path
                .as_deref()
                .map(normalize_user_path)
                .or_else(|| resolve_local_workspace_dir(rt, &effective_ws_id))
                .or_else(|| resolve_local_workspace_dir(rt, source_workspace_id));
            (effective_ws_id, dir, false)
        }
        WorkspaceTargetMode::NewDir => {
            let target_spec = if let Some(ref raw_name) = route.new_workspace_name {
                let Ok(clean_name) = validate_new_workspace_name(raw_name) else {
                    return (source_workspace_id.to_string(), None, false);
                };
                let ws_id = route
                    .target_workspace_id
                    .clone()
                    .unwrap_or_else(|| sanitize_workspace_slug(&clean_name));
                let dir = if let Some(ref raw_path) = route.target_workspace_path {
                    resolve_new_dir_path(raw_path, &clean_name)
                } else if let Some(existing) = resolve_local_workspace_dir(rt, &ws_id) {
                    existing
                } else {
                    rt.engine.data_dir().join("workspaces").join(&clean_name)
                };
                Some((ws_id, clean_name, dir))
            } else {
                route.target_workspace_path.as_deref().map(|raw_path| {
                    let ws_id = route
                        .target_workspace_id
                        .clone()
                        .unwrap_or_else(|| source_workspace_id.to_string());
                    let ws_name = ws_id.clone();
                    (ws_id, ws_name, normalize_user_path(raw_path))
                })
            };
            let Some((effective_ws_id, ws_name, dir)) = target_spec else {
                return (source_workspace_id.to_string(), None, false);
            };
            if fs::create_dir_all(&dir).is_ok() {
                if resolve_local_workspace_dir(rt, &effective_ws_id).is_none() {
                    register_local_workspace_mapping(rt, &effective_ws_id, &ws_name, &dir);
                }
                (effective_ws_id, Some(dir), false)
            } else {
                (effective_ws_id, None, false)
            }
        }
        WorkspaceTargetMode::AutoMatch => {
            let effective_ws_id = route
                .target_workspace_id
                .clone()
                .unwrap_or_else(|| source_workspace_id.to_string());
            let is_standalone = is_standalone_workspace_id(&effective_ws_id);
            let dir = if is_standalone {
                None
            } else {
                resolve_local_workspace_dir(rt, &effective_ws_id)
                    .or_else(|| resolve_local_workspace_dir(rt, source_workspace_id))
            };
            (effective_ws_id, dir, is_standalone)
        }
    }
}

fn route_handoff_dir(
    rt: &DaemonRuntime,
    target_ws_dir: Option<&Path>,
    target_adapter_id: &str,
    use_adapter_subdir: bool,
) -> PathBuf {
    target_ws_dir
        .map(|d| d.join(".agentloom").join("handoffs"))
        .unwrap_or_else(|| {
            if use_adapter_subdir {
                rt.engine
                    .data_dir()
                    .join("handoffs")
                    .join(sanitize_workspace_slug(target_adapter_id))
            } else {
                rt.engine.data_dir().join("handoffs")
            }
        })
}

fn load_sorted_bundles<F>(store: &AuthorityStore, mut predicate: F) -> Vec<SyncBundle>
where
    F: FnMut(&SyncBundle) -> bool,
{
    let bundle_ids = store.list_all_bundle_ids().unwrap_or_default();
    let mut bundles: Vec<SyncBundle> = Vec::new();
    for bundle_id in bundle_ids {
        let Ok(bytes) = store.read_bundle(&bundle_id) else {
            continue;
        };
        let Ok(bundle) = serde_json::from_slice::<SyncBundle>(&bytes) else {
            continue;
        };
        if predicate(&bundle) {
            bundles.push(bundle);
        }
    }
    bundles.sort_by(|a, b| {
        a.published_at
            .cmp(&b.published_at)
            .then_with(|| a.bundle_id.cmp(&b.bundle_id))
    });
    bundles
}

struct UhlBundleDeliveryContext<'a> {
    route: Option<&'a ResolvedRouteDelivery>,
    local_device_id: &'a str,
    target_adapter_id: &'a str,
    missing_workspace_action: MissingWorkspaceAction,
    use_adapter_subdir: bool,
    overwrite_mode: MaterializeOverwriteMode,
}

fn deliver_uhl_records_for_bundle(
    rt: &mut DaemonRuntime,
    bundle: &SyncBundle,
    ctx: &UhlBundleDeliveryContext<'_>,
) {
    for (rec_id, session_ref, rec_digest) in uhl_record_refs(bundle) {
        if let Some(route) = ctx.route
            && !route_matches_session(
                rt,
                &route.route_id,
                ctx.local_device_id,
                bundle,
                &bundle.workspace_id,
                &session_ref,
            )
        {
            continue;
        }
        let (effective_ws_id, target_ws_dir, is_standalone_target) =
            resolve_delivery_workspace_dir(rt, ctx.route, &bundle.workspace_id);
        if !is_standalone_target
            && target_ws_dir.is_none()
            && ctx.missing_workspace_action == MissingWorkspaceAction::WaitMapping
        {
            let data_dir = rt.engine.data_dir().to_path_buf();
            record_pending_status(
                &data_dir,
                "waiting_mapping",
                ctx.target_adapter_id,
                &effective_ws_id,
                &session_ref,
                &bundle.origin_device,
                &rec_digest,
            );
            continue;
        }
        let handoff_dir = route_handoff_dir(
            rt,
            target_ws_dir.as_deref(),
            ctx.target_adapter_id,
            ctx.use_adapter_subdir,
        );
        deliver_uhl_handoff_for_session(
            rt,
            UhlHandoffDeliveryArgs {
                origin_device: &bundle.origin_device,
                target_adapter_id: ctx.target_adapter_id,
                effective_workspace_id: &effective_ws_id,
                session_ref: &session_ref,
                uhl_session_id: &rec_id,
                content_digest: &rec_digest,
                published_at: bundle.published_at,
                handoff_dir,
                path_rewrites: Vec::new(),
                overwrite_mode: ctx.overwrite_mode,
            },
        );
    }
}

struct RawSessionDeliveryContext<'a> {
    target_adapter_id: &'a str,
    effective_workspace_id: &'a str,
    local_ws_dir: Option<&'a Path>,
    is_standalone_target: bool,
    is_cross_app: bool,
    missing_workspace_action: MissingWorkspaceAction,
    overwrite_mode: MaterializeOverwriteMode,
    target_adapter_map: &'a BTreeMap<String, String>,
}

fn deliver_native_raw_session(
    rt: &mut DaemonRuntime,
    bundle: &SyncBundle,
    raw: &RawSessionPayload,
    ctx: &RawSessionDeliveryContext<'_>,
) {
    if !ctx.is_standalone_target
        && ctx.local_ws_dir.is_none()
        && ctx.missing_workspace_action == MissingWorkspaceAction::WaitMapping
    {
        let data_dir = rt.engine.data_dir().to_path_buf();
        record_pending_status(
            &data_dir,
            "waiting_mapping",
            ctx.target_adapter_id,
            ctx.effective_workspace_id,
            &raw.session_ref,
            &bundle.origin_device,
            &raw.content_digest,
        );
        return;
    }

    let path_rewrites =
        build_workspace_path_rewrites(raw.workspace_path.as_deref(), ctx.local_ws_dir);
    let force_handoff = ctx.is_cross_app
        || (!ctx.is_standalone_target
            && ctx.local_ws_dir.is_none()
            && ctx.missing_workspace_action == MissingWorkspaceAction::WriteHandoff);

    let mut handoff_adapter_id = ctx.target_adapter_id.to_string();
    let mut use_adapter_subdir = ctx.is_cross_app;

    if !force_handoff
        && let Some((resolved_adapter_id, target_dir)) =
            resolve_target_adapter_dir(rt, &bundle.adapter_id, ctx.target_adapter_map)
    {
        if resolved_adapter_id != bundle.adapter_id {
            handoff_adapter_id = resolved_adapter_id;
            use_adapter_subdir = true;
        } else {
            let data_dir = rt.engine.data_dir().to_path_buf();
            let ledger = load_materialized_ledger(&data_dir).unwrap_or_default();
            let rewritten_digest = compute_rewritten_native_digest(&raw.raw_jsonl, &path_rewrites);
            if is_native_already_delivered_in_dir(
                &ledger,
                &bundle.origin_device,
                &bundle.adapter_id,
                &raw.session_ref,
                &raw.content_digest,
                &rewritten_digest,
                &target_dir,
            ) {
                clear_pending_ledger_entries(&data_dir, ctx.target_adapter_id, &raw.session_ref);
                return;
            }
            let target_file = if raw.relative_path.len() > 1 {
                let mut pb = target_dir.clone();
                for seg in &raw.relative_path {
                    pb.push(seg);
                }
                pb
            } else {
                target_dir.join(&raw.relative_filename)
            };
            let barrier = if ctx.overwrite_mode == MaterializeOverwriteMode::Overwrite {
                check_write_barrier(&data_dir, &target_file)
            } else {
                WriteBarrierStatus::VerifiedStopped
            };
            let filename_override = if raw.relative_path.len() > 1 {
                None
            } else {
                Some(raw.relative_filename.clone())
            };
            let res = materialize_native_session_jsonl(
                &mut rt.engine,
                NativeMaterializeRequest {
                    session_ref: raw.session_ref.clone(),
                    preferred_origin_device: Some(bundle.origin_device.clone()),
                    target_dir: target_dir.clone(),
                    filename: filename_override,
                    overwrite_mode: ctx.overwrite_mode,
                    path_rewrites,
                    barrier,
                    custom_jsonl: None,
                },
            );
            if let Ok(mat_res) = res {
                if mat_res.written_path.is_some() {
                    clear_pending_ledger_entries(
                        &data_dir,
                        ctx.target_adapter_id,
                        &raw.session_ref,
                    );
                } else if matches!(mat_res.outcome, ApplyOutcome::QueuedWaitingExit { .. }) {
                    record_pending_status(
                        &data_dir,
                        "queued_running",
                        ctx.target_adapter_id,
                        ctx.effective_workspace_id,
                        &raw.session_ref,
                        &bundle.origin_device,
                        &raw.content_digest,
                    );
                }
                persist_snapshot_target(rt, mat_res.snapshot_id.as_deref(), &target_dir);
            }
            return;
        }
    }

    let handoff_dir = route_handoff_dir(
        rt,
        ctx.local_ws_dir,
        &handoff_adapter_id,
        use_adapter_subdir,
    );
    let uhl_session_id = find_uhl_record_id_for_session(bundle, &raw.session_ref);
    deliver_uhl_handoff_for_session(
        rt,
        UhlHandoffDeliveryArgs {
            origin_device: &bundle.origin_device,
            target_adapter_id: &handoff_adapter_id,
            effective_workspace_id: ctx.effective_workspace_id,
            session_ref: &raw.session_ref,
            uhl_session_id: &uhl_session_id,
            content_digest: &raw.content_digest,
            published_at: bundle.published_at,
            handoff_dir,
            path_rewrites,
            overwrite_mode: ctx.overwrite_mode,
        },
    );
}

fn resolve_delivery_workspace_dir(
    rt: &mut DaemonRuntime,
    route: Option<&ResolvedRouteDelivery>,
    source_workspace_id: &str,
) -> (String, Option<PathBuf>, bool) {
    if let Some(route) = route {
        resolve_route_target_workspace_dir(rt, route, source_workspace_id)
    } else {
        (
            source_workspace_id.to_string(),
            resolve_local_workspace_dir(rt, source_workspace_id),
            is_standalone_workspace_id(source_workspace_id),
        )
    }
}

struct BundleDeliveryPlan<'a> {
    route: Option<&'a ResolvedRouteDelivery>,
    target_adapter_id: &'a str,
    is_cross_app: bool,
    write_mode: DeliveryMode,
    overwrite_strategy: OverwriteStrategy,
    baseline_device_id: Option<&'a str>,
    ai_consolidate_mode: AiConsolidateMode,
    missing_workspace_action: MissingWorkspaceAction,
    target_adapter_map: &'a BTreeMap<String, String>,
}

fn deliver_bundle_with_plan(
    rt: &mut DaemonRuntime,
    bundle: &SyncBundle,
    plan: &BundleDeliveryPlan<'_>,
) {
    if plan.write_mode == DeliveryMode::LibraryOnly {
        return;
    }

    let local_device_id = rt.profile.device_id.clone();

    if plan.write_mode == DeliveryMode::Overwrite {
        match plan.overwrite_strategy {
            OverwriteStrategy::BaselineDevice => {
                if !plan.is_cross_app {
                    if plan.baseline_device_id != Some(bundle.origin_device.as_str()) {
                        return;
                    }
                } else if let Some(baseline) = plan.baseline_device_id
                    && baseline != bundle.origin_device
                {
                    return;
                }
            }
            OverwriteStrategy::AiConsolidate => {
                let (effective_ws_id, target_ws_dir, is_standalone_target) =
                    resolve_delivery_workspace_dir(rt, plan.route, &bundle.workspace_id);
                if plan.ai_consolidate_mode == AiConsolidateMode::DiscussFirst {
                    let data_dir = rt.engine.data_dir().to_path_buf();
                    for (ws_id, sref, digest) in bundle_session_refs(bundle) {
                        if let Some(route) = plan.route
                            && !route_matches_session(
                                rt,
                                &route.route_id,
                                &local_device_id,
                                bundle,
                                &ws_id,
                                &sref,
                            )
                        {
                            continue;
                        }
                        let pending_ws = if plan.route.is_some() {
                            effective_ws_id.as_str()
                        } else {
                            ws_id.as_str()
                        };
                        record_pending_status(
                            &data_dir,
                            "waiting_ai_review",
                            plan.target_adapter_id,
                            pending_ws,
                            &sref,
                            &bundle.origin_device,
                            &digest,
                        );
                    }
                    return;
                }
                deliver_auto_consolidated_handoff_to_target(
                    rt,
                    bundle,
                    &ConsolidatedHandoffTarget {
                        target_adapter_id: plan.target_adapter_id,
                        target_workspace_id: &effective_ws_id,
                        target_ws_dir: target_ws_dir.as_deref(),
                        is_standalone_target,
                        use_adapter_subdir: plan.is_cross_app,
                        missing_workspace_action: plan.missing_workspace_action,
                    },
                );
                return;
            }
        }
    }

    let overwrite_mode = match plan.write_mode {
        DeliveryMode::Overwrite => MaterializeOverwriteMode::Overwrite,
        _ => MaterializeOverwriteMode::NewCopy,
    };

    if bundle.raw_sessions.is_empty() {
        deliver_uhl_records_for_bundle(
            rt,
            bundle,
            &UhlBundleDeliveryContext {
                route: plan.route,
                local_device_id: &local_device_id,
                target_adapter_id: plan.target_adapter_id,
                missing_workspace_action: plan.missing_workspace_action,
                use_adapter_subdir: plan.is_cross_app,
                overwrite_mode,
            },
        );
        return;
    }

    for raw in &bundle.raw_sessions {
        if let Some(route) = plan.route
            && !route_matches_session(
                rt,
                &route.route_id,
                &local_device_id,
                bundle,
                &raw.workspace_id,
                &raw.session_ref,
            )
        {
            continue;
        }
        let (effective_ws_id, local_ws_dir, is_standalone_target) =
            resolve_delivery_workspace_dir(rt, plan.route, &raw.workspace_id);
        deliver_native_raw_session(
            rt,
            bundle,
            raw,
            &RawSessionDeliveryContext {
                target_adapter_id: plan.target_adapter_id,
                effective_workspace_id: &effective_ws_id,
                local_ws_dir: local_ws_dir.as_deref(),
                is_standalone_target,
                is_cross_app: plan.is_cross_app,
                missing_workspace_action: plan.missing_workspace_action,
                overwrite_mode,
                target_adapter_map: plan.target_adapter_map,
            },
        );
    }
}

fn execute_route_delivery_for_bundle(
    rt: &mut DaemonRuntime,
    bundle: &SyncBundle,
    route: &ResolvedRouteDelivery,
) {
    if route.target_kind == RouteTargetKind::Library {
        return;
    }
    let mut target_adapter_map = BTreeMap::new();
    target_adapter_map.insert(bundle.adapter_id.clone(), route.target_adapter_id.clone());
    deliver_bundle_with_plan(
        rt,
        bundle,
        &BundleDeliveryPlan {
            route: Some(route),
            target_adapter_id: &route.target_adapter_id,
            is_cross_app: route.is_cross_app,
            write_mode: route.write_mode,
            overwrite_strategy: route.overwrite_strategy,
            baseline_device_id: route.baseline_device_id.as_deref(),
            ai_consolidate_mode: route.ai_consolidate_mode,
            missing_workspace_action: route.missing_workspace_action,
            target_adapter_map: &target_adapter_map,
        },
    );
}

pub(super) fn apply_auto_delivery_for_bundle(
    rt: &mut DaemonRuntime,
    sender_peer_id: &str,
    bundle: &SyncBundle,
) {
    let local_device_id = rt.profile.device_id.clone();
    if bundle.origin_device == local_device_id {
        return;
    }
    if SyncPipeline::filter_bundle_for_inbound_catalog(
        rt.engine.mesh_policies(),
        &local_device_id,
        sender_peer_id,
        bundle,
    )
    .is_none()
    {
        return;
    }

    let matched_routes =
        matching_routes_for_bundle(rt.engine.mesh_policies(), &local_device_id, bundle);
    if !matched_routes.is_empty() {
        for route in matched_routes {
            execute_route_delivery_for_bundle(rt, bundle, &route);
        }
        return;
    }
    if rt.engine.mesh_policies().has_routes_governing_flow(
        &bundle.origin_device,
        &local_device_id,
        &bundle.adapter_id,
    ) {
        return;
    }

    let pair = if bundle.origin_device != sender_peer_id {
        let origin_pair = rt
            .engine
            .mesh_policies()
            .effective_pair(&local_device_id, &bundle.origin_device);
        if !origin_pair.delivery.is_default() {
            origin_pair
        } else {
            rt.engine
                .mesh_policies()
                .effective_pair(&local_device_id, sender_peer_id)
        }
    } else {
        rt.engine
            .mesh_policies()
            .effective_pair(&local_device_id, sender_peer_id)
    };
    let delivery = pair.delivery.clone();
    let target_adapter_map = pair.adapter_target_map_for(&local_device_id).clone();
    deliver_bundle_with_plan(
        rt,
        bundle,
        &BundleDeliveryPlan {
            route: None,
            target_adapter_id: &bundle.adapter_id,
            is_cross_app: false,
            write_mode: delivery.mode,
            overwrite_strategy: delivery.overwrite_strategy,
            baseline_device_id: delivery.baseline_device_id.as_deref(),
            ai_consolidate_mode: delivery.ai_consolidate_mode,
            missing_workspace_action: delivery.missing_workspace_action,
            target_adapter_map: &target_adapter_map,
        },
    );
}

fn replay_bundle_for_local(rt: &mut DaemonRuntime, bundle: &SyncBundle) {
    let local_device_id = rt.profile.device_id.clone();
    if bundle.origin_device == local_device_id {
        let routes =
            matching_routes_for_bundle(rt.engine.mesh_policies(), &local_device_id, bundle);
        for route in routes {
            execute_route_delivery_for_bundle(rt, bundle, &route);
        }
    } else {
        let sender = bundle.origin_device.clone();
        apply_auto_delivery_for_bundle(rt, &sender, bundle);
    }
}

pub(super) fn apply_local_same_device_routes(rt: &mut DaemonRuntime) {
    let local_device_id = rt.profile.device_id.clone();
    let same_device_routes: Vec<SyncRoute> = rt
        .engine
        .mesh_policies()
        .active_routes()
        .into_iter()
        .filter(|r| {
            r.is_active()
                && r.source.device_id == local_device_id
                && r.target.device_id == local_device_id
        })
        .cloned()
        .collect();
    if same_device_routes.is_empty() {
        return;
    }
    let local_bundles =
        load_sorted_bundles(&rt.engine.store, |b| b.origin_device == local_device_id);
    for bundle in &local_bundles {
        for route in &same_device_routes {
            if let Some(resolved) =
                matching_delivery_for_single_route(route, &local_device_id, bundle)
            {
                execute_route_delivery_for_bundle(rt, bundle, &resolved);
            }
        }
    }
}

pub(super) fn replay_auto_delivery_for_route(rt: &mut DaemonRuntime, route: &SyncRoute) {
    if !route.is_active() {
        return;
    }
    let local_device_id = rt.profile.device_id.clone();
    let is_forward_receiver = route.target.device_id == local_device_id;
    let is_reverse_receiver = route.direction == RouteDirection::Bidirectional
        && route.source.device_id == local_device_id;
    if !is_forward_receiver && !is_reverse_receiver {
        return;
    }
    let matching = load_sorted_bundles(&rt.engine.store, |bundle| {
        (is_forward_receiver && bundle.origin_device == route.source.device_id)
            || (is_reverse_receiver && bundle.origin_device == route.target.device_id)
    });
    for bundle in &matching {
        let Some(resolved) = matching_delivery_for_single_route(route, &local_device_id, bundle)
        else {
            continue;
        };
        if bundle.origin_device != local_device_id
            && SyncPipeline::filter_bundle_for_inbound_catalog(
                rt.engine.mesh_policies(),
                &local_device_id,
                &bundle.origin_device,
                bundle,
            )
            .is_none()
        {
            continue;
        }
        execute_route_delivery_for_bundle(rt, bundle, &resolved);
    }
}

pub(super) fn changed_routes_for_local(
    local_id: &str,
    before: &BTreeMap<String, SyncRoute>,
    after: &BTreeMap<String, SyncRoute>,
) -> Vec<SyncRoute> {
    let mut changed = Vec::new();
    for (route_id, route) in after {
        if before.get(route_id) == Some(route) || !route.is_active() {
            continue;
        }
        let targets_local = route.target.device_id == local_id
            || (route.direction == RouteDirection::Bidirectional
                && route.source.device_id == local_id);
        if targets_local {
            changed.push(route.clone());
        }
    }
    changed
}

pub(super) fn replay_auto_delivery_for_workspace(rt: &mut DaemonRuntime, workspace_id: &str) {
    let local_device_id = rt.profile.device_id.clone();
    let policies = rt.engine.mesh_policies().clone();
    let matching = load_sorted_bundles(&rt.engine.store, |bundle| {
        let matched_routes = matching_routes_for_bundle(&policies, &local_device_id, bundle);
        if bundle.origin_device == local_device_id && matched_routes.is_empty() {
            return false;
        }
        bundle.workspace_id == workspace_id
            || bundle
                .raw_sessions
                .iter()
                .any(|r| r.workspace_id == workspace_id)
            || matched_routes
                .iter()
                .any(|r| r.target_workspace_id.as_deref() == Some(workspace_id))
    });
    for bundle in matching {
        replay_bundle_for_local(rt, &bundle);
    }
}

pub(super) fn replay_auto_delivery_for_peer(rt: &mut DaemonRuntime, peer_id: &str) {
    let local_device_id = rt.profile.device_id.clone();
    if peer_id == local_device_id {
        return;
    }
    let pair = rt
        .engine
        .mesh_policies()
        .effective_pair(&local_device_id, peer_id);
    let has_active_routes = rt.engine.mesh_policies().sync_routes.values().any(|r| {
        r.is_active()
            && ((r.source.device_id == peer_id && r.target.device_id == local_device_id)
                || (r.direction == RouteDirection::Bidirectional
                    && r.target.device_id == peer_id
                    && r.source.device_id == local_device_id))
    });
    if pair.delivery.mode == DeliveryMode::LibraryOnly && !has_active_routes {
        return;
    }
    let matching = load_sorted_bundles(&rt.engine.store, |b| b.origin_device == peer_id);
    for bundle in matching {
        apply_auto_delivery_for_bundle(rt, peer_id, &bundle);
    }
}

pub(super) fn retry_queued_deliveries(rt: &mut DaemonRuntime) {
    let data_dir = rt.engine.data_dir().to_path_buf();
    let ledger = load_materialized_ledger(&data_dir).unwrap_or_default();
    let queued: Vec<MaterializedLedgerEntry> = ledger
        .into_iter()
        .filter(|e| e.delivery_status == "queued_running")
        .collect();
    if queued.is_empty() {
        return;
    }
    let local_device_id = rt.profile.device_id.clone();
    let queued_sessions: BTreeSet<(String, String)> = queued
        .iter()
        .map(|e| (e.origin_device.clone(), e.session_ref.clone()))
        .collect();
    let queued_workspaces: BTreeSet<(String, String)> = queued
        .iter()
        .map(|e| (e.origin_device.clone(), e.workspace_id.clone()))
        .collect();
    let policies = rt.engine.mesh_policies().clone();
    let matching = load_sorted_bundles(&rt.engine.store, |bundle| {
        let matched_routes = matching_routes_for_bundle(&policies, &local_device_id, bundle);
        if bundle.origin_device == local_device_id && matched_routes.is_empty() {
            return false;
        }
        let matches_session = bundle_session_refs(bundle).iter().any(|(_, sref, _)| {
            queued_sessions.contains(&(bundle.origin_device.clone(), sref.clone()))
        });
        let matches_ws = queued_workspaces
            .contains(&(bundle.origin_device.clone(), bundle.workspace_id.clone()))
            || bundle.raw_sessions.iter().any(|r| {
                queued_workspaces.contains(&(bundle.origin_device.clone(), r.workspace_id.clone()))
            })
            || matched_routes.iter().any(|r| {
                r.target_workspace_id.as_deref().is_some_and(|tws| {
                    queued_workspaces.contains(&(bundle.origin_device.clone(), tws.to_string()))
                })
            });
        matches_session || matches_ws
    });
    for bundle in matching {
        replay_bundle_for_local(rt, &bundle);
    }
}

pub(super) fn changed_peer_ids_for_local(
    local_id: &str,
    before: &BTreeMap<String, PairSyncPolicy>,
    after: &BTreeMap<String, PairSyncPolicy>,
) -> Vec<String> {
    let mut changed_peers: BTreeSet<String> = BTreeSet::new();
    for (pair_key, pair) in after {
        if before.get(pair_key) == Some(pair) {
            continue;
        }
        if pair.device_a == local_id {
            changed_peers.insert(pair.device_b.clone());
        } else if pair.device_b == local_id {
            changed_peers.insert(pair.device_a.clone());
        }
    }
    changed_peers.into_iter().collect()
}

pub(super) fn get_or_build_bundle_metadata_index(rt: &mut DaemonRuntime) -> BundleMetadataIndex {
    let mut bundle_ids = rt.engine.store.list_all_bundle_ids().unwrap_or_default();
    bundle_ids.sort();
    if let Some((cached_ids, cached_index)) = &rt.bundle_index_cache
        && *cached_ids == bundle_ids
    {
        return cached_index.clone();
    }
    let index = build_bundle_metadata_index(rt, &bundle_ids);
    rt.bundle_index_cache = Some((bundle_ids, index.clone()));
    index
}

fn record_workspace_bundle_meta(
    index: &mut BundleMetadataIndex,
    workspace_id: &str,
    workspace_name: Option<&str>,
    repo_fingerprint: Option<&str>,
    origin_device: &str,
    published_at: DateTime<Utc>,
) {
    if is_standalone_workspace_id(workspace_id) {
        return;
    }
    index
        .devices_by_workspace
        .entry(workspace_id.to_string())
        .or_default()
        .insert(origin_device.to_string());
    let ws_entry = index
        .by_workspace
        .entry(workspace_id.to_string())
        .or_insert_with(|| WorkspaceBundleMeta {
            workspace_id: workspace_id.to_string(),
            workspace_name: workspace_id.to_string(),
            repo_fingerprint: None,
            origin_devices: BTreeSet::new(),
            latest_published_at: None,
        });
    ws_entry.origin_devices.insert(origin_device.to_string());
    if let Some(name) = workspace_name
        && !name.trim().is_empty()
        && (ws_entry.workspace_name.is_empty() || ws_entry.workspace_name == ws_entry.workspace_id)
    {
        ws_entry.workspace_name = name.trim().to_string();
    }
    if let Some(fp) = repo_fingerprint
        && ws_entry.repo_fingerprint.is_none()
    {
        ws_entry.repo_fingerprint = Some(fp.to_string());
    }
    if ws_entry
        .latest_published_at
        .is_none_or(|prev| published_at > prev)
    {
        ws_entry.latest_published_at = Some(published_at);
    }
}

fn build_bundle_metadata_index(rt: &DaemonRuntime, bundle_ids: &[String]) -> BundleMetadataIndex {
    let mut index = BundleMetadataIndex::default();

    for bundle_id in bundle_ids {
        let Ok(bytes) = rt.engine.store.read_bundle(bundle_id) else {
            continue;
        };
        let Ok(bundle) = serde_json::from_slice::<SyncBundle>(&bytes) else {
            continue;
        };

        record_workspace_bundle_meta(
            &mut index,
            &bundle.workspace_id,
            None,
            None,
            &bundle.origin_device,
            bundle.published_at,
        );

        for rec in &bundle.uhl_batch.records {
            if let (Some(rec_id), Some(sref)) = (
                rec.get("id").and_then(Value::as_str),
                rec.get("sessionRef").and_then(Value::as_str),
            ) {
                index
                    .by_record_id
                    .insert(rec_id.to_string(), sref.to_string());
                index
                    .devices_by_session
                    .entry((bundle.adapter_id.clone(), sref.to_string()))
                    .or_default()
                    .insert(bundle.origin_device.clone());
            }
        }

        for raw in &bundle.raw_sessions {
            index
                .devices_by_session
                .entry((bundle.adapter_id.clone(), raw.session_ref.clone()))
                .or_default()
                .insert(bundle.origin_device.clone());

            let trimmed_ws_name = raw.workspace_name.trim();
            let resolved_ws_name =
                if trimmed_ws_name.is_empty() || trimmed_ws_name == raw.workspace_id {
                    raw.workspace_path
                        .as_deref()
                        .and_then(workspace_name_from_path)
                        .map(|(_, name)| name)
                } else {
                    Some(trimmed_ws_name.to_string())
                };

            record_workspace_bundle_meta(
                &mut index,
                &raw.workspace_id,
                resolved_ws_name.as_deref(),
                raw.repo_fingerprint.as_deref(),
                &bundle.origin_device,
                bundle.published_at,
            );

            let meta = SessionBundleMeta {
                has_raw_native: true,
                source_workspace_path: raw.workspace_path.clone(),
                repo_fingerprint: raw.repo_fingerprint.clone(),
                relative_filename: raw.relative_filename.clone(),
                published_at: bundle.published_at,
                turn_count: raw.turn_count,
            };

            let key = (bundle.adapter_id.clone(), raw.session_ref.clone());
            let should_update = index
                .by_adapter_session
                .get(&key)
                .is_none_or(|prev| meta.published_at >= prev.published_at);
            if should_update {
                index.by_adapter_session.insert(key, meta.clone());
            }

            let dev_key = (
                bundle.origin_device.clone(),
                bundle.adapter_id.clone(),
                raw.session_ref.clone(),
            );
            let should_update_dev = index
                .by_device_adapter_session
                .get(&dev_key)
                .is_none_or(|prev| meta.published_at >= prev.published_at);
            if should_update_dev {
                index.by_device_adapter_session.insert(dev_key, meta);
            }
        }
    }

    index
}
