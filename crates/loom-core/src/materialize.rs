use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::apply::{ApplyOutcome, ApplyPlan, WriteBarrierStatus};
use crate::engine::LoomEngine;
use crate::error::{CoreError, Result};
use crate::event_bus::LoomEventKind;
use crate::pipeline::{
    MaterializedLedgerEntry, RawSessionPayload, SyncBundle, record_materialized_entry, sanitize_ref,
};
use crate::store::sha256_prefixed;
use crate::uhl::format_utc_millis;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathRewriteRule {
    pub from_prefix: String,
    pub to_prefix: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterializeFormat {
    #[default]
    UhlHandoff,
    NativeJsonl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterializeOverwriteMode {
    #[default]
    Overwrite,
    NewCopy,
}

#[derive(Debug, Clone)]
pub struct MaterializeRequest {
    pub session_id: String,
    pub target_dir: PathBuf,
    pub filename: Option<String>,
    pub path_rewrites: Vec<PathRewriteRule>,
    pub barrier: WriteBarrierStatus,
}

#[derive(Debug, Clone)]
pub struct NativeMaterializeRequest {
    pub session_ref: String,
    pub preferred_origin_device: Option<String>,
    pub target_dir: PathBuf,
    pub filename: Option<String>,
    pub overwrite_mode: MaterializeOverwriteMode,
    pub path_rewrites: Vec<PathRewriteRule>,
    pub barrier: WriteBarrierStatus,
    pub custom_jsonl: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterializeResult {
    pub outcome: ApplyOutcome,
    pub snapshot_id: Option<String>,
    pub written_path: Option<String>,
    pub record_count: usize,
    pub rewritten_paths: usize,
}

fn is_windows_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn find_prefix_match(
    haystack: &str,
    needle: &str,
    case_insensitive: bool,
) -> Option<(usize, usize)> {
    if !case_insensitive {
        return haystack.find(needle).map(|pos| (pos, needle.len()));
    }
    if needle.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle.as_bytes();
        if n.is_empty() || n.len() > h.len() {
            return None;
        }
        for i in 0..=(h.len() - n.len()) {
            if h[i..i + n.len()].eq_ignore_ascii_case(n) {
                return Some((i, n.len()));
            }
        }
        return None;
    }
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.is_empty() {
        return None;
    }
    for (start_byte, _) in haystack.char_indices() {
        let mut h_iter = haystack[start_byte..].char_indices();
        let mut matched_end = None;
        let mut ok = true;
        for &nc in &needle_chars {
            match h_iter.next() {
                Some((rel_idx, hc))
                    if hc.eq_ignore_ascii_case(&nc) || hc.to_lowercase().eq(nc.to_lowercase()) =>
                {
                    matched_end = Some(rel_idx + hc.len_utf8());
                }
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok && let Some(end_rel) = matched_end {
            return Some((start_byte, end_rel));
        }
    }
    None
}

pub fn rewrite_workspace_paths(input: &str, rules: &[PathRewriteRule]) -> (String, usize) {
    let mut current = input.to_string();
    let mut replacements = 0usize;

    for rule in rules {
        let from_trimmed = rule.from_prefix.trim_end_matches(['/', '\\']);
        let to_trimmed = rule.to_prefix.trim_end_matches(['/', '\\']);
        if from_trimmed.is_empty() || to_trimmed.is_empty() || from_trimmed == to_trimmed {
            continue;
        }
        let case_insensitive = is_windows_drive_path(from_trimmed);
        let target_sep = if to_trimmed.contains('\\') { '\\' } else { '/' };
        let mut variants = vec![from_trimmed.to_string()];
        let alt_slash = if from_trimmed.contains('\\') {
            from_trimmed.replace('\\', "/")
        } else {
            from_trimmed.replace('/', "\\")
        };
        if alt_slash != from_trimmed {
            variants.push(alt_slash);
        }

        for needle in variants {
            let mut out = String::with_capacity(current.len());
            let mut rest = current.as_str();
            while let Some((pos, matched_len)) = find_prefix_match(rest, &needle, case_insensitive)
            {
                let prev_char = if pos > 0 {
                    rest[..pos].chars().next_back()
                } else {
                    out.chars().next_back()
                };
                let before_ok =
                    !case_insensitive || prev_char.is_none_or(|c| !c.is_ascii_alphanumeric());
                let after = &rest[pos + matched_len..];
                let after_ok = after.is_empty()
                    || after.starts_with('/')
                    || after.starts_with('\\')
                    || after.chars().next().is_some_and(|c| {
                        c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | ',' | ';' | '`')
                    });
                if !before_ok || !after_ok {
                    let advance = rest[pos..].chars().next().map(char::len_utf8).unwrap_or(1);
                    out.push_str(&rest[..pos + advance]);
                    rest = &rest[pos + advance..];
                    continue;
                }
                out.push_str(&rest[..pos]);
                out.push_str(to_trimmed);
                replacements += 1;

                let tail_len = after
                    .find(|c: char| {
                        c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | ',' | ';' | '`')
                    })
                    .unwrap_or(after.len());
                let path_tail = &after[..tail_len];
                if target_sep == '\\' {
                    out.push_str(&path_tail.replace('/', "\\"));
                } else {
                    out.push_str(&path_tail.replace('\\', "/"));
                }
                rest = &after[tail_len..];
            }
            out.push_str(rest);
            current = out;
        }
    }

    (current, replacements)
}

fn rewrite_json_value(value: &Value, rules: &[PathRewriteRule], count: &mut usize) -> Value {
    match value {
        Value::String(s) => {
            let (rewritten, n) = rewrite_workspace_paths(s, rules);
            *count += n;
            Value::String(rewritten)
        }
        Value::Array(arr) => Value::Array(
            arr.iter()
                .map(|item| rewrite_json_value(item, rules, count))
                .collect(),
        ),
        Value::Object(map) => {
            let mut next = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                next.insert(k.clone(), rewrite_json_value(v, rules, count));
            }
            Value::Object(next)
        }
        other => other.clone(),
    }
}

fn sanitize_filename(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
    {
        return Err(CoreError::InvalidInput(
            "materialize filename must be a plain file name without path separators".into(),
        ));
    }
    let clean: String = trimmed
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
        return Err(CoreError::InvalidInput("empty materialize filename".into()));
    }
    if clean.ends_with(".jsonl") {
        Ok(clean)
    } else {
        Ok(format!("{clean}.jsonl"))
    }
}

pub fn materialize_session_jsonl(
    engine: &mut LoomEngine,
    req: MaterializeRequest,
) -> Result<MaterializeResult> {
    let mut records = Vec::new();
    let mut matched_origin_device: Option<String> = None;
    let hits = engine
        .catalog
        .find_by_record_or_session_ref(&req.session_id)?;
    for hit in hits {
        if let Some(rec) = engine.catalog.get_uhl_record(
            &hit.workspace_id,
            &hit.checkpoint_ref,
            &hit.kind,
            &hit.record_id,
        )? {
            let matches_id =
                hit.record_id == req.session_id || hit.checkpoint_ref == req.session_id;
            let matches_session =
                rec.get("sessionRef").and_then(Value::as_str) == Some(req.session_id.as_str());
            if matches_id || matches_session {
                if matched_origin_device.is_none() && !hit.device_id.trim().is_empty() {
                    matched_origin_device = Some(hit.device_id.clone());
                }
                records.push(rec);
            }
        }
    }

    if records.is_empty() {
        return Err(CoreError::NotFound(format!(
            "session or UHL record '{}' not found in catalog",
            req.session_id
        )));
    }

    let workspace_id = records[0]
        .get("workspaceId")
        .and_then(Value::as_str)
        .unwrap_or("default-workspace")
        .to_string();
    let origin_device = matched_origin_device.unwrap_or_else(|| "unknown-device".to_string());
    let default_name = format!("agentloom-handoff-{}.jsonl", req.session_id);
    let file_name = sanitize_filename(req.filename.as_deref().unwrap_or(&default_name))?;

    let mut rewritten_paths = 0usize;
    let mut lines = Vec::with_capacity(records.len() + 1);
    let header = json!({
        "type": "agentloom_session_header",
        "version": 1,
        "sessionId": req.session_id,
        "workspaceId": workspace_id,
        "originDevice": origin_device,
        "materializedAt": format_utc_millis(Utc::now()),
        "recordCount": records.len()
    });
    lines.push(serde_json::to_string(&header)?);

    for rec in &records {
        let rewritten = rewrite_json_value(rec, &req.path_rewrites, &mut rewritten_paths);
        let entry = json!({
            "type": "agentloom_uhl_record",
            "id": rewritten.get("id").cloned().unwrap_or(Value::Null),
            "kind": rewritten.get("kind").cloned().unwrap_or(Value::Null),
            "summary": rewritten.get("summary").cloned().unwrap_or(Value::Null),
            "decisions": rewritten.get("decisions").cloned().unwrap_or(Value::Array(vec![])),
            "unresolved": rewritten.get("unresolved").cloned().unwrap_or(Value::Array(vec![])),
            "record": rewritten
        });
        lines.push(serde_json::to_string(&entry)?);
    }
    let payload = format!("{}\n", lines.join("\n"));

    fs::create_dir_all(&req.target_dir)?;
    let target_file = req.target_dir.join(&file_name);
    let plan = ApplyPlan {
        operation_id: format!("mat-{}", Uuid::new_v4()),
        target_id: format!("materialize:{}", req.session_id),
        workspace_id: workspace_id.clone(),
        base_revision: "local-base".into(),
        local_revision: "local-base".into(),
        remote_revision: format!("remote-{}", Uuid::new_v4()),
        target_dir: req.target_dir.clone(),
        relative_files: vec![file_name.clone()],
    };

    let outcome = engine
        .apply
        .evaluate_and_apply(plan, req.barrier, &engine.rollback, |dir| {
            let tmp_path = dir.join(format!(".{file_name}.tmp.{}", Uuid::new_v4()));
            fs::write(&tmp_path, payload.as_bytes())?;
            fs::rename(&tmp_path, dir.join(&file_name))?;
            Ok(())
        })?;

    match &outcome {
        ApplyOutcome::Applied { snapshot_id, .. } => {
            engine.event_bus.publish(
                LoomEventKind::ApplyCompleted,
                Some(workspace_id),
                None,
                format!(
                    "materialized {} records to {} (snapshot {})",
                    records.len(),
                    target_file.display(),
                    snapshot_id
                ),
                false,
            );
            Ok(MaterializeResult {
                outcome: outcome.clone(),
                snapshot_id: Some(snapshot_id.clone()),
                written_path: Some(target_file.to_string_lossy().to_string()),
                record_count: records.len(),
                rewritten_paths,
            })
        }
        ApplyOutcome::QueuedWaitingExit { .. } => {
            engine.event_bus.publish(
                LoomEventKind::ApplyQueued,
                Some(workspace_id),
                None,
                format!(
                    "deferred materialize for {} while target agent is running",
                    req.session_id
                ),
                false,
            );
            Ok(MaterializeResult {
                outcome,
                snapshot_id: None,
                written_path: None,
                record_count: records.len(),
                rewritten_paths,
            })
        }
        _ => Ok(MaterializeResult {
            outcome,
            snapshot_id: None,
            written_path: None,
            record_count: records.len(),
            rewritten_paths,
        }),
    }
}

struct MatchedRawSession {
    published_at: DateTime<Utc>,
    bundle_id: String,
    origin_device: String,
    adapter_id: String,
    payload: RawSessionPayload,
}

fn find_latest_raw_session(
    engine: &LoomEngine,
    session_ref: &str,
    preferred_origin_device: Option<&str>,
) -> Result<Option<MatchedRawSession>> {
    let sanitized_target = sanitize_ref(session_ref);
    let mut best: Option<MatchedRawSession> = None;

    for bundle_id in engine.store.list_all_bundle_ids()? {
        let Ok(bytes) = engine.store.read_bundle(&bundle_id) else {
            continue;
        };
        let Ok(bundle) = serde_json::from_slice::<SyncBundle>(&bytes) else {
            continue;
        };
        if let Some(pref) = preferred_origin_device
            && bundle.origin_device != pref
        {
            continue;
        }
        let mut resolved_refs: BTreeSet<String> = BTreeSet::new();
        for rec in &bundle.uhl_batch.records {
            if rec
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id == session_ref)
                && let Some(sref) = rec.get("sessionRef").and_then(Value::as_str)
            {
                resolved_refs.insert(sref.to_string());
            }
        }
        for raw in bundle.raw_sessions {
            let matches = raw.session_ref == session_ref
                || raw.session_ref == sanitized_target
                || resolved_refs.contains(&raw.session_ref);
            if !matches {
                continue;
            }
            let take_this = match &best {
                None => true,
                Some(cur) => {
                    (bundle.published_at, bundle.bundle_id.as_str())
                        > (cur.published_at, cur.bundle_id.as_str())
                }
            };
            if take_this {
                best = Some(MatchedRawSession {
                    published_at: bundle.published_at,
                    bundle_id: bundle.bundle_id.clone(),
                    origin_device: bundle.origin_device.clone(),
                    adapter_id: bundle.adapter_id.clone(),
                    payload: raw,
                });
            }
        }
    }
    Ok(best)
}

fn short_device_suffix(origin_device: &str) -> String {
    let clean: String = origin_device
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(12)
        .collect();
    if clean.is_empty() {
        "copy".to_string()
    } else {
        clean
    }
}

fn resolve_non_overwriting_filename(
    target_dir: &Path,
    base_filename: &str,
    origin_device: &str,
) -> Result<String> {
    if !target_dir.join(base_filename).exists() {
        return Ok(base_filename.to_string());
    }
    let stem = base_filename
        .strip_suffix(".jsonl")
        .unwrap_or(base_filename);
    let suffix = short_device_suffix(origin_device);
    let first_candidate = sanitize_filename(&format!("{stem}-{suffix}.jsonl"))?;
    if !target_dir.join(&first_candidate).exists() {
        return Ok(first_candidate);
    }
    for n in 2..=1000u32 {
        let candidate = sanitize_filename(&format!("{stem}-{suffix}-{n}.jsonl"))?;
        if !target_dir.join(&candidate).exists() {
            return Ok(candidate);
        }
    }
    let fallback = sanitize_filename(&format!(
        "{stem}-{}.jsonl",
        &Uuid::new_v4().to_string()[..8]
    ))?;
    Ok(fallback)
}

fn rewrite_native_jsonl_lines(
    raw_jsonl: &str,
    rules: &[PathRewriteRule],
) -> Result<(String, usize, usize)> {
    let mut rewritten_paths = 0usize;
    let mut out_lines = Vec::new();
    for line in raw_jsonl.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(trimmed) {
            Ok(val) => {
                let rewritten = rewrite_json_value(&val, rules, &mut rewritten_paths);
                out_lines.push(serde_json::to_string(&rewritten)?);
            }
            Err(_) => {
                let (rewritten, n) = rewrite_workspace_paths(trimmed, rules);
                rewritten_paths += n;
                out_lines.push(rewritten);
            }
        }
    }
    let record_count = out_lines.len();
    let payload = if out_lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", out_lines.join("\n"))
    };
    Ok((payload, record_count, rewritten_paths))
}

fn validate_relative_segment(segment: &str) -> Result<&str> {
    if segment.is_empty()
        || segment == "."
        || segment == ".."
        || segment.contains('/')
        || segment.contains('\\')
        || segment.contains(':')
        || segment.contains('\0')
    {
        return Err(CoreError::InvalidInput(format!(
            "invalid relative path segment '{segment}'"
        )));
    }
    Ok(segment)
}

pub fn materialize_native_session_jsonl(
    engine: &mut LoomEngine,
    req: NativeMaterializeRequest,
) -> Result<MaterializeResult> {
    let matched = find_latest_raw_session(
        engine,
        &req.session_ref,
        req.preferred_origin_device.as_deref(),
    )?;

    let (
        source_jsonl,
        effective_session_ref,
        workspace_id,
        origin_device,
        adapter_id,
        default_name,
        raw_relative_path,
    ) = match (matched, req.custom_jsonl) {
        (Some(found), Some(custom)) => (
            custom,
            found.payload.session_ref,
            found.payload.workspace_id,
            found.origin_device,
            found.adapter_id,
            found.payload.relative_filename,
            found.payload.relative_path,
        ),
        (Some(found), None) => (
            found.payload.raw_jsonl,
            found.payload.session_ref,
            found.payload.workspace_id,
            found.origin_device,
            found.adapter_id,
            found.payload.relative_filename,
            found.payload.relative_path,
        ),
        (None, Some(custom)) => (
            custom,
            req.session_ref.clone(),
            "default-workspace".to_string(),
            req.preferred_origin_device
                .unwrap_or_else(|| "consolidated".to_string()),
            "consolidated".to_string(),
            format!("{}.jsonl", sanitize_ref(&req.session_ref)),
            Vec::new(),
        ),
        (None, None) => {
            return Err(CoreError::NotFound(format!(
                "raw session payload '{}' not found in bundles",
                req.session_ref
            )));
        }
    };

    let (payload, record_count, rewritten_paths) =
        rewrite_native_jsonl_lines(&source_jsonl, &req.path_rewrites)?;
    if record_count == 0 {
        return Err(CoreError::InvalidInput(
            "native jsonl payload contains no writable lines".into(),
        ));
    }

    let (effective_dir, base_name) = if let Some(explicit_name) = req.filename.as_deref() {
        (req.target_dir.clone(), explicit_name.to_string())
    } else if !raw_relative_path.is_empty() {
        for seg in &raw_relative_path {
            validate_relative_segment(seg)?;
        }
        let mut dir = req.target_dir.clone();
        for parent in &raw_relative_path[..raw_relative_path.len() - 1] {
            dir.push(parent);
        }
        let leaf = raw_relative_path
            .last()
            .cloned()
            .unwrap_or_else(|| default_name.clone());
        (dir, leaf)
    } else {
        (req.target_dir.clone(), default_name)
    };

    fs::create_dir_all(&effective_dir)?;
    let requested_name = sanitize_filename(&base_name)?;
    let file_name = match req.overwrite_mode {
        MaterializeOverwriteMode::Overwrite => requested_name,
        MaterializeOverwriteMode::NewCopy => {
            resolve_non_overwriting_filename(&effective_dir, &requested_name, &origin_device)?
        }
    };
    let target_file = effective_dir.join(&file_name);

    let plan = ApplyPlan {
        operation_id: format!("mat-native-{}", Uuid::new_v4()),
        target_id: format!("materialize-native:{effective_session_ref}"),
        workspace_id: workspace_id.clone(),
        base_revision: "local-base".into(),
        local_revision: "local-base".into(),
        remote_revision: format!("remote-{}", Uuid::new_v4()),
        target_dir: effective_dir,
        relative_files: vec![file_name.clone()],
    };

    let payload_bytes = payload.as_bytes().to_vec();
    let outcome = engine
        .apply
        .evaluate_and_apply(plan, req.barrier, &engine.rollback, |dir| {
            let tmp_path = dir.join(format!(".{file_name}.tmp.{}", Uuid::new_v4()));
            fs::write(&tmp_path, &payload_bytes)?;
            fs::rename(&tmp_path, dir.join(&file_name))?;
            Ok(())
        })?;

    match &outcome {
        ApplyOutcome::Applied { snapshot_id, .. } => {
            let written_path = target_file.to_string_lossy().to_string();
            record_materialized_entry(
                engine.data_dir(),
                MaterializedLedgerEntry {
                    target_path: written_path.clone(),
                    session_ref: effective_session_ref.clone(),
                    origin_device: origin_device.clone(),
                    adapter_id: adapter_id.clone(),
                    workspace_id: workspace_id.clone(),
                    content_digest: sha256_prefixed(&payload_bytes),
                    file_bytes: payload_bytes.len() as u64,
                    format: "native_jsonl".to_string(),
                    delivery_status: "written_native".to_string(),
                    written_at: format_utc_millis(Utc::now()),
                },
            )?;
            engine.event_bus.publish(
                LoomEventKind::ApplyCompleted,
                Some(workspace_id),
                Some(adapter_id),
                format!(
                    "materialized native jsonl ({record_count} lines) to {} (snapshot {})",
                    target_file.display(),
                    snapshot_id
                ),
                false,
            );
            Ok(MaterializeResult {
                outcome: outcome.clone(),
                snapshot_id: Some(snapshot_id.clone()),
                written_path: Some(written_path),
                record_count,
                rewritten_paths,
            })
        }
        ApplyOutcome::QueuedWaitingExit { .. } => {
            engine.event_bus.publish(
                LoomEventKind::ApplyQueued,
                Some(workspace_id),
                Some(adapter_id),
                format!(
                    "deferred native materialize for {} while target agent is running",
                    effective_session_ref
                ),
                false,
            );
            Ok(MaterializeResult {
                outcome,
                snapshot_id: None,
                written_path: None,
                record_count,
                rewritten_paths,
            })
        }
        _ => Ok(MaterializeResult {
            outcome,
            snapshot_id: None,
            written_path: None,
            record_count,
            rewritten_paths,
        }),
    }
}

pub fn build_deterministic_consolidated_markdown(
    workspace_id: &str,
    local_workspace_path: Option<&str>,
    entries: &[(String, String, String, String)],
) -> String {
    let mut sorted: Vec<(String, String, String, String)> = entries
        .iter()
        .map(|(a, b, c, d)| {
            (
                a.trim().to_string(),
                b.trim().to_string(),
                c.trim().to_string(),
                d.split_whitespace().collect::<Vec<_>>().join(" "),
            )
        })
        .filter(|(_, _, c, d)| !c.is_empty() || !d.is_empty())
        .collect();
    sorted.sort_by(|x, y| {
        x.0.cmp(&y.0)
            .then_with(|| x.1.cmp(&y.1))
            .then_with(|| x.2.cmp(&y.2))
            .then_with(|| x.3.cmp(&y.3))
    });

    let mut seen: BTreeSet<(String, String, String)> = BTreeSet::new();
    let mut deduped: Vec<(String, String, String, String)> = Vec::new();
    for item in sorted {
        let key = (
            item.1.to_ascii_lowercase(),
            item.2.to_ascii_lowercase(),
            item.3.to_ascii_lowercase(),
        );
        if seen.insert(key) {
            deduped.push(item);
        }
    }

    let mut md = String::new();
    md.push_str(&format!("# Consolidated Handoff: {workspace_id}\n\n"));
    if let Some(path) = local_workspace_path
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        md.push_str(&format!("- Local workspace: `{path}`\n"));
    }
    md.push_str(&format!("- Entries: {}\n\n", deduped.len()));
    md.push_str("## Chronological Summary\n\n");
    if deduped.is_empty() {
        md.push_str("_No session entries available._\n");
        return md;
    }
    for (ts, device, title, summary) in deduped {
        let ts_label = if ts.is_empty() {
            "unknown-time"
        } else {
            ts.as_str()
        };
        let dev_label = if device.is_empty() {
            "unknown-device"
        } else {
            device.as_str()
        };
        if title.is_empty() {
            md.push_str(&format!("- **[{ts_label}]** `{dev_label}`: {summary}\n"));
        } else if summary.is_empty() {
            md.push_str(&format!("- **[{ts_label}]** `{dev_label}` · {title}\n"));
        } else {
            md.push_str(&format!(
                "- **[{ts_label}]** `{dev_label}` · {title}: {summary}\n"
            ));
        }
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env_coord::WorkspaceSyncMode;
    use crate::pipeline::SyncPipeline;
    use loom_adapter::{RootBinding, RootKind};

    #[test]
    fn rewrites_workspace_paths_bidirectionally_across_macos_and_windows() {
        let mac_to_win = vec![PathRewriteRule {
            from_prefix: "/Users/alice/projects/demo".into(),
            to_prefix: r"E:\projects\demo".into(),
        }];
        let (win_text, count1) = rewrite_workspace_paths(
            "Edited /Users/alice/projects/demo/src/main.rs and /Users/alice/projects/demo/Cargo.toml",
            &mac_to_win,
        );
        assert_eq!(count1, 2);
        assert_eq!(
            win_text,
            r"Edited E:\projects\demo\src\main.rs and E:\projects\demo\Cargo.toml"
        );

        let win_to_mac = vec![PathRewriteRule {
            from_prefix: r"E:\projects\demo".into(),
            to_prefix: "/Users/alice/projects/demo".into(),
        }];
        let (mac_text, count2) = rewrite_workspace_paths(&win_text, &win_to_mac);
        assert_eq!(count2, 2);
        assert_eq!(
            mac_text,
            "Edited /Users/alice/projects/demo/src/main.rs and /Users/alice/projects/demo/Cargo.toml"
        );
    }

    #[test]
    fn materializes_with_rollback_snapshot_and_defers_when_target_running() {
        let tmp = tempfile::tempdir().unwrap();
        let agent_dir = tmp.path().join("agent-src");
        fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        fs::write(
            agent_dir.join("sessions/chat.jsonl"),
            "{\"record_id\":\"r-mat-1\",\"session_id\":\"sess-mat\",\"role\":\"user\",\"message\":{\"text\":\"Check /Users/alice/work/src/lib.rs\"}}\n",
        )
        .unwrap();

        let mut engine = LoomEngine::open(&tmp.path().join("loom-data")).unwrap();
        engine.bind_root(
            "agentdata",
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: agent_dir,
            },
        );
        let yaml = "version: 1\nkind: Adapter\nid: mat-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        engine.activate_adapter_yaml(yaml).unwrap();
        SyncPipeline::capture_adapter(
            &mut engine,
            "ws-demo",
            "mat-cli",
            "alice-mac",
            WorkspaceSyncMode::HistoryOnly,
            None,
        )
        .unwrap();

        let hits = engine.catalog.search("", None, None, 10).unwrap();
        let rec_id = hits[0].record_id.clone();
        let out_dir = tmp.path().join("win-agent-sessions");
        fs::create_dir_all(&out_dir).unwrap();
        let existing_file = out_dir.join("custom.jsonl");
        fs::write(&existing_file, "{\"old\":true}\n").unwrap();

        let deferred = materialize_session_jsonl(
            &mut engine,
            MaterializeRequest {
                session_id: rec_id.clone(),
                target_dir: out_dir.clone(),
                filename: Some("custom.jsonl".into()),
                path_rewrites: vec![],
                barrier: WriteBarrierStatus::TargetRunning { pids: vec![4242] },
            },
        )
        .unwrap();
        assert!(matches!(
            deferred.outcome,
            ApplyOutcome::QueuedWaitingExit { .. }
        ));
        assert_eq!(
            fs::read_to_string(&existing_file).unwrap(),
            "{\"old\":true}\n"
        );

        let applied = materialize_session_jsonl(
            &mut engine,
            MaterializeRequest {
                session_id: rec_id,
                target_dir: out_dir.clone(),
                filename: Some("custom.jsonl".into()),
                path_rewrites: vec![PathRewriteRule {
                    from_prefix: "/Users/alice/work".into(),
                    to_prefix: r"E:\work".into(),
                }],
                barrier: WriteBarrierStatus::VerifiedStopped,
            },
        )
        .unwrap();
        let snap_id = applied.snapshot_id.clone().unwrap();
        assert!(applied.rewritten_paths >= 1);
        let written = fs::read_to_string(&existing_file).unwrap();
        assert!(written.contains(r"E:\\work\\src\\lib.rs"));

        let restored = engine
            .rollback
            .restore_snapshot(&snap_id, &out_dir)
            .unwrap();
        assert_eq!(restored.restored_files, 1);
        assert_eq!(
            fs::read_to_string(&existing_file).unwrap(),
            "{\"old\":true}\n"
        );
    }

    #[test]
    fn rewrites_windows_drive_paths_case_insensitively_inside_jsonl_with_boundary_safety() {
        let rules = vec![PathRewriteRule {
            from_prefix: r"E:\DemoProj".into(),
            to_prefix: "/Users/alice/DemoProj".into(),
        }];
        let raw_jsonl = concat!(
            "{\"type\":\"session\",\"cwd\":\"e:/DemoProj\",\"note\":\"See E:\\\\DemoProj\\\\src\\\\main.rs and e:\\\\demoproj/Cargo.toml\"}\n",
            "{\"role\":\"user\",\"text\":\"Leave E:\\\\DemoProjExtra\\\\file.rs and TREE:\\\\DemoProj\\\\x.rs untouched\"}\n"
        );
        let (rewritten, count, rewritten_paths) =
            rewrite_native_jsonl_lines(raw_jsonl, &rules).unwrap();
        assert_eq!(count, 2);
        assert_eq!(rewritten_paths, 3);
        let lines: Vec<Value> = rewritten
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .collect();
        assert_eq!(lines[0]["cwd"], "/Users/alice/DemoProj");
        assert_eq!(
            lines[0]["note"],
            "See /Users/alice/DemoProj/src/main.rs and /Users/alice/DemoProj/Cargo.toml"
        );
        assert_eq!(
            lines[1]["text"],
            r"Leave E:\DemoProjExtra\file.rs and TREE:\DemoProj\x.rs untouched"
        );
    }

    #[test]
    fn native_jsonl_writeback_supports_new_copy_overwrite_snapshot_and_echo_loop_prevention() {
        use crate::pipeline::load_materialized_ledger;
        use std::io::Write;

        let tmp = tempfile::tempdir().unwrap();
        let src_agent_dir = tmp.path().join("agent-src");
        fs::create_dir_all(src_agent_dir.join("sessions")).unwrap();
        fs::write(
            src_agent_dir.join("sessions/chat.jsonl"),
            concat!(
                "{\"type\":\"session\",\"id\":\"sess-echo\",\"cwd\":\"E:\\\\DemoProj\"}\n",
                "{\"record_id\":\"r1\",\"session_id\":\"sess-echo\",\"role\":\"user\",\"message\":{\"text\":\"Check e:/DemoProj/src/lib.rs\"}}\n"
            ),
        )
        .unwrap();

        let mut engine_a = LoomEngine::open(&tmp.path().join("node-a")).unwrap();
        let mut engine_b = LoomEngine::open(&tmp.path().join("node-b")).unwrap();
        let yaml = "version: 1\nkind: Adapter\nid: echo-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: utf8-lines\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n";

        engine_a.bind_root(
            "agentdata",
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: src_agent_dir,
            },
        );
        engine_a.activate_adapter_yaml(yaml).unwrap();

        let cap_a = SyncPipeline::capture_adapter(
            &mut engine_a,
            "demoproj",
            "echo-cli",
            "dev-win",
            WorkspaceSyncMode::HistoryOnly,
            None,
        )
        .unwrap();
        let bundle_id = cap_a.outbox_bundle_id.unwrap();
        let bundle_bytes = engine_a.store.read_outbox_bundle(&bundle_id).unwrap();
        SyncPipeline::ingest_bundle_bytes(&mut engine_b, &bundle_bytes)
            .unwrap()
            .unwrap();

        let dst_agent_dir = tmp.path().join("agent-dst");
        let dst_sessions_dir = dst_agent_dir.join("sessions");
        fs::create_dir_all(&dst_sessions_dir).unwrap();
        let existing_file = dst_sessions_dir.join("chat.jsonl");
        fs::write(&existing_file, "{\"existing\":true}\n").unwrap();

        let new_copy_res = materialize_native_session_jsonl(
            &mut engine_b,
            NativeMaterializeRequest {
                session_ref: "sess-echo".into(),
                preferred_origin_device: Some("dev-win".into()),
                target_dir: dst_sessions_dir.clone(),
                filename: Some("chat.jsonl".into()),
                overwrite_mode: MaterializeOverwriteMode::NewCopy,
                path_rewrites: vec![PathRewriteRule {
                    from_prefix: r"E:\DemoProj".into(),
                    to_prefix: "/Users/alice/DemoProj".into(),
                }],
                barrier: WriteBarrierStatus::VerifiedStopped,
                custom_jsonl: None,
            },
        )
        .unwrap();
        assert!(matches!(new_copy_res.outcome, ApplyOutcome::Applied { .. }));
        assert_eq!(
            fs::read_to_string(&existing_file).unwrap(),
            "{\"existing\":true}\n"
        );
        let copy_path = PathBuf::from(new_copy_res.written_path.clone().unwrap());
        assert_ne!(copy_path, existing_file);
        assert!(copy_path.exists());
        let copy_content = fs::read_to_string(&copy_path).unwrap();
        assert!(copy_content.contains("/Users/alice/DemoProj/src/lib.rs"));

        let overwrite_res = materialize_native_session_jsonl(
            &mut engine_b,
            NativeMaterializeRequest {
                session_ref: "sess-echo".into(),
                preferred_origin_device: Some("dev-win".into()),
                target_dir: dst_sessions_dir.clone(),
                filename: Some("chat.jsonl".into()),
                overwrite_mode: MaterializeOverwriteMode::Overwrite,
                path_rewrites: vec![PathRewriteRule {
                    from_prefix: r"E:\DemoProj".into(),
                    to_prefix: "/Users/alice/DemoProj".into(),
                }],
                barrier: WriteBarrierStatus::VerifiedStopped,
                custom_jsonl: None,
            },
        )
        .unwrap();
        let overwrite_snap = overwrite_res.snapshot_id.clone().unwrap();
        assert_eq!(
            overwrite_res.written_path.as_deref(),
            Some(existing_file.to_string_lossy().as_ref())
        );
        let ledger = load_materialized_ledger(engine_b.data_dir()).unwrap();
        assert_eq!(ledger.len(), 2);

        engine_b.bind_root(
            "agentdata",
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: dst_agent_dir.clone(),
            },
        );
        engine_b.activate_adapter_yaml(yaml).unwrap();

        let cap_echo = SyncPipeline::capture_adapter(
            &mut engine_b,
            "demoproj",
            "echo-cli",
            "dev-mac",
            WorkspaceSyncMode::HistoryOnly,
            None,
        )
        .unwrap();
        assert_eq!(cap_echo.captured_records, 0);
        assert!(cap_echo.outbox_bundle_id.is_none());

        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&existing_file)
            .unwrap();
        writeln!(
            f,
            "{{\"record_id\":\"r2\",\"session_id\":\"sess-echo\",\"role\":\"user\",\"message\":{{\"text\":\"New local turn after sync\"}}}}"
        )
        .unwrap();
        drop(f);

        let cap_after_edit = SyncPipeline::capture_adapter(
            &mut engine_b,
            "demoproj",
            "echo-cli",
            "dev-mac",
            WorkspaceSyncMode::HistoryOnly,
            None,
        )
        .unwrap();
        assert!(cap_after_edit.captured_records >= 1);
        assert!(cap_after_edit.outbox_bundle_id.is_some());

        let restored = engine_b
            .rollback
            .restore_snapshot(&overwrite_snap, &dst_sessions_dir)
            .unwrap();
        assert_eq!(restored.restored_files, 1);
        assert_eq!(
            fs::read_to_string(&existing_file).unwrap(),
            "{\"existing\":true}\n"
        );
    }

    #[test]
    fn builds_chronological_deduplicated_consolidated_markdown() {
        let entries = vec![
            (
                "2026-12-02T10:00:00Z".into(),
                "dev-win".into(),
                "Session B".into(),
                "Fixed Windows path scan".into(),
            ),
            (
                "2026-12-01T09:00:00Z".into(),
                "dev-mac".into(),
                "Session A".into(),
                "Initial core design".into(),
            ),
            (
                "2026-12-02T11:00:00Z".into(),
                "dev-win".into(),
                "Session B".into(),
                "Fixed   Windows path scan".into(),
            ),
        ];
        let md = build_deterministic_consolidated_markdown(
            "alphaapp",
            Some("/Users/alice/AlphaApp"),
            &entries,
        );
        assert!(md.contains("# Consolidated Handoff: alphaapp"));
        assert!(md.contains("/Users/alice/AlphaApp"));
        assert!(md.contains("- Entries: 2"));
        let idx_a = md.find("Initial core design").unwrap();
        let idx_b = md.find("Fixed Windows path scan").unwrap();
        assert!(idx_a < idx_b);
    }

    #[test]
    fn native_materialize_preserves_nested_relative_path_and_rollback_subdir() {
        let tmp = tempfile::tempdir().unwrap();
        let src_agent_dir = tmp.path().join("agent-src");
        fs::create_dir_all(src_agent_dir.join("sessions").join("sub")).unwrap();
        fs::write(
            src_agent_dir.join("sessions/sub/chat.jsonl"),
            concat!(
                "{\"type\":\"session\",\"id\":\"sess-nested\",\"cwd\":\"/Users/alice/NestedProj\"}\n",
                "{\"record_id\":\"rn1\",\"session_id\":\"sess-nested\",\"role\":\"user\",\"message\":{\"text\":\"Nested path check\"}}\n"
            ),
        )
        .unwrap();

        let mut engine_a = LoomEngine::open(&tmp.path().join("node-a")).unwrap();
        let mut engine_b = LoomEngine::open(&tmp.path().join("node-b")).unwrap();
        let yaml = "version: 1\nkind: Adapter\nid: nested-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: utf8-lines\n    rootId: agentdata\n    glob: ['**', '*.jsonl']\n";
        engine_a.bind_root(
            "agentdata",
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: src_agent_dir,
            },
        );
        engine_a.activate_adapter_yaml(yaml).unwrap();

        let cap = SyncPipeline::capture_adapter(
            &mut engine_a,
            "nestedproj",
            "nested-cli",
            "dev-mac",
            WorkspaceSyncMode::HistoryOnly,
            None,
        )
        .unwrap();
        let bundle_id = cap.outbox_bundle_id.unwrap();
        let bundle_bytes = engine_a.store.read_outbox_bundle(&bundle_id).unwrap();
        let ingested = SyncPipeline::ingest_bundle_bytes(&mut engine_b, &bundle_bytes)
            .unwrap()
            .unwrap();
        assert_eq!(ingested.raw_sessions.len(), 1);
        assert_eq!(
            ingested.raw_sessions[0].relative_path,
            vec!["sessions", "sub", "chat.jsonl"]
        );

        let target_root = tmp.path().join("target-root");
        let expected_subdir = target_root.join("sessions").join("sub");
        fs::create_dir_all(&expected_subdir).unwrap();
        let expected_file = expected_subdir.join("chat.jsonl");
        fs::write(&expected_file, "{\"preexisting\":true}\n").unwrap();

        let res = materialize_native_session_jsonl(
            &mut engine_b,
            NativeMaterializeRequest {
                session_ref: "sess-nested".into(),
                preferred_origin_device: Some("dev-mac".into()),
                target_dir: target_root.clone(),
                filename: None,
                overwrite_mode: MaterializeOverwriteMode::Overwrite,
                path_rewrites: vec![],
                barrier: WriteBarrierStatus::VerifiedStopped,
                custom_jsonl: None,
            },
        )
        .unwrap();
        assert!(matches!(res.outcome, ApplyOutcome::Applied { .. }));
        assert_eq!(
            res.written_path.as_deref(),
            Some(expected_file.to_string_lossy().as_ref())
        );
        let written = fs::read_to_string(&expected_file).unwrap();
        assert!(written.contains("Nested path check"));

        let snap_id = res.snapshot_id.unwrap();
        let restored = engine_b
            .rollback
            .restore_snapshot(&snap_id, &expected_subdir)
            .unwrap();
        assert_eq!(restored.restored_files, 1);
        assert_eq!(
            fs::read_to_string(&expected_file).unwrap(),
            "{\"preexisting\":true}\n"
        );
    }

    #[test]
    fn materialize_session_jsonl_matches_string_session_ref_and_writes_real_origin_device() {
        let tmp = tempfile::tempdir().unwrap();
        let agent_dir = tmp.path().join("agent-src");
        fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        fs::write(
            agent_dir.join("sessions/chat.jsonl"),
            "{\"record_id\":\"r-sref-1\",\"session_id\":\"sess-direct-lookup\",\"role\":\"user\",\"message\":{\"text\":\"Verify direct sessionRef lookup\"}}\n",
        )
        .unwrap();

        let mut engine = LoomEngine::open(&tmp.path().join("loom-data")).unwrap();
        engine.bind_root(
            "agentdata",
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: agent_dir,
            },
        );
        let yaml = "version: 1\nkind: Adapter\nid: sref-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        engine.activate_adapter_yaml(yaml).unwrap();
        SyncPipeline::capture_adapter(
            &mut engine,
            "ws-sref",
            "sref-cli",
            "alice-mac-pro",
            WorkspaceSyncMode::HistoryOnly,
            None,
        )
        .unwrap();

        let out_dir = tmp.path().join("handoff-out");
        let res = materialize_session_jsonl(
            &mut engine,
            MaterializeRequest {
                session_id: "sess-direct-lookup".into(),
                target_dir: out_dir.clone(),
                filename: None,
                path_rewrites: vec![],
                barrier: WriteBarrierStatus::VerifiedStopped,
            },
        )
        .unwrap();
        assert!(matches!(res.outcome, ApplyOutcome::Applied { .. }));
        assert_eq!(res.record_count, 1);
        let written_path = PathBuf::from(res.written_path.unwrap());
        let text = fs::read_to_string(&written_path).unwrap();
        let header: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!(header["sessionId"], "sess-direct-lookup");
        assert_eq!(header["originDevice"], "alice-mac-pro");
        assert_eq!(header["recordCount"], 1);
    }
}
