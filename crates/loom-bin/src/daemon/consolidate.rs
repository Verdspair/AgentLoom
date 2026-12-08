use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use axum::Json;
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use loom_core::apply::{ApplyOutcome, ApplyPlan, WriteBarrierStatus};
use loom_core::event_bus::LoomEventKind;
use loom_core::materialize::{
    MaterializeFormat, MaterializeOverwriteMode, MaterializeRequest, NativeMaterializeRequest,
    build_deterministic_consolidated_markdown, materialize_native_session_jsonl,
    materialize_session_jsonl,
};
use loom_core::pipeline::SyncBundle;
use loom_core::policy::{AiConsolidateMode, OverwriteStrategy};
use loom_core::session_meta::{detect_git_origin_fingerprint, sanitize_workspace_slug};
use loom_core::uhl::{RefinementRequest, format_utc_millis, request_openai_refinement};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::delivery::{
    BundleMetadataIndex, adapter_local_dir, build_workspace_path_rewrites, check_write_barrier,
    clear_pending_ledger_entries, clear_pending_workspace_ai_review,
    find_uhl_record_id_for_session, get_or_build_bundle_metadata_index, persist_snapshot_target,
    record_pending_status, resolve_adapter_display_name, resolve_device_display_name,
    resolve_local_workspace_dir, resolve_target_adapter_dir,
};
use super::{AppState, DaemonRuntime};
use crate::state_io::normalize_user_path;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ConsolidatePayload {
    pub strategy: OverwriteStrategy,
    #[serde(default)]
    pub baseline_device_id: Option<String>,
    #[serde(default)]
    pub ai_mode: Option<AiConsolidateMode>,
    #[serde(default)]
    pub target_dir: Option<String>,
    #[serde(default)]
    pub target_adapter_id: Option<String>,
    #[serde(default)]
    pub format: Option<MaterializeFormat>,
    #[serde(default)]
    pub overwrite_mode: Option<MaterializeOverwriteMode>,
    #[serde(default)]
    pub custom_markdown: Option<String>,
    #[serde(default)]
    pub custom_jsonl: Option<String>,
    #[serde(default)]
    pub session_ref: Option<String>,
}

pub(super) struct ContextEntryRow {
    pub device_id: String,
    pub device_name: String,
    pub adapter_id: String,
    pub agent_label: String,
    pub session_ref: String,
    pub record_id: String,
    pub title: String,
    pub summary: String,
    pub highlights: Vec<String>,
    pub updated_at: String,
    pub has_raw_native: bool,
    pub source_workspace_path: Option<String>,
}

pub(super) struct MarkdownWriteResult {
    pub written_path: Option<String>,
    pub snapshot_id: Option<String>,
    pub outcome: ApplyOutcome,
}

pub(super) fn collect_workspace_context_entries(
    rt: &DaemonRuntime,
    workspace_id: &str,
    bundle_index: &BundleMetadataIndex,
) -> Vec<ContextEntryRow> {
    let hits = rt
        .engine
        .catalog
        .search("", Some(workspace_id), None, 200)
        .unwrap_or_default();

    let mut deduped: BTreeMap<(String, String, String), ContextEntryRow> = BTreeMap::new();
    for h in hits {
        let uhl_rec = rt
            .engine
            .catalog
            .get_uhl_record(&h.workspace_id, &h.checkpoint_ref, &h.kind, &h.record_id)
            .ok()
            .flatten();
        let session_ref = uhl_rec
            .as_ref()
            .and_then(|r| r.get("sessionRef").and_then(Value::as_str))
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .or_else(|| bundle_index.by_record_id.get(&h.record_id).cloned())
            .unwrap_or_else(|| h.record_id.clone());
        let title = uhl_rec
            .as_ref()
            .and_then(|r| r.pointer("/goal/text").and_then(Value::as_str))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&h.summary)
            .to_string();
        let highlights: Vec<String> = uhl_rec
            .as_ref()
            .and_then(|r| r.get("decisions").and_then(Value::as_array))
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        item.get("text")
                            .and_then(Value::as_str)
                            .or_else(|| item.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string)
                    })
                    .take(8)
                    .collect()
            })
            .unwrap_or_default();
        let updated_at = h
            .published_at
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format_utc_millis(Utc::now()));
        let meta = bundle_index
            .by_device_adapter_session
            .get(&(
                h.device_id.clone(),
                h.adapter_id.clone(),
                session_ref.clone(),
            ))
            .or_else(|| {
                bundle_index
                    .by_adapter_session
                    .get(&(h.adapter_id.clone(), session_ref.clone()))
            });
        let row = ContextEntryRow {
            device_id: h.device_id.clone(),
            device_name: resolve_device_display_name(rt, &h.device_id),
            adapter_id: h.adapter_id.clone(),
            agent_label: resolve_adapter_display_name(rt, &h.adapter_id),
            session_ref: session_ref.clone(),
            record_id: h.record_id.clone(),
            title,
            summary: h.summary.clone(),
            highlights,
            updated_at: updated_at.clone(),
            has_raw_native: meta.map(|m| m.has_raw_native).unwrap_or(false),
            source_workspace_path: meta.and_then(|m| m.source_workspace_path.clone()),
        };
        let key = (h.device_id, h.adapter_id, session_ref);
        match deduped.get(&key) {
            Some(prev) if prev.updated_at >= updated_at => {}
            _ => {
                deduped.insert(key, row);
            }
        }
    }

    let mut entries: Vec<ContextEntryRow> = deduped.into_values().collect();
    entries.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.device_id.cmp(&b.device_id))
            .then_with(|| a.session_ref.cmp(&b.session_ref))
    });
    entries
}

pub(super) fn build_multi_device_context(rt: &mut DaemonRuntime, workspace_id: &str) -> Value {
    let bundle_index = get_or_build_bundle_metadata_index(rt);
    let local_ws_dir = resolve_local_workspace_dir(rt, workspace_id);
    let local_ws_path = local_ws_dir
        .as_ref()
        .map(|p| p.to_string_lossy().to_string());

    let workspace_name = rt
        .workspaces
        .iter()
        .find(|w| w.get("id").and_then(Value::as_str) == Some(workspace_id))
        .and_then(|w| w.get("name").and_then(Value::as_str))
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            bundle_index
                .by_workspace
                .get(workspace_id)
                .map(|w| w.workspace_name.clone())
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| workspace_id.to_string());

    let repo_fingerprint = bundle_index
        .by_workspace
        .get(workspace_id)
        .and_then(|w| w.repo_fingerprint.clone())
        .or_else(|| {
            local_ws_dir
                .as_deref()
                .filter(|p| p.is_dir())
                .and_then(detect_git_origin_fingerprint)
        });

    let entries = collect_workspace_context_entries(rt, workspace_id, &bundle_index);

    struct DeviceAgg {
        device_id: String,
        device_name: String,
        workspace_path: Option<String>,
        session_count: usize,
        latest_updated_at: String,
    }
    let mut device_map: BTreeMap<String, DeviceAgg> = BTreeMap::new();
    for entry in &entries {
        let agg = device_map
            .entry(entry.device_id.clone())
            .or_insert_with(|| DeviceAgg {
                device_id: entry.device_id.clone(),
                device_name: entry.device_name.clone(),
                workspace_path: if entry.device_id == rt.profile.device_id {
                    local_ws_path.clone()
                } else {
                    entry.source_workspace_path.clone()
                },
                session_count: 0,
                latest_updated_at: entry.updated_at.clone(),
            });
        agg.session_count += 1;
        if agg.workspace_path.is_none() {
            agg.workspace_path = entry.source_workspace_path.clone();
        }
        if entry.updated_at > agg.latest_updated_at {
            agg.latest_updated_at = entry.updated_at.clone();
        }
    }

    let mut devices: Vec<Value> = device_map
        .into_values()
        .map(|d| {
            json!({
                "deviceId": d.device_id,
                "deviceName": d.device_name,
                "workspacePath": d.workspace_path,
                "sessionCount": d.session_count,
                "latestUpdatedAt": d.latest_updated_at
            })
        })
        .collect();
    devices.sort_by(|a, b| {
        b.get("latestUpdatedAt")
            .and_then(Value::as_str)
            .cmp(&a.get("latestUpdatedAt").and_then(Value::as_str))
    });

    let mut prompt_zh = format!(
        "以下是工作区 `{workspace_name}`（workspaceId: `{workspace_id}`）在多台设备上的会话上下文。\n"
    );
    if let Some(ref fp) = repo_fingerprint {
        prompt_zh.push_str(&format!("- 仓库指纹：`{fp}`\n"));
    }
    if let Some(ref local_path) = local_ws_path {
        prompt_zh.push_str(&format!("- 本机路径：`{local_path}`\n"));
    }
    prompt_zh.push_str(
        "\n请先与我讨论不同设备会话之间的差异、冲突和最新进度，确认后再生成统一的整理结果或接力方案，不要直接覆盖本地文件：\n\n",
    );

    let mut prompt_en = format!(
        "Below is the multi-device session context for workspace `{workspace_name}` (workspaceId: `{workspace_id}`).\n"
    );
    if let Some(ref fp) = repo_fingerprint {
        prompt_en.push_str(&format!("- Repo fingerprint: `{fp}`\n"));
    }
    if let Some(ref local_path) = local_ws_path {
        prompt_en.push_str(&format!("- Local workspace path: `{local_path}`\n"));
    }
    prompt_en.push_str(
        "\nPlease discuss differences, conflicts, and latest progress across devices with me first before proposing a consolidated handoff or overwriting local files:\n\n",
    );

    for entry in &entries {
        let block = format!(
            "### [{}] {} ({}) - {}\n- sessionRef: `{}`\n- summary: {}\n",
            entry.updated_at,
            entry.device_name,
            entry.agent_label,
            entry.title,
            entry.session_ref,
            entry.summary
        );
        prompt_zh.push_str(&block);
        prompt_en.push_str(&block);
        for hl in entry.highlights.iter().take(3) {
            prompt_zh.push_str(&format!("  - {hl}\n"));
            prompt_en.push_str(&format!("  - {hl}\n"));
        }
        prompt_zh.push('\n');
        prompt_en.push('\n');
    }

    let entries_json: Vec<Value> = entries
        .into_iter()
        .map(|e| {
            json!({
                "deviceId": e.device_id,
                "deviceName": e.device_name,
                "adapterId": e.adapter_id,
                "agentLabel": e.agent_label,
                "sessionRef": e.session_ref,
                "recordId": e.record_id,
                "title": e.title,
                "summary": e.summary,
                "highlights": e.highlights,
                "updatedAt": e.updated_at,
                "hasRawNative": e.has_raw_native,
                "sourceWorkspacePath": e.source_workspace_path
            })
        })
        .collect();

    json!({
        "workspaceId": workspace_id,
        "workspaceName": workspace_name,
        "repoFingerprint": repo_fingerprint,
        "localDeviceId": rt.profile.device_id,
        "localDeviceName": rt.profile.device_name,
        "localWorkspacePath": local_ws_path,
        "devices": devices,
        "entries": entries_json,
        "aiDiscussPromptZh": prompt_zh,
        "aiDiscussPromptEn": prompt_en
    })
}

pub(super) fn sanitize_markdown_filename(raw: &str) -> String {
    let clean: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(120)
        .collect();
    if clean.is_empty() {
        "consolidated-handoff.md".to_string()
    } else if clean.ends_with(".md") {
        clean
    } else {
        format!("{clean}.md")
    }
}

pub(super) fn write_markdown_with_snapshot(
    rt: &mut DaemonRuntime,
    workspace_id: &str,
    target_dir: &Path,
    filename: &str,
    markdown: &str,
    overwrite_mode: MaterializeOverwriteMode,
) -> Result<MarkdownWriteResult, String> {
    fs::create_dir_all(target_dir).map_err(|e| e.to_string())?;
    let clean_name = sanitize_markdown_filename(filename);
    let target_file = target_dir.join(&clean_name);
    let barrier = if overwrite_mode == MaterializeOverwriteMode::Overwrite {
        check_write_barrier(rt.engine.data_dir(), &target_file)
    } else {
        WriteBarrierStatus::VerifiedStopped
    };
    let plan = ApplyPlan {
        operation_id: format!("consolidate-md-{}", Uuid::new_v4()),
        target_id: format!("consolidate:{workspace_id}"),
        workspace_id: workspace_id.to_string(),
        base_revision: "local-base".to_string(),
        local_revision: "local-base".to_string(),
        remote_revision: format!("consolidated-{}", Uuid::new_v4()),
        target_dir: target_dir.to_path_buf(),
        relative_files: vec![clean_name.clone()],
    };
    let payload_bytes = markdown.as_bytes().to_vec();
    let outcome = rt
        .engine
        .apply
        .evaluate_and_apply(plan, barrier, &rt.engine.rollback, |dir| {
            let tmp_path = dir.join(format!(".{clean_name}.tmp.{}", Uuid::new_v4()));
            fs::write(&tmp_path, &payload_bytes)?;
            fs::rename(&tmp_path, dir.join(&clean_name))?;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    let written_path_str = target_file.to_string_lossy().to_string();
    match &outcome {
        ApplyOutcome::Applied { snapshot_id, .. } => {
            persist_snapshot_target(rt, Some(snapshot_id), target_dir);
            rt.engine.event_bus.publish(
                LoomEventKind::ApplyCompleted,
                Some(workspace_id.to_string()),
                None,
                format!(
                    "consolidated handoff written to {written_path_str} (snapshot {snapshot_id})"
                ),
                false,
            );
            Ok(MarkdownWriteResult {
                written_path: Some(written_path_str),
                snapshot_id: Some(snapshot_id.clone()),
                outcome,
            })
        }
        _ => Ok(MarkdownWriteResult {
            written_path: None,
            snapshot_id: None,
            outcome,
        }),
    }
}

fn resolve_consolidate_target_dir(
    rt: &DaemonRuntime,
    workspace_id: &str,
    explicit_dir: Option<&str>,
    target_adapter_id: Option<&str>,
    fallback_adapter_id: Option<&str>,
    prefer_adapter: bool,
) -> PathBuf {
    if let Some(raw) = explicit_dir.map(str::trim).filter(|s| !s.is_empty()) {
        return normalize_user_path(raw);
    }
    if prefer_adapter {
        if let Some(aid) = target_adapter_id.map(str::trim).filter(|s| !s.is_empty())
            && let Some(dir) = adapter_local_dir(rt, aid)
        {
            return dir;
        }
        if let Some(aid) = fallback_adapter_id
            && let Some((_, dir)) = resolve_target_adapter_dir(rt, aid, &BTreeMap::new())
        {
            return dir;
        }
        if let Some(first_aid) = rt.engine.active_adapters().keys().next().cloned()
            && let Some(dir) = adapter_local_dir(rt, &first_aid)
        {
            return dir;
        }
    }
    resolve_local_workspace_dir(rt, workspace_id)
        .map(|d| d.join(".agentloom").join("handoffs"))
        .unwrap_or_else(|| rt.engine.data_dir().join("handoffs"))
}

pub(super) async fn consolidate_workspace_action(
    state: &AppState,
    workspace_id: &str,
    body: ConsolidatePayload,
) -> (StatusCode, Json<Value>) {
    match body.strategy {
        OverwriteStrategy::BaselineDevice => {
            let Some(baseline_id) = body
                .baseline_device_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            else {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(
                        json!({ "error": "baselineDeviceId is required for baseline_device strategy" }),
                    ),
                );
            };

            let mut rt = state.runtime.lock().expect("runtime mutex");
            let local_ws_dir = resolve_local_workspace_dir(&rt, workspace_id);
            let format = body.format.unwrap_or(MaterializeFormat::NativeJsonl);
            let overwrite_mode = body
                .overwrite_mode
                .unwrap_or(MaterializeOverwriteMode::Overwrite);
            let filter_sref = body
                .session_ref
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);

            struct BaselineCandidate {
                published_at: DateTime<Utc>,
                adapter_id: String,
                session_ref: String,
                uhl_record_id: String,
                source_workspace_path: Option<String>,
                relative_filename: Option<String>,
                content_digest: String,
                has_raw: bool,
            }

            let mut candidates: BTreeMap<String, BaselineCandidate> = BTreeMap::new();
            for bundle_id in rt.engine.store.list_all_bundle_ids().unwrap_or_default() {
                let Ok(bytes) = rt.engine.store.read_bundle(&bundle_id) else {
                    continue;
                };
                let Ok(bundle) = serde_json::from_slice::<SyncBundle>(&bytes) else {
                    continue;
                };
                if bundle.origin_device != baseline_id {
                    continue;
                }
                for raw in &bundle.raw_sessions {
                    if raw.workspace_id != workspace_id {
                        continue;
                    }
                    let uhl_id = find_uhl_record_id_for_session(&bundle, &raw.session_ref);
                    if let Some(ref target_sref) = filter_sref
                        && raw.session_ref != *target_sref
                        && uhl_id != *target_sref
                    {
                        continue;
                    }
                    let replace = candidates
                        .get(&raw.session_ref)
                        .is_none_or(|prev| bundle.published_at >= prev.published_at);
                    if replace {
                        candidates.insert(
                            raw.session_ref.clone(),
                            BaselineCandidate {
                                published_at: bundle.published_at,
                                adapter_id: bundle.adapter_id.clone(),
                                session_ref: raw.session_ref.clone(),
                                uhl_record_id: uhl_id,
                                source_workspace_path: raw.workspace_path.clone(),
                                relative_filename: Some(raw.relative_filename.clone()),
                                content_digest: raw.content_digest.clone(),
                                has_raw: true,
                            },
                        );
                    }
                }
                if bundle.raw_sessions.is_empty() && bundle.workspace_id == workspace_id {
                    for rec in &bundle.uhl_batch.records {
                        let Some(rec_id) = rec.get("id").and_then(Value::as_str) else {
                            continue;
                        };
                        let sref = rec
                            .get("sessionRef")
                            .and_then(Value::as_str)
                            .unwrap_or(rec_id)
                            .to_string();
                        if let Some(ref target_sref) = filter_sref
                            && sref != *target_sref
                            && rec_id != target_sref
                        {
                            continue;
                        }
                        let replace = candidates
                            .get(&sref)
                            .is_none_or(|prev| bundle.published_at >= prev.published_at);
                        if replace {
                            candidates.insert(
                                sref.clone(),
                                BaselineCandidate {
                                    published_at: bundle.published_at,
                                    adapter_id: bundle.adapter_id.clone(),
                                    session_ref: sref,
                                    uhl_record_id: rec_id.to_string(),
                                    source_workspace_path: None,
                                    relative_filename: None,
                                    content_digest: String::new(),
                                    has_raw: false,
                                },
                            );
                        }
                    }
                }
            }

            if candidates.is_empty() {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({
                        "error": format!("no sessions found from baseline device '{baseline_id}' in workspace '{workspace_id}'")
                    })),
                );
            }

            let mut written_paths = Vec::new();
            let mut snapshot_ids = Vec::new();
            let mut total_rewritten = 0usize;
            let mut queued_count = 0usize;

            for cand in candidates.into_values() {
                let rewrites = build_workspace_path_rewrites(
                    cand.source_workspace_path.as_deref(),
                    local_ws_dir.as_deref(),
                );
                let use_native = format == MaterializeFormat::NativeJsonl && cand.has_raw;
                let target_dir = resolve_consolidate_target_dir(
                    &rt,
                    workspace_id,
                    body.target_dir.as_deref(),
                    body.target_adapter_id.as_deref(),
                    Some(&cand.adapter_id),
                    use_native,
                );
                let result = if use_native {
                    let candidate_name = cand
                        .relative_filename
                        .clone()
                        .unwrap_or_else(|| format!("{}.jsonl", cand.session_ref));
                    let barrier = if overwrite_mode == MaterializeOverwriteMode::Overwrite {
                        check_write_barrier(rt.engine.data_dir(), &target_dir.join(&candidate_name))
                    } else {
                        WriteBarrierStatus::VerifiedStopped
                    };
                    materialize_native_session_jsonl(
                        &mut rt.engine,
                        NativeMaterializeRequest {
                            session_ref: cand.session_ref.clone(),
                            preferred_origin_device: Some(baseline_id.clone()),
                            target_dir: target_dir.clone(),
                            filename: cand.relative_filename.clone(),
                            overwrite_mode,
                            path_rewrites: rewrites,
                            barrier,
                            custom_jsonl: None,
                        },
                    )
                } else {
                    let handoff_name = format!("agentloom-handoff-{}.jsonl", cand.uhl_record_id);
                    let barrier = if overwrite_mode == MaterializeOverwriteMode::Overwrite {
                        check_write_barrier(rt.engine.data_dir(), &target_dir.join(&handoff_name))
                    } else {
                        WriteBarrierStatus::VerifiedStopped
                    };
                    materialize_session_jsonl(
                        &mut rt.engine,
                        MaterializeRequest {
                            session_id: cand.uhl_record_id.clone(),
                            target_dir: target_dir.clone(),
                            filename: None,
                            path_rewrites: rewrites,
                            barrier,
                        },
                    )
                };

                match result {
                    Ok(mat_res) => {
                        total_rewritten += mat_res.rewritten_paths;
                        if let Some(path) = mat_res.written_path {
                            written_paths.push(path);
                            let data_dir = rt.engine.data_dir().to_path_buf();
                            clear_pending_ledger_entries(
                                &data_dir,
                                &cand.adapter_id,
                                &cand.session_ref,
                            );
                        } else if matches!(mat_res.outcome, ApplyOutcome::QueuedWaitingExit { .. })
                        {
                            queued_count += 1;
                            let data_dir = rt.engine.data_dir().to_path_buf();
                            record_pending_status(
                                &data_dir,
                                "queued_running",
                                &cand.adapter_id,
                                workspace_id,
                                &cand.session_ref,
                                &baseline_id,
                                &cand.content_digest,
                            );
                        }
                        if let Some(snap_id) = mat_res.snapshot_id {
                            persist_snapshot_target(&mut rt, Some(&snap_id), &target_dir);
                            snapshot_ids.push(snap_id);
                        }
                    }
                    Err(err) => {
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(json!({ "error": err.to_string() })),
                        );
                    }
                }
            }

            let status_str = if written_paths.is_empty() && queued_count > 0 {
                "queued"
            } else {
                "ok"
            };
            (
                StatusCode::OK,
                Json(json!({
                    "status": status_str,
                    "strategy": "baseline_device",
                    "usedModel": Value::Null,
                    "fallbackUsed": false,
                    "summaryMarkdown": Value::Null,
                    "writtenPaths": written_paths,
                    "snapshotIds": snapshot_ids,
                    "rewrittenPaths": total_rewritten,
                    "message": format!("Materialized {} session(s) from baseline device {}", written_paths.len(), baseline_id)
                })),
            )
        }
        OverwriteStrategy::AiConsolidate => {
            if let Some(custom_jsonl) = body
                .custom_jsonl
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            {
                let mut rt = state.runtime.lock().expect("runtime mutex");
                let target_dir = resolve_consolidate_target_dir(
                    &rt,
                    workspace_id,
                    body.target_dir.as_deref(),
                    body.target_adapter_id.as_deref(),
                    None,
                    true,
                );
                let sref = body
                    .session_ref
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| {
                        format!("consolidated-{}", sanitize_workspace_slug(workspace_id))
                    });
                let overwrite_mode = body
                    .overwrite_mode
                    .unwrap_or(MaterializeOverwriteMode::Overwrite);
                let candidate_file = target_dir.join(format!("{sref}.jsonl"));
                let barrier = if overwrite_mode == MaterializeOverwriteMode::Overwrite {
                    check_write_barrier(rt.engine.data_dir(), &candidate_file)
                } else {
                    WriteBarrierStatus::VerifiedStopped
                };
                let origin = rt.profile.device_id.clone();
                return match materialize_native_session_jsonl(
                    &mut rt.engine,
                    NativeMaterializeRequest {
                        session_ref: sref,
                        preferred_origin_device: Some(origin),
                        target_dir: target_dir.clone(),
                        filename: None,
                        overwrite_mode,
                        path_rewrites: Vec::new(),
                        barrier,
                        custom_jsonl: Some(custom_jsonl),
                    },
                ) {
                    Ok(mat_res) => {
                        let data_dir = rt.engine.data_dir().to_path_buf();
                        if mat_res.written_path.is_some() {
                            clear_pending_workspace_ai_review(&data_dir, workspace_id);
                        }
                        persist_snapshot_target(
                            &mut rt,
                            mat_res.snapshot_id.as_deref(),
                            &target_dir,
                        );
                        let status_str =
                            if matches!(mat_res.outcome, ApplyOutcome::QueuedWaitingExit { .. }) {
                                "queued"
                            } else {
                                "ok"
                            };
                        let written_paths: Vec<String> = mat_res.written_path.into_iter().collect();
                        let snapshot_ids: Vec<String> = mat_res.snapshot_id.into_iter().collect();
                        (
                            StatusCode::OK,
                            Json(json!({
                                "status": status_str,
                                "strategy": "ai_consolidate",
                                "usedModel": Value::Null,
                                "fallbackUsed": false,
                                "summaryMarkdown": Value::Null,
                                "writtenPaths": written_paths,
                                "snapshotIds": snapshot_ids,
                                "rewrittenPaths": mat_res.rewritten_paths,
                                "message": "Applied custom consolidated JSONL."
                            })),
                        )
                    }
                    Err(err) => (
                        StatusCode::BAD_REQUEST,
                        Json(json!({ "error": err.to_string() })),
                    ),
                };
            }

            if let Some(custom_md) = body
                .custom_markdown
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            {
                let mut rt = state.runtime.lock().expect("runtime mutex");
                let target_dir = resolve_consolidate_target_dir(
                    &rt,
                    workspace_id,
                    body.target_dir.as_deref(),
                    body.target_adapter_id.as_deref(),
                    None,
                    false,
                );
                let overwrite_mode = body
                    .overwrite_mode
                    .unwrap_or(MaterializeOverwriteMode::Overwrite);
                let filename = format!("consolidated-{}.md", sanitize_workspace_slug(workspace_id));
                return match write_markdown_with_snapshot(
                    &mut rt,
                    workspace_id,
                    &target_dir,
                    &filename,
                    &custom_md,
                    overwrite_mode,
                ) {
                    Ok(write_res) => {
                        let data_dir = rt.engine.data_dir().to_path_buf();
                        if write_res.written_path.is_some() {
                            clear_pending_workspace_ai_review(&data_dir, workspace_id);
                        }
                        let status_str = if matches!(
                            write_res.outcome,
                            ApplyOutcome::QueuedWaitingExit { .. }
                        ) {
                            "queued"
                        } else {
                            "ok"
                        };
                        let written_paths: Vec<String> =
                            write_res.written_path.into_iter().collect();
                        let snapshot_ids: Vec<String> = write_res.snapshot_id.into_iter().collect();
                        (
                            StatusCode::OK,
                            Json(json!({
                                "status": status_str,
                                "strategy": "ai_consolidate",
                                "usedModel": Value::Null,
                                "fallbackUsed": false,
                                "summaryMarkdown": custom_md,
                                "writtenPaths": written_paths,
                                "snapshotIds": snapshot_ids,
                                "rewrittenPaths": 0,
                                "message": "Wrote custom consolidated markdown handoff."
                            })),
                        )
                    }
                    Err(err) => (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))),
                };
            }

            let (refiner_cfg, local_ws_str, tuples, record_ids) = {
                let mut rt = state.runtime.lock().expect("runtime mutex");
                let bundle_index = get_or_build_bundle_metadata_index(&mut rt);
                let entries = collect_workspace_context_entries(&rt, workspace_id, &bundle_index);
                let local_ws_str = resolve_local_workspace_dir(&rt, workspace_id)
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
                let rec_ids: Vec<String> = entries.iter().map(|e| e.record_id.clone()).collect();
                (rt.refiner.clone(), local_ws_str, tuples, rec_ids)
            };

            let deterministic_md = build_deterministic_consolidated_markdown(
                workspace_id,
                local_ws_str.as_deref(),
                &tuples,
            );

            if body.ai_mode == Some(AiConsolidateMode::DiscussFirst) {
                return (
                    StatusCode::OK,
                    Json(json!({
                        "status": "discuss_required",
                        "strategy": "ai_consolidate",
                        "usedModel": Value::Null,
                        "fallbackUsed": false,
                        "summaryMarkdown": deterministic_md,
                        "writtenPaths": [],
                        "snapshotIds": [],
                        "rewrittenPaths": 0,
                        "message": "Review and discuss the multi-device context before applying."
                    })),
                );
            }

            let (final_md, used_model, fallback_used) = if refiner_cfg.enabled
                && !refiner_cfg.base_url.trim().is_empty()
                && !refiner_cfg.model_id.trim().is_empty()
            {
                let req = RefinementRequest {
                    workspace_id: workspace_id.to_string(),
                    checkpoint_ref: format!(
                        "consolidate-{}",
                        sanitize_workspace_slug(workspace_id)
                    ),
                    policy_ref: "workspace-consolidate".to_string(),
                    record_ids,
                    sanitized_projection: deterministic_md.clone(),
                    explicit_user_confirmation: true,
                    api_key: std::env::var("AGENTLOOM_REFINER_API_KEY").ok(),
                };
                match request_openai_refinement(&refiner_cfg, &req).await {
                    Ok(note) if !note.body.trim().is_empty() => {
                        (note.body, Some(note.model_id), false)
                    }
                    _ => (
                        deterministic_md,
                        Some("local-deterministic-fallback".to_string()),
                        true,
                    ),
                }
            } else {
                (
                    deterministic_md,
                    Some("local-deterministic-fallback".to_string()),
                    true,
                )
            };

            let mut rt = state.runtime.lock().expect("runtime mutex");
            let prefer_native = body.format == Some(MaterializeFormat::NativeJsonl);
            let target_dir = resolve_consolidate_target_dir(
                &rt,
                workspace_id,
                body.target_dir.as_deref(),
                body.target_adapter_id.as_deref(),
                None,
                prefer_native,
            );
            let overwrite_mode = body
                .overwrite_mode
                .unwrap_or(MaterializeOverwriteMode::Overwrite);

            if prefer_native {
                let sref = body
                    .session_ref
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| {
                        format!("consolidated-{}", sanitize_workspace_slug(workspace_id))
                    });
                let candidate_file = target_dir.join(format!("{sref}.jsonl"));
                let barrier = if overwrite_mode == MaterializeOverwriteMode::Overwrite {
                    check_write_barrier(rt.engine.data_dir(), &candidate_file)
                } else {
                    WriteBarrierStatus::VerifiedStopped
                };
                let jsonl_line = serde_json::to_string(&json!({
                    "session_id": sref,
                    "cwd": local_ws_str,
                    "role": "assistant",
                    "content": final_md,
                    "timestamp": format_utc_millis(Utc::now())
                }))
                .unwrap_or_default();
                let origin = rt.profile.device_id.clone();
                match materialize_native_session_jsonl(
                    &mut rt.engine,
                    NativeMaterializeRequest {
                        session_ref: sref,
                        preferred_origin_device: Some(origin),
                        target_dir: target_dir.clone(),
                        filename: None,
                        overwrite_mode,
                        path_rewrites: Vec::new(),
                        barrier,
                        custom_jsonl: Some(jsonl_line),
                    },
                ) {
                    Ok(mat_res) => {
                        let data_dir = rt.engine.data_dir().to_path_buf();
                        if mat_res.written_path.is_some() {
                            clear_pending_workspace_ai_review(&data_dir, workspace_id);
                        }
                        persist_snapshot_target(
                            &mut rt,
                            mat_res.snapshot_id.as_deref(),
                            &target_dir,
                        );
                        let status_str =
                            if matches!(mat_res.outcome, ApplyOutcome::QueuedWaitingExit { .. }) {
                                "queued"
                            } else {
                                "ok"
                            };
                        let written_paths: Vec<String> = mat_res.written_path.into_iter().collect();
                        let snapshot_ids: Vec<String> = mat_res.snapshot_id.into_iter().collect();
                        (
                            StatusCode::OK,
                            Json(json!({
                                "status": status_str,
                                "strategy": "ai_consolidate",
                                "usedModel": used_model,
                                "fallbackUsed": fallback_used,
                                "summaryMarkdown": final_md,
                                "writtenPaths": written_paths,
                                "snapshotIds": snapshot_ids,
                                "rewrittenPaths": mat_res.rewritten_paths,
                                "message": "Consolidated multi-device sessions into native JSONL."
                            })),
                        )
                    }
                    Err(err) => (
                        StatusCode::BAD_REQUEST,
                        Json(json!({ "error": err.to_string() })),
                    ),
                }
            } else {
                let filename = format!("consolidated-{}.md", sanitize_workspace_slug(workspace_id));
                match write_markdown_with_snapshot(
                    &mut rt,
                    workspace_id,
                    &target_dir,
                    &filename,
                    &final_md,
                    overwrite_mode,
                ) {
                    Ok(write_res) => {
                        let data_dir = rt.engine.data_dir().to_path_buf();
                        if write_res.written_path.is_some() {
                            clear_pending_workspace_ai_review(&data_dir, workspace_id);
                        }
                        let status_str = if matches!(
                            write_res.outcome,
                            ApplyOutcome::QueuedWaitingExit { .. }
                        ) {
                            "queued"
                        } else {
                            "ok"
                        };
                        let written_paths: Vec<String> =
                            write_res.written_path.into_iter().collect();
                        let snapshot_ids: Vec<String> = write_res.snapshot_id.into_iter().collect();
                        (
                            StatusCode::OK,
                            Json(json!({
                                "status": status_str,
                                "strategy": "ai_consolidate",
                                "usedModel": used_model,
                                "fallbackUsed": fallback_used,
                                "summaryMarkdown": final_md,
                                "writtenPaths": written_paths,
                                "snapshotIds": snapshot_ids,
                                "rewrittenPaths": 0,
                                "message": "Consolidated multi-device sessions into handoff markdown."
                            })),
                        )
                    }
                    Err(err) => (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))),
                }
            }
        }
    }
}
