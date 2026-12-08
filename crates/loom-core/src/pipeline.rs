use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use loom_adapter::{
    LogicalRecord, PathRef, ScanLimits, SourceSpec, SqliteReadMode, SqliteSliceBlock, TextCursor,
    TextLogBlock, WorkspaceAssetBlock, parse_adapter_yaml, resolve_path_ref,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::catalog::BatchPublishMeta;
use crate::engine::LoomEngine;
use crate::env_coord::{EnvCoordinator, WorkspaceEnvFingerprint, WorkspaceSyncMode};
use crate::error::{CoreError, Result};
use crate::event_bus::LoomEventKind;
use crate::policy::MeshPolicyStore;
use crate::session_meta::{SessionFileMeta, inspect_jsonl_session_file};
use crate::store::{CaptureQuality, CheckpointManifest, sha256_prefixed};
use crate::uhl::{UhlBatch, format_utc_millis, seal_uhl_record};

pub const SYNC_BUNDLE_VERSION: u16 = 1;
const MAX_RAW_SESSION_BYTES: usize = 4 * 1024 * 1024;
const SESSION_MAX_RECORD_BYTES: usize = 8 * 1024 * 1024;
const SESSION_MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const SESSION_MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
const FALLBACK_LINE_PREVIEW_BYTES: usize = 4096;

fn session_capture_limits() -> ScanLimits {
    ScanLimits {
        max_depth: 16,
        max_files: 10_000,
        max_total_bytes: SESSION_MAX_TOTAL_BYTES,
        max_file_bytes: SESSION_MAX_FILE_BYTES,
        max_record_bytes: SESSION_MAX_RECORD_BYTES,
        max_records: 20_000,
        max_duration: Duration::from_secs(10),
    }
}

fn collect_resilient_jsonl_fallback(
    abs_path: &Path,
    source_id: &str,
    path_ref: &PathRef,
    file_meta: Option<&SessionFileMeta>,
    prev_cursor: Option<&TextCursor>,
) -> Option<(Vec<LogicalRecord>, TextCursor)> {
    let meta = fs::metadata(abs_path).ok()?;
    let file_len = meta.len();
    let start_offset = prev_cursor
        .filter(|c| c.offset <= file_len)
        .map(|c| c.offset)
        .unwrap_or(0);
    if start_offset >= file_len {
        return None;
    }
    let mut file = fs::File::open(abs_path).ok()?;
    file.seek(SeekFrom::Start(start_offset)).ok()?;
    let mut reader = BufReader::new(file);
    let mut buf = Vec::new();
    let mut offset = start_offset;
    let mut record_index = prev_cursor
        .filter(|c| c.offset == start_offset)
        .map(|c| c.record_index)
        .unwrap_or(0);
    let session_id = file_meta.map(|m| m.session_id.clone()).unwrap_or_else(|| {
        sanitize_ref(
            path_ref
                .segments()
                .last()
                .map(String::as_str)
                .unwrap_or("session"),
        )
    });
    let mut records = Vec::new();

    while records.len() < 4000 {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf).ok()?;
        if n == 0 {
            break;
        }
        let line_offset = offset;
        offset = offset.saturating_add(n as u64);
        let trimmed = String::from_utf8_lossy(&buf);
        let clean = trimmed.trim();
        if clean.is_empty() {
            continue;
        }
        let preview: String = if clean.len() > FALLBACK_LINE_PREVIEW_BYTES {
            let mut end = FALLBACK_LINE_PREVIEW_BYTES.min(clean.len());
            while end > 0 && !clean.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}... [truncated {} bytes]", &clean[..end], clean.len())
        } else {
            clean.to_string()
        };
        let digest = sha256_prefixed(preview.as_bytes());
        let record_id = format!("rec_{}_{}", record_index, &digest[7..15]);
        records.push(LogicalRecord {
            record_id,
            source_id: source_id.to_string(),
            session_id: session_id.clone(),
            role: None,
            text: preview,
            timestamp: file_meta.map(|m| m.updated_at.clone()),
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
            content_digest: digest,
        });
        record_index += 1;
        let _ = line_offset;
    }
    if records.is_empty() {
        return None;
    }
    let next_cursor = TextCursor {
        source_id: source_id.to_string(),
        path_ref: path_ref.clone(),
        file_identity: format!("fallback:{file_len}"),
        generation: prev_cursor.map(|c| c.generation).unwrap_or(0),
        offset,
        record_index,
        prefix_digest: sha256_prefixed(b"fallback"),
        prefix_len: 0,
        context_digest: sha256_prefixed(b"fallback"),
        context_len: 0,
        observed_shapes: BTreeMap::new(),
    };
    Some((records, next_cursor))
}

fn default_bundle_version() -> u16 {
    SYNC_BUNDLE_VERSION
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawSessionPayload {
    pub session_ref: String,
    pub workspace_id: String,
    pub workspace_name: String,
    #[serde(default)]
    pub workspace_path: Option<String>,
    #[serde(default)]
    pub repo_fingerprint: Option<String>,
    pub relative_filename: String,
    #[serde(default)]
    pub relative_path: Vec<String>,
    pub raw_jsonl: String,
    #[serde(default)]
    pub raw_truncated: bool,
    pub content_digest: String,
    #[serde(default)]
    pub turn_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterializedLedgerEntry {
    pub target_path: String,
    pub session_ref: String,
    pub origin_device: String,
    pub adapter_id: String,
    pub workspace_id: String,
    pub content_digest: String,
    pub file_bytes: u64,
    pub format: String,
    pub delivery_status: String,
    pub written_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBundle {
    #[serde(default = "default_bundle_version")]
    pub version: u16,
    pub bundle_id: String,
    pub workspace_id: String,
    pub checkpoint_ref: String,
    pub adapter_id: String,
    pub origin_device: String,
    pub published_at: DateTime<Utc>,
    pub manifest: CheckpointManifest,
    pub uhl_batch: UhlBatch,
    #[serde(default)]
    pub env_fingerprint: Option<WorkspaceEnvFingerprint>,
    #[serde(default)]
    pub raw_sessions: Vec<RawSessionPayload>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSummary {
    pub workspace_id: String,
    pub adapter_id: String,
    pub checkpoint_ref: String,
    pub captured_records: usize,
    pub uhl_record_count: usize,
    pub outbox_bundle_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestSummary {
    pub ingested_files: usize,
    pub skipped_already_ingested: usize,
    pub rejected_files: usize,
    pub materialized_records: usize,
    pub ingested_checkpoints: Vec<String>,
}

pub struct SyncPipeline;

impl SyncPipeline {
    pub fn capture_adapter(
        engine: &mut LoomEngine,
        workspace_id: &str,
        adapter_id: &str,
        device_id: &str,
        sync_mode: WorkspaceSyncMode,
        workspace_dir: Option<&Path>,
    ) -> Result<CaptureSummary> {
        let entry = engine
            .active_adapters()
            .get(adapter_id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound(format!("active adapter {adapter_id} not found")))?;
        let parsed = parse_adapter_yaml(&entry.config_yaml)?;
        let sync_scope = engine.adapter_scope(adapter_id).cloned();
        let limits = session_capture_limits();
        let mut cursors = load_cursors(engine.data_dir())?;
        let materialized_ledger = load_materialized_ledger(engine.data_dir())?;
        let mut all_records: Vec<LogicalRecord> = Vec::new();
        let mut session_meta_map: BTreeMap<String, SessionFileMeta> = BTreeMap::new();
        let mut raw_session_sources: BTreeMap<String, (String, Vec<String>, PathBuf)> =
            BTreeMap::new();
        let mut asset_count: usize = 0;

        for (source_id, spec) in &parsed.document.sources {
            match spec {
                SourceSpec::TextLog(text_spec) => {
                    let Some(binding) = engine.root_binding(&text_spec.root_id).cloned() else {
                        continue;
                    };
                    let matched_files =
                        find_matching_files(&binding.local_directory, &text_spec.glob, &limits)?;
                    for (rel_segments, abs_path) in matched_files {
                        if is_materialized_echo(&materialized_ledger, &abs_path) {
                            continue;
                        }
                        let file_meta = inspect_jsonl_session_file(&abs_path);
                        if let Some(ref fm) = file_meta
                            && let Some(ref scope) = sync_scope
                            && !scope.allows(&fm.workspace_id, &fm.session_id, fm.is_standalone)
                        {
                            continue;
                        }
                        let cursor_key =
                            format!("{adapter_id}:{source_id}:{}", rel_segments.join("/"));
                        let rel_filename = rel_segments
                            .last()
                            .cloned()
                            .unwrap_or_else(|| "session.jsonl".to_string());
                        let path_ref = PathRef::new(text_spec.root_id.clone(), rel_segments)?;
                        let prev_cursor = cursors.get(&cursor_key);
                        let is_jsonl = abs_path
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("jsonl"))
                            || matches!(text_spec.encoding, loom_adapter::TextEncoding::Jsonl)
                            || file_meta.is_some();
                        let collected = match TextLogBlock::collect(
                            &abs_path,
                            &path_ref,
                            source_id,
                            text_spec,
                            &limits,
                            prev_cursor,
                        ) {
                            Ok((capture, next_cursor)) => Some((capture.records, next_cursor)),
                            Err(_) if is_jsonl => collect_resilient_jsonl_fallback(
                                &abs_path,
                                source_id,
                                &path_ref,
                                file_meta.as_ref(),
                                prev_cursor,
                            ),
                            Err(_) => None,
                        };
                        if let Some((mut records, next_cursor)) = collected {
                            cursors.insert(cursor_key, next_cursor);
                            let captured_session_key = if let Some(fm) = file_meta {
                                let sid = fm.session_id.clone();
                                for rec in &mut records {
                                    rec.session_id = sid.clone();
                                }
                                session_meta_map.insert(sid.clone(), fm);
                                Some(sid)
                            } else {
                                records.first().map(|r| r.session_id.clone())
                            };
                            if is_jsonl
                                && !records.is_empty()
                                && let Some(sid) = captured_session_key
                            {
                                raw_session_sources.insert(
                                    sid,
                                    (rel_filename, path_ref.segments().to_vec(), abs_path.clone()),
                                );
                            }
                            all_records.extend(records);
                        }
                    }
                }
                SourceSpec::SqliteSlice(sql_spec) => {
                    let Some(binding) = engine.root_binding(sql_spec.path.root_id()).cloned()
                    else {
                        continue;
                    };
                    let path_ref = PathRef::new(
                        sql_spec.path.root_id().to_string(),
                        sql_spec.path.segments().to_vec(),
                    )?;
                    let resolved = resolve_path_ref(&binding.local_directory, &path_ref)?;
                    if resolved.exists()
                        && let Ok(capture) = SqliteSliceBlock::collect(
                            &resolved,
                            source_id,
                            &sql_spec.tables,
                            &limits,
                            SqliteReadMode::Direct,
                        )
                    {
                        all_records.extend(capture.records);
                    }
                }
                SourceSpec::WorkspaceAssets(asset_spec) => {
                    if sync_mode == WorkspaceSyncMode::HistoryOnly {
                        continue;
                    }
                    let Some(binding) = engine.root_binding(asset_spec.base.root_id()).cloned()
                    else {
                        continue;
                    };
                    if let Ok(capture) = WorkspaceAssetBlock::collect(
                        &binding.local_directory,
                        source_id,
                        asset_spec,
                        &limits,
                    ) {
                        asset_count += capture.assets.len();
                    }
                }
            }
        }
        save_cursors(engine.data_dir(), &cursors)?;

        if all_records.is_empty() && asset_count == 0 {
            return Ok(CaptureSummary {
                workspace_id: workspace_id.to_string(),
                adapter_id: adapter_id.to_string(),
                checkpoint_ref: String::new(),
                captured_records: 0,
                uhl_record_count: 0,
                outbox_bundle_id: None,
            });
        }

        let now = Utc::now();
        let mut by_session: BTreeMap<String, Vec<LogicalRecord>> = BTreeMap::new();
        for rec in &all_records {
            by_session
                .entry(rec.session_id.clone())
                .or_default()
                .push(rec.clone());
        }

        let mut by_workspace: BTreeMap<String, Vec<(String, Vec<LogicalRecord>)>> = BTreeMap::new();
        for (session_id, recs) in by_session {
            let file_meta = session_meta_map.get(&session_id);
            let is_standalone = file_meta.map(|m| m.is_standalone).unwrap_or(false);
            let effective_ws = file_meta
                .filter(|m| !m.is_standalone && !m.workspace_id.is_empty())
                .map(|m| sanitize_ref(&m.workspace_id))
                .unwrap_or_else(|| workspace_id.to_string());
            if let Some(ref scope) = sync_scope
                && !scope.allows(&effective_ws, &session_id, is_standalone)
            {
                continue;
            }
            by_workspace
                .entry(effective_ws)
                .or_default()
                .push((session_id, recs));
        }

        if by_workspace.is_empty() && asset_count == 0 {
            return Ok(CaptureSummary {
                workspace_id: workspace_id.to_string(),
                adapter_id: adapter_id.to_string(),
                checkpoint_ref: String::new(),
                captured_records: 0,
                uhl_record_count: 0,
                outbox_bundle_id: None,
            });
        }
        if by_workspace.is_empty() {
            by_workspace.insert(workspace_id.to_string(), Vec::new());
        }

        let mut last_checkpoint_ref = String::new();
        let mut last_bundle_id: Option<String> = None;
        let mut total_captured_records = 0usize;
        let mut total_uhl_records = 0usize;

        for (ws_key, ws_sessions) in by_workspace {
            let ws_records_count: usize = ws_sessions.iter().map(|(_, r)| r.len()).sum();
            total_captured_records += ws_records_count;
            let seed_bytes = serde_jcs::to_vec(&(&ws_key, &ws_sessions))
                .map_err(|err| CoreError::InvalidInput(err.to_string()))?;
            let batch_hash = sha256_prefixed(&seed_bytes);
            let short_hash = &batch_hash[7..19];
            let checkpoint_ref = format!("cp_{}_{}", now.format("%Y%m%d%H%M%S"), short_hash);
            let bundle_id = format!("{ws_key}__{adapter_id}__{checkpoint_ref}");

            let mut uhl_records = Vec::new();
            let mut frontier = Vec::new();
            let mut required_refs = Vec::new();
            let mut raw_sessions = Vec::new();

            for (session_id, recs) in &ws_sessions {
                let file_meta = session_meta_map.get(session_id);
                let raw_session_bytes = serde_jcs::to_vec(recs)
                    .map_err(|err| CoreError::InvalidInput(err.to_string()))?;
                let obj_digest = engine.store.put_object(&raw_session_bytes)?;
                required_refs.push(obj_digest);
                let last_rec = recs.last().expect("non-empty session");
                let goal_text: String = file_meta
                    .map(|m| m.title.clone())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| {
                        recs.first()
                            .map(|r| r.text.chars().take(240).collect())
                            .unwrap_or_else(|| "Captured session progress".into())
                    });
                let decisions: Vec<Value> = if let Some(fm) = file_meta
                    && !fm.highlights.is_empty()
                {
                    fm.highlights
                        .iter()
                        .enumerate()
                        .map(|(idx, line)| {
                            json!({
                                "text": line,
                                "provenance": {
                                    "sourceRef": format!("hl_{idx}_{}", &last_rec.content_digest[7..15]),
                                    "origin": "observed",
                                    "completeness": "complete"
                                }
                            })
                        })
                        .collect()
                } else {
                    recs.iter()
                        .rev()
                        .take(5)
                        .map(|r| {
                            let snippet: String = r.text.chars().take(200).collect();
                            json!({
                                "text": format!("[{}] {}", r.role.as_deref().unwrap_or("unknown"), snippet),
                                "provenance": {
                                    "sourceRef": format!("rec_{}", &r.content_digest[7..19]),
                                    "origin": "observed",
                                    "completeness": "complete"
                                }
                            })
                        })
                        .collect()
                };

                let digest_rec = seal_uhl_record(json!({
                    "kind": "SessionDigest",
                    "version": "1.0",
                    "workspaceId": ws_key,
                    "checkpointRef": checkpoint_ref,
                    "derivation": {
                        "recipeId": "agentloom.core.uhl",
                        "recipeVersion": "1.0.0",
                        "policyRef": format!("pol_{adapter_id}")
                    },
                    "completeness": "complete",
                    "provenance": [{
                        "sourceRef": format!("adapter_{adapter_id}"),
                        "origin": "observed",
                        "completeness": "complete"
                    }],
                    "sessionRef": sanitize_ref(session_id),
                    "branchHeads": [{
                        "branchRef": format!("dev_{}", sanitize_ref(device_id)),
                        "eventRef": sanitize_ref(&last_rec.record_id),
                        "provenance": {
                            "sourceRef": format!("adapter_{adapter_id}"),
                            "origin": "observed",
                            "completeness": "complete"
                        }
                    }],
                    "goal": {
                        "text": goal_text,
                        "provenance": {
                            "sourceRef": format!("adapter_{adapter_id}"),
                            "origin": "observed",
                            "completeness": "complete"
                        }
                    },
                    "decisions": decisions,
                    "taskRefs": [],
                    "evidence": [],
                    "unresolved": [],
                    "privacyLabels": ["workspace"]
                }))?;
                frontier.push(
                    digest_rec
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                );
                uhl_records.push(digest_rec);
                if let Some((rel_filename, rel_path, src_path)) =
                    raw_session_sources.get(session_id)
                    && let Ok(Some(raw_payload)) = build_raw_session_payload(
                        src_path,
                        rel_filename,
                        rel_path,
                        &ws_key,
                        session_id,
                        file_meta,
                        recs.len(),
                    )
                {
                    raw_sessions.push(raw_payload);
                }
            }

            let env_fingerprint = if sync_mode != WorkspaceSyncMode::HistoryOnly {
                workspace_dir
                    .and_then(|dir| EnvCoordinator::fingerprint_workspace(&ws_key, dir).ok())
            } else {
                None
            };

            let manifest = CheckpointManifest {
                checkpoint_ref: checkpoint_ref.clone(),
                workspace_id: ws_key.clone(),
                parent_checkpoints: vec![],
                branch_id: format!("dev-{}", sanitize_ref(device_id)),
                capture_quality: CaptureQuality::Observed,
                session_frontier: frontier,
                required_refs,
                optional_refs: vec![],
                env_fingerprint_ref: env_fingerprint.as_ref().map(|e| e.combined_digest.clone()),
                created_at: now,
            };
            engine.store.put_manifest(&manifest)?;

            let uhl_batch = UhlBatch {
                workspace_id: ws_key.clone(),
                checkpoint_ref: checkpoint_ref.clone(),
                records: uhl_records,
            };
            engine.catalog.publish_uhl_batch(
                &uhl_batch,
                &BatchPublishMeta {
                    adapter_id: adapter_id.to_string(),
                    device_id: device_id.to_string(),
                    published_at: now,
                },
            )?;

            let uhl_count = uhl_batch.records.len();
            total_uhl_records += uhl_count;
            let bundle = SyncBundle {
                version: 1,
                bundle_id: bundle_id.clone(),
                workspace_id: ws_key.clone(),
                checkpoint_ref: checkpoint_ref.clone(),
                adapter_id: adapter_id.to_string(),
                origin_device: device_id.to_string(),
                published_at: now,
                manifest,
                uhl_batch,
                env_fingerprint,
                raw_sessions,
            };
            let bundle_bytes = serde_json::to_vec(&bundle)?;
            engine
                .store
                .write_outbox_bundle(&bundle_id, &bundle_bytes)?;
            engine.event_bus.publish(
                LoomEventKind::CheckpointPublished,
                Some(ws_key.clone()),
                Some(adapter_id.to_string()),
                format!("captured {ws_records_count} records -> {checkpoint_ref}"),
                false,
            );
            last_checkpoint_ref = checkpoint_ref;
            last_bundle_id = Some(bundle_id);
        }

        Ok(CaptureSummary {
            workspace_id: workspace_id.to_string(),
            adapter_id: adapter_id.to_string(),
            checkpoint_ref: last_checkpoint_ref,
            captured_records: total_captured_records,
            uhl_record_count: total_uhl_records,
            outbox_bundle_id: last_bundle_id,
        })
    }

    pub fn bundle_session_refs(bundle: &SyncBundle) -> Vec<String> {
        bundle
            .uhl_batch
            .records
            .iter()
            .filter_map(|rec| {
                rec.get("sessionRef")
                    .and_then(Value::as_str)
                    .or_else(|| rec.get("id").and_then(Value::as_str))
                    .map(ToString::to_string)
            })
            .collect()
    }

    pub fn bundle_allowed_outbound(
        policies: &MeshPolicyStore,
        local_id: &str,
        target_peer_id: &str,
        bundle: &SyncBundle,
    ) -> bool {
        let refs = Self::bundle_session_refs(bundle);
        if refs.is_empty() {
            return policies.allows_record_outbound(
                local_id,
                target_peer_id,
                &bundle.origin_device,
                &bundle.adapter_id,
                &bundle.workspace_id,
                None,
            );
        }
        refs.iter().any(|sref| {
            policies.allows_record_outbound(
                local_id,
                target_peer_id,
                &bundle.origin_device,
                &bundle.adapter_id,
                &bundle.workspace_id,
                Some(sref.as_str()),
            )
        })
    }

    pub fn filter_bundle_for_inbound_catalog(
        policies: &MeshPolicyStore,
        local_id: &str,
        sender_peer_id: &str,
        bundle: &SyncBundle,
    ) -> Option<UhlBatch> {
        let filtered_records: Vec<Value> = bundle
            .uhl_batch
            .records
            .iter()
            .filter(|rec| {
                let sref = rec
                    .get("sessionRef")
                    .and_then(Value::as_str)
                    .or_else(|| rec.get("id").and_then(Value::as_str));
                policies.allows_record_inbound_for_catalog(
                    local_id,
                    sender_peer_id,
                    &bundle.origin_device,
                    &bundle.adapter_id,
                    &bundle.workspace_id,
                    sref,
                )
            })
            .cloned()
            .collect();
        if filtered_records.is_empty() {
            return None;
        }
        Some(UhlBatch {
            workspace_id: bundle.uhl_batch.workspace_id.clone(),
            checkpoint_ref: bundle.uhl_batch.checkpoint_ref.clone(),
            records: filtered_records,
        })
    }

    pub fn ingest_bundle_bytes_with_policy(
        engine: &mut LoomEngine,
        local_id: &str,
        sender_peer_id: &str,
        bytes: &[u8],
    ) -> Result<(Option<SyncBundle>, bool)> {
        let bundle: SyncBundle = serde_json::from_slice(bytes)?;
        bundle.uhl_batch.validate()?;
        let policies = engine.mesh_policies().clone();
        let link = policies.effective_pair(local_id, sender_peer_id);
        let filtered_batch =
            Self::filter_bundle_for_inbound_catalog(&policies, local_id, sender_peer_id, &bundle);
        let store_for_relay = filtered_batch.is_none()
            && bundle.origin_device != local_id
            && link.relay_enabled
            && link.inbound_for(local_id).enabled;

        if filtered_batch.is_none() && !store_for_relay {
            return Ok((None, true));
        }

        let mut seen = load_ingested_set(engine.data_dir())?;
        let already_seen = seen.contains(&bundle.bundle_id);
        if !already_seen {
            engine.store.write_inbox_bundle(&bundle.bundle_id, bytes)?;
            engine.store.put_manifest(&bundle.manifest)?;
            seen.insert(bundle.bundle_id.clone());
            save_ingested_set(engine.data_dir(), &seen)?;
        }

        if let Some(batch) = filtered_batch {
            engine.catalog.publish_uhl_batch(
                &batch,
                &BatchPublishMeta {
                    adapter_id: bundle.adapter_id.clone(),
                    device_id: bundle.origin_device.clone(),
                    published_at: bundle.published_at,
                },
            )?;
            if !already_seen {
                engine.event_bus.publish(
                    LoomEventKind::HandoffUpdated,
                    Some(bundle.workspace_id.clone()),
                    Some(bundle.adapter_id.clone()),
                    format!(
                        "synced {} from {} at {}",
                        bundle.checkpoint_ref,
                        bundle.origin_device,
                        format_utc_millis(bundle.published_at)
                    ),
                    false,
                );
            }
        }
        if already_seen {
            Ok((None, false))
        } else {
            Ok((Some(bundle), false))
        }
    }

    pub fn reconcile_catalog_with_policies(
        engine: &mut LoomEngine,
        local_id: &str,
    ) -> Result<usize> {
        let policies = engine.mesh_policies().clone();
        let all_ids = engine.store.list_all_bundle_ids()?;
        let mut batches: Vec<(UhlBatch, BatchPublishMeta)> = Vec::new();
        for bundle_id in all_ids {
            let Ok(bytes) = engine.store.read_bundle(&bundle_id) else {
                continue;
            };
            let Ok(bundle) = serde_json::from_slice::<SyncBundle>(&bytes) else {
                continue;
            };
            let sender = bundle.origin_device.clone();
            if let Some(filtered) =
                Self::filter_bundle_for_inbound_catalog(&policies, local_id, &sender, &bundle)
            {
                batches.push((
                    filtered,
                    BatchPublishMeta {
                        adapter_id: bundle.adapter_id,
                        device_id: bundle.origin_device,
                        published_at: bundle.published_at,
                    },
                ));
            }
        }
        let count = batches.len();
        engine.catalog.rebuild_from_batches(&batches)?;
        Ok(count)
    }

    pub fn ingest_bundle_bytes(
        engine: &mut LoomEngine,
        bytes: &[u8],
    ) -> Result<Option<SyncBundle>> {
        let bundle: SyncBundle = serde_json::from_slice(bytes)?;
        let mut seen = load_ingested_set(engine.data_dir())?;
        if seen.contains(&bundle.bundle_id) {
            return Ok(None);
        }
        bundle.uhl_batch.validate()?;
        engine.store.write_inbox_bundle(&bundle.bundle_id, bytes)?;
        engine.store.put_manifest(&bundle.manifest)?;
        engine.catalog.publish_uhl_batch(
            &bundle.uhl_batch,
            &BatchPublishMeta {
                adapter_id: bundle.adapter_id.clone(),
                device_id: bundle.origin_device.clone(),
                published_at: bundle.published_at,
            },
        )?;
        seen.insert(bundle.bundle_id.clone());
        save_ingested_set(engine.data_dir(), &seen)?;
        engine.event_bus.publish(
            LoomEventKind::HandoffUpdated,
            Some(bundle.workspace_id.clone()),
            Some(bundle.adapter_id.clone()),
            format!(
                "synced {} from {} at {}",
                bundle.checkpoint_ref,
                bundle.origin_device,
                format_utc_millis(bundle.published_at)
            ),
            false,
        );
        Ok(Some(bundle))
    }

    pub fn ingest_inbox(engine: &mut LoomEngine) -> Result<IngestSummary> {
        let mut seen = load_ingested_set(engine.data_dir())?;
        let inbox = engine.store.inbox_dir();
        let mut ingested_files = 0usize;
        let mut skipped_already_ingested = 0usize;
        let mut rejected_files = 0usize;
        let mut materialized_records = 0usize;
        let mut ingested_checkpoints = Vec::new();

        let mut entries: Vec<PathBuf> = fs::read_dir(&inbox)?
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|s| s.ends_with(".loom.json"))
            })
            .collect();
        entries.sort();

        for path in entries {
            let Ok(bytes) = fs::read(&path) else {
                rejected_files += 1;
                continue;
            };
            let Ok(bundle) = serde_json::from_slice::<SyncBundle>(&bytes) else {
                rejected_files += 1;
                continue;
            };
            if seen.contains(&bundle.bundle_id) {
                skipped_already_ingested += 1;
                continue;
            }
            if bundle.uhl_batch.validate().is_err() {
                rejected_files += 1;
                continue;
            }
            engine.store.put_manifest(&bundle.manifest)?;
            engine.catalog.publish_uhl_batch(
                &bundle.uhl_batch,
                &BatchPublishMeta {
                    adapter_id: bundle.adapter_id.clone(),
                    device_id: bundle.origin_device.clone(),
                    published_at: bundle.published_at,
                },
            )?;
            materialized_records += bundle.uhl_batch.records.len();
            ingested_checkpoints.push(bundle.checkpoint_ref.clone());
            ingested_files += 1;
            seen.insert(bundle.bundle_id.clone());
            engine.event_bus.publish(
                LoomEventKind::HandoffUpdated,
                Some(bundle.workspace_id.clone()),
                Some(bundle.adapter_id.clone()),
                format!(
                    "ingested {} from {}",
                    bundle.checkpoint_ref, bundle.origin_device
                ),
                false,
            );
        }
        save_ingested_set(engine.data_dir(), &seen)?;
        Ok(IngestSummary {
            ingested_files,
            skipped_already_ingested,
            rejected_files,
            materialized_records,
            ingested_checkpoints,
        })
    }
}

fn find_matching_files(
    root: &Path,
    glob: &loom_adapter::GlobPattern,
    limits: &ScanLimits,
) -> Result<Vec<(Vec<String>, PathBuf)>> {
    let mut matches = Vec::new();
    let mut visited = 0usize;
    for entry in WalkDir::new(root)
        .follow_links(false)
        .max_depth(limits.max_depth)
    {
        let Ok(entry) = entry else {
            continue;
        };
        visited += 1;
        if visited > limits.max_files {
            break;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let segments: Vec<String> = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str().map(ToString::to_string))
            .collect();
        if !segments.is_empty() && glob.matches(&segments) {
            matches.push((segments, entry.path().to_path_buf()));
        }
    }
    matches.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(matches)
}

pub(crate) fn sanitize_ref(raw: &str) -> String {
    let mut out: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .take(96)
        .collect();
    if out.is_empty() || !out.as_bytes()[0].is_ascii_alphanumeric() {
        out.insert(0, 'r');
    }
    out
}

fn load_cursors(data_dir: &Path) -> Result<BTreeMap<String, TextCursor>> {
    let path = data_dir.join("capture-cursors.json");
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn save_cursors(data_dir: &Path, cursors: &BTreeMap<String, TextCursor>) -> Result<()> {
    let path = data_dir.join("capture-cursors.json");
    let tmp = data_dir.join(format!(".cursors.tmp.{}", Uuid::new_v4()));
    fs::write(&tmp, serde_json::to_vec_pretty(cursors)?)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn load_ingested_set(data_dir: &Path) -> Result<BTreeSet<String>> {
    let path = data_dir.join("ingested-bundles.json");
    if !path.exists() {
        return Ok(BTreeSet::new());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn save_ingested_set(data_dir: &Path, set: &BTreeSet<String>) -> Result<()> {
    let path = data_dir.join("ingested-bundles.json");
    let tmp = data_dir.join(format!(".ingested.tmp.{}", Uuid::new_v4()));
    fs::write(&tmp, serde_json::to_vec_pretty(set)?)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn load_materialized_ledger(data_dir: &Path) -> Result<Vec<MaterializedLedgerEntry>> {
    let path = data_dir.join("materialized-ledger.json");
    if !path.exists() {
        return Ok(Vec::new());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

pub fn save_materialized_ledger(
    data_dir: &Path,
    entries: &[MaterializedLedgerEntry],
) -> Result<()> {
    fs::create_dir_all(data_dir)?;
    let path = data_dir.join("materialized-ledger.json");
    let tmp = data_dir.join(format!(".materialized-ledger.tmp.{}", Uuid::new_v4()));
    fs::write(&tmp, serde_json::to_vec_pretty(entries)?)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn record_materialized_entry(data_dir: &Path, entry: MaterializedLedgerEntry) -> Result<()> {
    let mut entries = load_materialized_ledger(data_dir)?;
    let target_path = Path::new(&entry.target_path);
    entries.retain(|existing| !ledger_paths_match(&existing.target_path, target_path));
    entries.push(entry);
    save_materialized_ledger(data_dir, &entries)
}

fn ledger_paths_match(recorded: &str, candidate: &Path) -> bool {
    let rec_path = Path::new(recorded);
    if rec_path == candidate {
        return true;
    }
    match (fs::canonicalize(rec_path), fs::canonicalize(candidate)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn is_materialized_echo(entries: &[MaterializedLedgerEntry], abs_path: &Path) -> bool {
    let Ok(meta) = fs::metadata(abs_path) else {
        return false;
    };
    let current_len = meta.len();
    let matching: Vec<&MaterializedLedgerEntry> = entries
        .iter()
        .filter(|e| e.file_bytes == current_len && ledger_paths_match(&e.target_path, abs_path))
        .collect();
    if matching.is_empty() {
        return false;
    }
    let Ok(bytes) = fs::read(abs_path) else {
        return false;
    };
    let digest = sha256_prefixed(&bytes);
    matching.iter().any(|e| e.content_digest == digest)
}

fn contains_credential_marker(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    [
        "authorization",
        "cookie",
        "access_token",
        "refresh_token",
        "api_key",
        "password",
        "private_key",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn build_bounded_raw_jsonl(input: &str, cap_bytes: usize) -> (String, bool) {
    let filtered: Vec<&str> = input
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty() && !contains_credential_marker(l))
        .collect();
    if filtered.is_empty() {
        return (String::new(), false);
    }

    let full_len: usize = filtered.iter().map(|l| l.len() + 1).sum();
    if full_len <= cap_bytes {
        let mut out = String::with_capacity(full_len);
        for line in filtered {
            out.push_str(line);
            out.push('\n');
        }
        return (out, false);
    }

    let mut used = 0usize;
    let mut header: Option<&str> = None;
    let first = filtered[0];
    if first.len() < cap_bytes {
        header = Some(first);
        used += first.len() + 1;
    }

    let mut tail_rev: Vec<&str> = Vec::new();
    for &line in filtered[1..].iter().rev() {
        let needed = line.len() + 1;
        if used + needed > cap_bytes {
            break;
        }
        used += needed;
        tail_rev.push(line);
    }
    tail_rev.reverse();

    let mut out = String::with_capacity(used);
    if let Some(h) = header {
        out.push_str(h);
        out.push('\n');
    }
    for line in tail_rev {
        out.push_str(line);
        out.push('\n');
    }
    (out, true)
}

fn build_raw_session_payload(
    abs_path: &Path,
    relative_filename: &str,
    relative_path: &[String],
    ws_key: &str,
    session_id: &str,
    file_meta: Option<&SessionFileMeta>,
    captured_turns: usize,
) -> Result<Option<RawSessionPayload>> {
    let bytes = fs::read(abs_path)?;
    let text = String::from_utf8_lossy(&bytes);
    let (raw_jsonl, raw_truncated) = build_bounded_raw_jsonl(&text, MAX_RAW_SESSION_BYTES);
    if raw_jsonl.is_empty() {
        return Ok(None);
    }
    let content_digest = sha256_prefixed(raw_jsonl.as_bytes());
    let workspace_name = file_meta
        .map(|m| m.workspace_name.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ws_key.to_string());
    let workspace_path = file_meta.and_then(|m| m.workspace_path.clone());
    let repo_fingerprint = file_meta.and_then(|m| m.repo_fingerprint.clone());
    let turn_count = file_meta.map(|m| m.turn_count).unwrap_or(captured_turns);

    Ok(Some(RawSessionPayload {
        session_ref: sanitize_ref(session_id),
        workspace_id: ws_key.to_string(),
        workspace_name,
        workspace_path,
        repo_fingerprint,
        relative_filename: relative_filename.to_string(),
        relative_path: relative_path.to_vec(),
        raw_jsonl,
        raw_truncated,
        content_digest,
        turn_count,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use loom_adapter::{RootBinding, RootKind};

    #[test]
    fn captures_writes_bundle_and_ingests_cleanly_across_two_nodes() {
        let tmp = tempfile::tempdir().unwrap();
        let agent_dir = tmp.path().join("agent-a");
        fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        fs::write(
            agent_dir.join("sessions/chat.jsonl"),
            "{\"record_id\":\"r1\",\"session_id\":\"sess-1\",\"role\":\"user\",\"message\":{\"text\":\"Simple zero-key AgentLoom sync\"}}\n",
        )
        .unwrap();

        let mut engine_a = LoomEngine::open(&tmp.path().join("node-a")).unwrap();
        let mut engine_b = LoomEngine::open(&tmp.path().join("node-b")).unwrap();
        engine_a.bind_root(
            "agentdata",
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: agent_dir,
            },
        );
        let yaml = "version: 1\nkind: Adapter\nid: demo-cli\nroots:\n  agentdata: agentData\nsources:\n  logs:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        engine_a.activate_adapter_yaml(yaml).unwrap();

        let cap = SyncPipeline::capture_adapter(
            &mut engine_a,
            "demo-app",
            "demo-cli",
            "alice-mac",
            WorkspaceSyncMode::HistoryOnly,
            None,
        )
        .unwrap();
        assert_eq!(cap.captured_records, 1);
        let bundle_id = cap.outbox_bundle_id.unwrap();
        let bytes = engine_a.store.read_outbox_bundle(&bundle_id).unwrap();

        let ingested = SyncPipeline::ingest_bundle_bytes(&mut engine_b, &bytes).unwrap();
        assert!(ingested.is_some());
        assert!(
            SyncPipeline::ingest_bundle_bytes(&mut engine_b, &bytes)
                .unwrap()
                .is_none()
        );

        let hits = engine_b
            .catalog
            .search("zero-key", Some("demo-app"), Some("demo-cli"), 10)
            .unwrap();
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn ingests_future_and_legacy_bundle_schemas_gracefully() {
        let tmp = tempfile::tempdir().unwrap();
        let agent_dir = tmp.path().join("agent-a");
        fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        fs::write(
            agent_dir.join("sessions/chat.jsonl"),
            "{\"record_id\":\"r2\",\"session_id\":\"sess-compat\",\"role\":\"user\",\"message\":{\"text\":\"Cross version tolerant bundle\"}}\n",
        )
        .unwrap();

        let mut engine_a = LoomEngine::open(&tmp.path().join("node-a")).unwrap();
        let mut engine_b = LoomEngine::open(&tmp.path().join("node-b")).unwrap();
        let mut engine_c = LoomEngine::open(&tmp.path().join("node-c")).unwrap();
        engine_a.bind_root(
            "agentdata",
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: agent_dir,
            },
        );
        let yaml = "version: 1\nkind: Adapter\nid: compat-cli\nroots:\n  agentdata: agentData\nsources:\n  logs:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        engine_a.activate_adapter_yaml(yaml).unwrap();

        let cap = SyncPipeline::capture_adapter(
            &mut engine_a,
            "compat-ws",
            "compat-cli",
            "dev-newer",
            WorkspaceSyncMode::HistoryOnly,
            None,
        )
        .unwrap();
        let bundle_id = cap.outbox_bundle_id.unwrap();
        let raw_bytes = engine_a.store.read_outbox_bundle(&bundle_id).unwrap();

        let mut future_val: Value = serde_json::from_slice(&raw_bytes).unwrap();
        future_val["version"] = json!(2);
        future_val["futureExtension"] = json!({"compression": "zstd", "hints": ["v2"]});
        let future_bytes = serde_json::to_vec(&future_val).unwrap();
        let ingested_future =
            SyncPipeline::ingest_bundle_bytes(&mut engine_b, &future_bytes).unwrap();
        assert!(ingested_future.is_some());
        assert_eq!(ingested_future.unwrap().version, 2);

        let mut legacy_val: Value = serde_json::from_slice(&raw_bytes).unwrap();
        if let Some(obj) = legacy_val.as_object_mut() {
            obj.remove("version");
            obj.remove("envFingerprint");
        }
        let legacy_bytes = serde_json::to_vec(&legacy_val).unwrap();
        let ingested_legacy =
            SyncPipeline::ingest_bundle_bytes(&mut engine_c, &legacy_bytes).unwrap();
        assert!(ingested_legacy.is_some());
        assert_eq!(ingested_legacy.unwrap().version, SYNC_BUNDLE_VERSION);
    }

    #[test]
    fn selective_adapter_scope_filters_unchecked_workspaces_and_sessions() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let agent_dir = tmp.path().join("my-tool");
        fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        fs::write(
            agent_dir.join("sessions/a.jsonl"),
            concat!(
                "{\"type\":\"session\",\"id\":\"s-keep\",\"cwd\":\"/Users/alice/projects/KeepApp\"}\n",
                "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":\"Keep this workspace\"}}\n"
            ),
        )
        .unwrap();
        fs::write(
            agent_dir.join("sessions/b.jsonl"),
            concat!(
                "{\"type\":\"session\",\"id\":\"s-skip\",\"cwd\":\"/Users/alice/projects/PrivateApp\"}\n",
                "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":\"Do not sync private app\"}}\n"
            ),
        )
        .unwrap();
        fs::write(
            agent_dir.join("sessions/c.jsonl"),
            "{\"session_id\":\"s-solo\",\"role\":\"user\",\"text\":\"Solo checked session\"}\n",
        )
        .unwrap();

        let mut engine = LoomEngine::open(&data_dir).unwrap();
        engine.bind_root(
            "data-my-tool",
            loom_adapter::RootBinding {
                kind: loom_adapter::RootKind::AgentData,
                local_directory: agent_dir,
            },
        );
        let yaml = r#"
version: 1
kind: Adapter
id: my-tool
roots:
  data-my-tool: agentData
sources:
  session-log:
    kind: textLog
    encoding: utf8-lines
    rootId: data-my-tool
    glob:
      - '**'
      - '*.jsonl'
"#;
        engine.activate_adapter_yaml(yaml).unwrap();
        engine
            .set_adapter_scope(crate::engine::AdapterSyncScope {
                adapter_id: "my-tool".into(),
                display_name: Some("My Tool".into()),
                mode: "selected".into(),
                include_workspaces: vec!["keepapp".into()],
                include_sessions: vec!["s-solo".into()],
                include_standalone: false,
            })
            .unwrap();

        let summary = SyncPipeline::capture_adapter(
            &mut engine,
            "default-workspace",
            "my-tool",
            "dev-mac",
            WorkspaceSyncMode::HistoryOnly,
            None,
        )
        .unwrap();
        assert_eq!(summary.uhl_record_count, 2);

        let hits = engine.catalog.search("", None, None, 20).unwrap();
        let ws_ids: BTreeSet<String> = hits.iter().map(|h| h.workspace_id.clone()).collect();
        assert!(ws_ids.contains("keepapp"));
        assert!(ws_ids.contains("default-workspace"));
        assert!(!ws_ids.contains("privateapp"));
        assert!(
            hits.iter()
                .any(|h| h.summary.contains("Keep this workspace"))
        );
        assert!(
            hits.iter()
                .any(|h| h.summary.contains("Solo checked session"))
        );
        assert!(
            !hits
                .iter()
                .any(|h| h.summary.contains("Do not sync private app"))
        );
    }

    #[test]
    fn raw_session_payload_strips_credentials_and_bounds_size_keeping_header_and_tail() {
        let input = concat!(
            "{\"type\":\"session\",\"id\":\"s-hdr\"}\n",
            "{\"role\":\"user\",\"text\":\"Bearer Authorization header line\"}\n",
            "{\"role\":\"user\",\"text\":\"Set-Cookie: sid=demo\"}\n",
            "{\"role\":\"user\",\"text\":\"access_token=abc\"}\n",
            "{\"role\":\"user\",\"text\":\"refresh_token=def\"}\n",
            "{\"role\":\"user\",\"text\":\"api_key=ghi\"}\n",
            "{\"role\":\"user\",\"text\":\"password=jkl\"}\n",
            "{\"role\":\"user\",\"text\":\"private_key=mno\"}\n",
            "{\"role\":\"user\",\"text\":\"first safe turn\"}\n",
            "{\"role\":\"assistant\",\"text\":\"second safe turn\"}\n",
            "{\"role\":\"user\",\"text\":\"latest safe turn\"}\n"
        );
        let (clean, truncated) = build_bounded_raw_jsonl(input, MAX_RAW_SESSION_BYTES);
        assert!(!truncated);
        assert!(clean.contains("s-hdr"));
        assert!(clean.contains("first safe turn"));
        assert!(clean.contains("latest safe turn"));
        for forbidden in [
            "Authorization",
            "Cookie",
            "access_token",
            "refresh_token",
            "api_key",
            "password",
            "private_key",
        ] {
            assert!(!clean.contains(forbidden));
        }

        let small_cap = 90;
        let (bounded, was_truncated) = build_bounded_raw_jsonl(input, small_cap);
        assert!(was_truncated);
        assert!(bounded.len() <= small_cap);
        assert!(bounded.starts_with("{\"type\":\"session\",\"id\":\"s-hdr\"}\n"));
        assert!(bounded.contains("latest safe turn"));
        assert!(!bounded.contains("first safe turn"));
    }

    #[test]
    fn capture_adapter_handles_large_jsonl_lines_over_64kib_and_extreme_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("loom-data");
        let sessions_dir = tmp.path().join("agent-sessions");
        fs::create_dir_all(&sessions_dir).unwrap();

        let big_payload = "x".repeat(700_000);
        let session_path = sessions_dir.join("sess-large.jsonl");
        let line1 = serde_json::json!({
            "type": "session",
            "id": "sess-large",
            "cwd": "/tmp/proj-big",
            "timestamp": "2026-12-08T12:00:00.000Z"
        });
        let line2 = serde_json::json!({
            "type": "message",
            "role": "assistant",
            "content": big_payload,
            "timestamp": "2026-12-08T12:01:00.000Z"
        });
        fs::write(&session_path, format!("{line1}\n{line2}\n")).unwrap();

        let mut engine = LoomEngine::open(&data_dir).unwrap();
        let yaml = r#"version: 1
kind: Adapter
id: demo-large
roots:
  data-large: agentData
sources:
  session-log:
    kind: textLog
    encoding: utf8-lines
    rootId: data-large
    glob:
      - '**'
      - '*.jsonl'
options:
  handoffEnabled: true
"#;
        engine.bind_root(
            "data-large",
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: sessions_dir,
            },
        );
        engine.activate_adapter_yaml(yaml).unwrap();

        let cap = SyncPipeline::capture_adapter(
            &mut engine,
            "default-workspace",
            "demo-large",
            "dev-test",
            WorkspaceSyncMode::HistoryOnly,
            None,
        )
        .unwrap();
        assert_eq!(cap.captured_records, 2);
        assert!(cap.outbox_bundle_id.is_some());
    }
}
