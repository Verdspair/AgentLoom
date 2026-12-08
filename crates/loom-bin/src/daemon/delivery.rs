use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use loom_adapter::{RootKind, parse_adapter_yaml};
use loom_core::apply::{ApplyOutcome, WriteBarrierStatus};
use loom_core::materialize::{
    MaterializeOverwriteMode, MaterializeRequest, NativeMaterializeRequest, PathRewriteRule,
    build_deterministic_consolidated_markdown, materialize_native_session_jsonl,
    materialize_session_jsonl, rewrite_workspace_paths,
};
use loom_core::pipeline::{
    MaterializedLedgerEntry, SyncBundle, SyncPipeline, load_materialized_ledger,
    record_materialized_entry, save_materialized_ledger,
};
use loom_core::policy::{
    AiConsolidateMode, DeliveryMode, MissingWorkspaceAction, OverwriteStrategy, PairSyncPolicy,
    is_standalone_workspace_id,
};
use loom_core::session_meta::sanitize_workspace_slug;
use loom_core::store::sha256_prefixed;
use loom_core::uhl::format_utc_millis;
use serde_json::Value;

use super::DaemonRuntime;
use super::consolidate::{
    collect_workspace_context_entries, sanitize_markdown_filename, write_markdown_with_snapshot,
};
use crate::state_io::{normalize_user_path, write_json_atomic};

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

pub(super) fn clear_pending_ledger_entries(data_dir: &Path, adapter_id: &str, session_ref: &str) {
    let Ok(mut entries) = load_materialized_ledger(data_dir) else {
        return;
    };
    let before = entries.len();
    entries.retain(|e| {
        !(is_pending_target_path(&e.target_path)
            && e.adapter_id == adapter_id
            && e.session_ref == session_ref)
    });
    if entries.len() != before {
        let _ = save_materialized_ledger(data_dir, &entries);
    }
}

pub(super) fn clear_pending_workspace_ai_review(data_dir: &Path, workspace_id: &str) {
    let Ok(mut entries) = load_materialized_ledger(data_dir) else {
        return;
    };
    let before = entries.len();
    entries.retain(|e| {
        !(is_pending_target_path(&e.target_path)
            && e.workspace_id == workspace_id
            && e.delivery_status == "waiting_ai_review")
    });
    if entries.len() != before {
        let _ = save_materialized_ledger(data_dir, &entries);
    }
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

fn is_native_already_delivered(
    ledger: &[MaterializedLedgerEntry],
    origin_device: &str,
    adapter_id: &str,
    session_ref: &str,
    raw_digest: &str,
    rewritten_digest: &str,
) -> bool {
    ledger.iter().any(|e| {
        !is_pending_target_path(&e.target_path)
            && e.delivery_status == "written_native"
            && e.origin_device == origin_device
            && e.adapter_id == adapter_id
            && e.session_ref == session_ref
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
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for rec in &bundle.uhl_batch.records {
        let rec_id = rec
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&bundle.checkpoint_ref);
        let sref = rec
            .get("sessionRef")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(rec_id)
            .to_string();
        if !seen.insert(sref.clone()) {
            continue;
        }
        let digest = serde_json::to_vec(rec)
            .map(|b| sha256_prefixed(&b))
            .unwrap_or_default();
        out.push((bundle.workspace_id.clone(), sref, digest));
    }
    out
}

fn deliver_auto_consolidated_handoff(
    rt: &mut DaemonRuntime,
    bundle: &SyncBundle,
    missing_workspace_action: MissingWorkspaceAction,
) {
    let workspace_id = bundle.workspace_id.clone();
    let is_standalone = is_standalone_workspace_id(&workspace_id);
    let local_ws_dir = resolve_local_workspace_dir(rt, &workspace_id);
    if !is_standalone
        && local_ws_dir.is_none()
        && missing_workspace_action == MissingWorkspaceAction::WaitMapping
    {
        let data_dir = rt.engine.data_dir().to_path_buf();
        for (ws_id, sref, digest) in bundle_session_refs(bundle) {
            record_pending_status(
                &data_dir,
                "waiting_mapping",
                &bundle.adapter_id,
                &ws_id,
                &sref,
                &bundle.origin_device,
                &digest,
            );
        }
        return;
    }

    let bundle_index = get_or_build_bundle_metadata_index(rt);
    let entries = collect_workspace_context_entries(rt, &workspace_id, &bundle_index);
    let local_ws_str = local_ws_dir
        .as_ref()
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
    let markdown =
        build_deterministic_consolidated_markdown(&workspace_id, local_ws_str.as_deref(), &tuples);
    let md_digest = sha256_prefixed(markdown.as_bytes());
    let handoff_dir = local_ws_dir
        .as_ref()
        .map(|d| d.join(".agentloom").join("handoffs"))
        .unwrap_or_else(|| rt.engine.data_dir().join("handoffs"));
    let filename = sanitize_markdown_filename(&format!(
        "agentloom-consolidated-{}.md",
        sanitize_workspace_slug(&workspace_id)
    ));
    let expected_path = handoff_dir.join(&filename);
    let data_dir = rt.engine.data_dir().to_path_buf();
    let ledger = load_materialized_ledger(&data_dir).unwrap_or_default();
    let already_written = ledger.iter().any(|e| {
        !is_pending_target_path(&e.target_path)
            && e.delivery_status == "written_handoff"
            && e.workspace_id == workspace_id
            && Path::new(&e.target_path) == expected_path
            && e.content_digest == md_digest
            && expected_path.exists()
    });
    if already_written {
        for (_, sref, _) in bundle_session_refs(bundle) {
            clear_pending_ledger_entries(&data_dir, &bundle.adapter_id, &sref);
        }
        clear_pending_workspace_ai_review(&data_dir, &workspace_id);
        return;
    }

    let primary_sref = bundle_session_refs(bundle)
        .into_iter()
        .next()
        .map(|(_, sref, _)| sref)
        .unwrap_or_else(|| format!("consolidated-{}", sanitize_workspace_slug(&workspace_id)));

    if let Ok(write_res) = write_markdown_with_snapshot(
        rt,
        &workspace_id,
        &handoff_dir,
        &filename,
        &markdown,
        MaterializeOverwriteMode::Overwrite,
    ) {
        if let Some(written_path) = write_res.written_path {
            for (_, sref, _) in bundle_session_refs(bundle) {
                clear_pending_ledger_entries(&data_dir, &bundle.adapter_id, &sref);
            }
            clear_pending_workspace_ai_review(&data_dir, &workspace_id);
            let _ = record_materialized_entry(
                &data_dir,
                MaterializedLedgerEntry {
                    target_path: written_path,
                    session_ref: primary_sref,
                    origin_device: bundle.origin_device.clone(),
                    adapter_id: bundle.adapter_id.clone(),
                    workspace_id,
                    content_digest: md_digest,
                    file_bytes: markdown.len() as u64,
                    format: "consolidated_markdown".to_string(),
                    delivery_status: "written_handoff".to_string(),
                    written_at: format_utc_millis(Utc::now()),
                },
            );
        } else if matches!(write_res.outcome, ApplyOutcome::QueuedWaitingExit { .. }) {
            record_pending_status(
                &data_dir,
                "queued_running",
                &bundle.adapter_id,
                &workspace_id,
                &primary_sref,
                &bundle.origin_device,
                &md_digest,
            );
        }
    }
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
    if delivery.mode == DeliveryMode::LibraryOnly {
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

    if delivery.mode == DeliveryMode::Overwrite {
        match delivery.overwrite_strategy {
            OverwriteStrategy::BaselineDevice => {
                if delivery.baseline_device_id.as_deref() != Some(bundle.origin_device.as_str()) {
                    return;
                }
            }
            OverwriteStrategy::AiConsolidate => {
                if delivery.ai_consolidate_mode == AiConsolidateMode::DiscussFirst {
                    let data_dir = rt.engine.data_dir().to_path_buf();
                    for (ws_id, sref, digest) in bundle_session_refs(bundle) {
                        record_pending_status(
                            &data_dir,
                            "waiting_ai_review",
                            &bundle.adapter_id,
                            &ws_id,
                            &sref,
                            &bundle.origin_device,
                            &digest,
                        );
                    }
                    return;
                }
                deliver_auto_consolidated_handoff(rt, bundle, delivery.missing_workspace_action);
                return;
            }
        }
    }

    let overwrite_mode = match delivery.mode {
        DeliveryMode::Overwrite => MaterializeOverwriteMode::Overwrite,
        _ => MaterializeOverwriteMode::NewCopy,
    };
    let published_at_str = format_utc_millis(bundle.published_at);

    if bundle.raw_sessions.is_empty() {
        let is_standalone = is_standalone_workspace_id(&bundle.workspace_id);
        let local_ws_dir = resolve_local_workspace_dir(rt, &bundle.workspace_id);
        let mut seen_refs: BTreeSet<String> = BTreeSet::new();
        for rec in &bundle.uhl_batch.records {
            let rec_id = rec
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&bundle.checkpoint_ref)
                .to_string();
            let session_ref = rec
                .get("sessionRef")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&rec_id)
                .to_string();
            if !seen_refs.insert(session_ref.clone()) {
                continue;
            }
            let rec_digest = serde_json::to_vec(rec)
                .map(|b| sha256_prefixed(&b))
                .unwrap_or_default();
            if !is_standalone
                && local_ws_dir.is_none()
                && delivery.missing_workspace_action == MissingWorkspaceAction::WaitMapping
            {
                let data_dir = rt.engine.data_dir().to_path_buf();
                record_pending_status(
                    &data_dir,
                    "waiting_mapping",
                    &bundle.adapter_id,
                    &bundle.workspace_id,
                    &session_ref,
                    &bundle.origin_device,
                    &rec_digest,
                );
                continue;
            }
            let handoff_dir = local_ws_dir
                .as_ref()
                .map(|d| d.join(".agentloom").join("handoffs"))
                .unwrap_or_else(|| rt.engine.data_dir().join("handoffs"));
            let handoff_filename = format!(
                "agentloom-handoff-{}.jsonl",
                sanitize_workspace_slug(&session_ref)
            );
            let handoff_target = handoff_dir.join(&handoff_filename);
            let data_dir = rt.engine.data_dir().to_path_buf();
            let ledger = load_materialized_ledger(&data_dir).unwrap_or_default();
            if is_handoff_already_delivered(
                &ledger,
                &bundle.origin_device,
                &bundle.adapter_id,
                &session_ref,
                &handoff_target,
                &rec_digest,
                &published_at_str,
            ) {
                clear_pending_ledger_entries(&data_dir, &bundle.adapter_id, &session_ref);
                continue;
            }
            let barrier = if overwrite_mode == MaterializeOverwriteMode::Overwrite {
                check_write_barrier(&data_dir, &handoff_target)
            } else {
                WriteBarrierStatus::VerifiedStopped
            };
            let res = materialize_session_jsonl(
                &mut rt.engine,
                MaterializeRequest {
                    session_id: rec_id,
                    target_dir: handoff_dir.clone(),
                    filename: Some(handoff_filename),
                    path_rewrites: Vec::new(),
                    barrier,
                },
            );
            if let Ok(mat_res) = res {
                if let Some(ref written_path) = mat_res.written_path {
                    clear_pending_ledger_entries(&data_dir, &bundle.adapter_id, &session_ref);
                    let (file_bytes, content_digest) = fs::read(written_path)
                        .map(|b| (b.len() as u64, sha256_prefixed(&b)))
                        .unwrap_or((0, rec_digest));
                    let _ = record_materialized_entry(
                        &data_dir,
                        MaterializedLedgerEntry {
                            target_path: written_path.clone(),
                            session_ref,
                            origin_device: bundle.origin_device.clone(),
                            adapter_id: bundle.adapter_id.clone(),
                            workspace_id: bundle.workspace_id.clone(),
                            content_digest,
                            file_bytes,
                            format: "uhl_handoff".to_string(),
                            delivery_status: "written_handoff".to_string(),
                            written_at: format_utc_millis(Utc::now()),
                        },
                    );
                } else if matches!(mat_res.outcome, ApplyOutcome::QueuedWaitingExit { .. }) {
                    record_pending_status(
                        &data_dir,
                        "queued_running",
                        &bundle.adapter_id,
                        &bundle.workspace_id,
                        &session_ref,
                        &bundle.origin_device,
                        &rec_digest,
                    );
                }
                persist_snapshot_target(rt, mat_res.snapshot_id.as_deref(), &handoff_dir);
            }
        }
        return;
    }

    for raw in &bundle.raw_sessions {
        let is_standalone = is_standalone_workspace_id(&raw.workspace_id);
        let local_ws_dir = resolve_local_workspace_dir(rt, &raw.workspace_id);
        if !is_standalone
            && local_ws_dir.is_none()
            && delivery.missing_workspace_action == MissingWorkspaceAction::WaitMapping
        {
            let data_dir = rt.engine.data_dir().to_path_buf();
            record_pending_status(
                &data_dir,
                "waiting_mapping",
                &bundle.adapter_id,
                &raw.workspace_id,
                &raw.session_ref,
                &bundle.origin_device,
                &raw.content_digest,
            );
            continue;
        }

        let path_rewrites =
            build_workspace_path_rewrites(raw.workspace_path.as_deref(), local_ws_dir.as_deref());
        let force_handoff = !is_standalone
            && local_ws_dir.is_none()
            && delivery.missing_workspace_action == MissingWorkspaceAction::WriteHandoff;

        if !force_handoff
            && let Some((_target_adapter_id, target_dir)) =
                resolve_target_adapter_dir(rt, &bundle.adapter_id, &target_adapter_map)
        {
            let data_dir = rt.engine.data_dir().to_path_buf();
            let ledger = load_materialized_ledger(&data_dir).unwrap_or_default();
            let rewritten_digest = compute_rewritten_native_digest(&raw.raw_jsonl, &path_rewrites);
            if is_native_already_delivered(
                &ledger,
                &bundle.origin_device,
                &bundle.adapter_id,
                &raw.session_ref,
                &raw.content_digest,
                &rewritten_digest,
            ) {
                clear_pending_ledger_entries(&data_dir, &bundle.adapter_id, &raw.session_ref);
                continue;
            }
            let target_file = target_dir.join(&raw.relative_filename);
            let barrier = if overwrite_mode == MaterializeOverwriteMode::Overwrite {
                check_write_barrier(&data_dir, &target_file)
            } else {
                WriteBarrierStatus::VerifiedStopped
            };
            let res = materialize_native_session_jsonl(
                &mut rt.engine,
                NativeMaterializeRequest {
                    session_ref: raw.session_ref.clone(),
                    preferred_origin_device: Some(bundle.origin_device.clone()),
                    target_dir: target_dir.clone(),
                    filename: Some(raw.relative_filename.clone()),
                    overwrite_mode,
                    path_rewrites,
                    barrier,
                    custom_jsonl: None,
                },
            );
            if let Ok(mat_res) = res {
                if mat_res.written_path.is_some() {
                    clear_pending_ledger_entries(&data_dir, &bundle.adapter_id, &raw.session_ref);
                } else if matches!(mat_res.outcome, ApplyOutcome::QueuedWaitingExit { .. }) {
                    record_pending_status(
                        &data_dir,
                        "queued_running",
                        &bundle.adapter_id,
                        &raw.workspace_id,
                        &raw.session_ref,
                        &bundle.origin_device,
                        &raw.content_digest,
                    );
                }
                persist_snapshot_target(rt, mat_res.snapshot_id.as_deref(), &target_dir);
            }
            continue;
        }

        let handoff_dir = local_ws_dir
            .as_ref()
            .map(|d| d.join(".agentloom").join("handoffs"))
            .unwrap_or_else(|| rt.engine.data_dir().join("handoffs"));
        let uhl_session_id = find_uhl_record_id_for_session(bundle, &raw.session_ref);
        let handoff_filename = format!("agentloom-handoff-{}.jsonl", raw.session_ref);
        let handoff_target = handoff_dir.join(&handoff_filename);
        let data_dir = rt.engine.data_dir().to_path_buf();
        let ledger = load_materialized_ledger(&data_dir).unwrap_or_default();
        if is_handoff_already_delivered(
            &ledger,
            &bundle.origin_device,
            &bundle.adapter_id,
            &raw.session_ref,
            &handoff_target,
            &raw.content_digest,
            &published_at_str,
        ) {
            clear_pending_ledger_entries(&data_dir, &bundle.adapter_id, &raw.session_ref);
            continue;
        }
        let barrier = if overwrite_mode == MaterializeOverwriteMode::Overwrite {
            check_write_barrier(&data_dir, &handoff_target)
        } else {
            WriteBarrierStatus::VerifiedStopped
        };
        let res = materialize_session_jsonl(
            &mut rt.engine,
            MaterializeRequest {
                session_id: uhl_session_id,
                target_dir: handoff_dir.clone(),
                filename: Some(handoff_filename),
                path_rewrites,
                barrier,
            },
        );
        if let Ok(mat_res) = res {
            if let Some(ref written_path) = mat_res.written_path {
                clear_pending_ledger_entries(&data_dir, &bundle.adapter_id, &raw.session_ref);
                let (file_bytes, content_digest) = fs::read(written_path)
                    .map(|b| (b.len() as u64, sha256_prefixed(&b)))
                    .unwrap_or((0, raw.content_digest.clone()));
                let _ = record_materialized_entry(
                    &data_dir,
                    MaterializedLedgerEntry {
                        target_path: written_path.clone(),
                        session_ref: raw.session_ref.clone(),
                        origin_device: bundle.origin_device.clone(),
                        adapter_id: bundle.adapter_id.clone(),
                        workspace_id: raw.workspace_id.clone(),
                        content_digest,
                        file_bytes,
                        format: "uhl_handoff".to_string(),
                        delivery_status: "written_handoff".to_string(),
                        written_at: format_utc_millis(Utc::now()),
                    },
                );
            } else if matches!(mat_res.outcome, ApplyOutcome::QueuedWaitingExit { .. }) {
                record_pending_status(
                    &data_dir,
                    "queued_running",
                    &bundle.adapter_id,
                    &raw.workspace_id,
                    &raw.session_ref,
                    &bundle.origin_device,
                    &raw.content_digest,
                );
            }
            persist_snapshot_target(rt, mat_res.snapshot_id.as_deref(), &handoff_dir);
        }
    }
}

pub(super) fn replay_auto_delivery_for_workspace(rt: &mut DaemonRuntime, workspace_id: &str) {
    let local_device_id = rt.profile.device_id.clone();
    let bundle_ids = rt.engine.store.list_all_bundle_ids().unwrap_or_default();
    let mut matching: Vec<SyncBundle> = Vec::new();
    for bundle_id in bundle_ids {
        let Ok(bytes) = rt.engine.store.read_bundle(&bundle_id) else {
            continue;
        };
        let Ok(bundle) = serde_json::from_slice::<SyncBundle>(&bytes) else {
            continue;
        };
        if bundle.origin_device == local_device_id {
            continue;
        }
        let matches_ws = bundle.workspace_id == workspace_id
            || bundle
                .raw_sessions
                .iter()
                .any(|r| r.workspace_id == workspace_id);
        if matches_ws {
            matching.push(bundle);
        }
    }
    matching.sort_by(|a, b| {
        a.published_at
            .cmp(&b.published_at)
            .then_with(|| a.bundle_id.cmp(&b.bundle_id))
    });
    for bundle in matching {
        let sender = bundle.origin_device.clone();
        apply_auto_delivery_for_bundle(rt, &sender, &bundle);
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
    if pair.delivery.mode == DeliveryMode::LibraryOnly {
        return;
    }
    let bundle_ids = rt.engine.store.list_all_bundle_ids().unwrap_or_default();
    let mut matching: Vec<SyncBundle> = Vec::new();
    for bundle_id in bundle_ids {
        let Ok(bytes) = rt.engine.store.read_bundle(&bundle_id) else {
            continue;
        };
        let Ok(bundle) = serde_json::from_slice::<SyncBundle>(&bytes) else {
            continue;
        };
        if bundle.origin_device == peer_id {
            matching.push(bundle);
        }
    }
    matching.sort_by(|a, b| {
        a.published_at
            .cmp(&b.published_at)
            .then_with(|| a.bundle_id.cmp(&b.bundle_id))
    });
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
    let target_pairs: BTreeSet<(String, String)> = queued
        .iter()
        .map(|e| (e.workspace_id.clone(), e.origin_device.clone()))
        .collect();
    let bundle_ids = rt.engine.store.list_all_bundle_ids().unwrap_or_default();
    let mut matching: Vec<SyncBundle> = Vec::new();
    for bundle_id in bundle_ids {
        let Ok(bytes) = rt.engine.store.read_bundle(&bundle_id) else {
            continue;
        };
        let Ok(bundle) = serde_json::from_slice::<SyncBundle>(&bytes) else {
            continue;
        };
        if bundle.origin_device == local_device_id {
            continue;
        }
        let matches_target = target_pairs
            .contains(&(bundle.workspace_id.clone(), bundle.origin_device.clone()))
            || bundle.raw_sessions.iter().any(|r| {
                target_pairs.contains(&(r.workspace_id.clone(), bundle.origin_device.clone()))
            });
        if matches_target {
            matching.push(bundle);
        }
    }
    matching.sort_by(|a, b| {
        a.published_at
            .cmp(&b.published_at)
            .then_with(|| a.bundle_id.cmp(&b.bundle_id))
    });
    for bundle in matching {
        let sender = bundle.origin_device.clone();
        apply_auto_delivery_for_bundle(rt, &sender, &bundle);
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

fn build_bundle_metadata_index(rt: &DaemonRuntime, bundle_ids: &[String]) -> BundleMetadataIndex {
    let mut index = BundleMetadataIndex::default();

    for bundle_id in bundle_ids {
        let Ok(bytes) = rt.engine.store.read_bundle(bundle_id) else {
            continue;
        };
        let Ok(bundle) = serde_json::from_slice::<SyncBundle>(&bytes) else {
            continue;
        };

        if !is_standalone_workspace_id(&bundle.workspace_id) {
            index
                .devices_by_workspace
                .entry(bundle.workspace_id.clone())
                .or_default()
                .insert(bundle.origin_device.clone());
            let ws_entry = index
                .by_workspace
                .entry(bundle.workspace_id.clone())
                .or_insert_with(|| WorkspaceBundleMeta {
                    workspace_id: bundle.workspace_id.clone(),
                    workspace_name: bundle.workspace_id.clone(),
                    repo_fingerprint: None,
                    origin_devices: BTreeSet::new(),
                    latest_published_at: None,
                });
            ws_entry.origin_devices.insert(bundle.origin_device.clone());
            if ws_entry
                .latest_published_at
                .is_none_or(|prev| bundle.published_at > prev)
            {
                ws_entry.latest_published_at = Some(bundle.published_at);
            }
        }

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

            if !is_standalone_workspace_id(&raw.workspace_id) {
                index
                    .devices_by_workspace
                    .entry(raw.workspace_id.clone())
                    .or_default()
                    .insert(bundle.origin_device.clone());
                let ws_entry = index
                    .by_workspace
                    .entry(raw.workspace_id.clone())
                    .or_insert_with(|| WorkspaceBundleMeta {
                        workspace_id: raw.workspace_id.clone(),
                        workspace_name: raw.workspace_id.clone(),
                        repo_fingerprint: None,
                        origin_devices: BTreeSet::new(),
                        latest_published_at: None,
                    });
                ws_entry.origin_devices.insert(bundle.origin_device.clone());
                if !raw.workspace_name.trim().is_empty()
                    && (ws_entry.workspace_name.is_empty()
                        || ws_entry.workspace_name == ws_entry.workspace_id)
                {
                    ws_entry.workspace_name = raw.workspace_name.clone();
                }
                if raw.repo_fingerprint.is_some() && ws_entry.repo_fingerprint.is_none() {
                    ws_entry.repo_fingerprint = raw.repo_fingerprint.clone();
                }
                if ws_entry
                    .latest_published_at
                    .is_none_or(|prev| bundle.published_at > prev)
                {
                    ws_entry.latest_published_at = Some(bundle.published_at);
                }
            }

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
