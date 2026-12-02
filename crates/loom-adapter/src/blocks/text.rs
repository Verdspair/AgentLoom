use super::{CaptureResult, LogicalFields, LogicalRecord, build_record};
use crate::path_ref::local_component_allowed;
use crate::scan::{
    file_identity_of_file, file_identity_of_path, hard_denied_component, is_sensitive_name,
    open_regular, ordinary_file, strict_json,
};
use crate::{
    AdapterError, FieldMap, Issue, IssueCode, PathRef, ScanLimits, TextEncoding, TextLogSpec,
    digest_bytes, digest_json, is_digest, is_slug,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Instant;

const CONTEXT_WINDOW_BYTES: usize = 256;
const MAX_POINTER_LEN: usize = 512;
const MAX_POINTER_DEPTH: usize = 32;
const MAX_JSON_DEPTH: usize = 64;
const READ_CHUNK_BYTES: usize = 8192;
const FINGERPRINT_DOMAIN: &str = "agentloom/text-log/v1/fingerprint";
const UTF8_SESSION_DOMAIN: &str = "agentloom/text-log/v1/utf8-session";
const RECORD_IDENTITY_DOMAIN: &str = "agentloom/text-log/v1/record";

pub struct TextLogBlock;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextCursor {
    pub source_id: String,
    pub path_ref: PathRef,
    pub file_identity: String,
    pub generation: u64,
    pub offset: u64,
    pub record_index: u64,
    pub prefix_digest: String,
    pub prefix_len: usize,
    pub context_digest: String,
    pub context_len: usize,
    pub observed_shapes: BTreeMap<String, BTreeSet<String>>,
}

struct CompiledPointer {
    raw: String,
    tokens: Vec<String>,
}

struct CompiledFields {
    id: Option<CompiledPointer>,
    session_id: CompiledPointer,
    role: Option<CompiledPointer>,
    text: CompiledPointer,
    timestamp: Option<CompiledPointer>,
    parent_session_id: Option<CompiledPointer>,
    task_id: Option<CompiledPointer>,
    artifact_id: Option<CompiledPointer>,
}

enum CompiledSpec {
    Jsonl(Box<CompiledFields>),
    Utf8Lines,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Utf8SessionIdentity<'a> {
    domain: &'static str,
    source_id: &'a str,
    path_ref: &'a PathRef,
    generation: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TextRecordIdentity<'a> {
    domain: &'static str,
    path_ref: &'a PathRef,
    generation: u64,
    record_index: u64,
    byte_offset: u64,
    content_digest: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SelectedFieldEvidence<'a> {
    pointer: &'a str,
    observed_kinds: BTreeSet<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TextFingerprintEvidence<'a> {
    domain: &'static str,
    encoding: &'static str,
    framing: &'static str,
    selected_fields: BTreeMap<&'static str, SelectedFieldEvidence<'a>>,
}

struct CursorState {
    generation: u64,
    start_offset: u64,
    record_index: u64,
    observed_shapes: BTreeMap<String, BTreeSet<String>>,
    resumed_from_offset: Option<(u64, usize, String, usize, String)>,
}

struct ContextAnchors {
    prefix_bytes: Vec<u8>,
    prefix_digest: String,
    context_bytes: Vec<u8>,
    context_digest: String,
}

impl TextLogBlock {
    pub fn collect(
        path: &Path,
        path_ref: &PathRef,
        source_id: &str,
        spec: &TextLogSpec,
        limits: &ScanLimits,
        cursor: Option<&TextCursor>,
    ) -> Result<(CaptureResult, TextCursor), AdapterError> {
        collect_inner(path, path_ref, source_id, spec, limits, cursor, || {})
    }
}

fn collect_inner<F: FnOnce()>(
    path: &Path,
    path_ref: &PathRef,
    source_id: &str,
    spec: &TextLogSpec,
    limits: &ScanLimits,
    cursor: Option<&TextCursor>,
    before_stability_check: F,
) -> Result<(CaptureResult, TextCursor), AdapterError> {
    let started = Instant::now();
    validate_inputs(path, path_ref, source_id, spec, cursor)?;
    let compiled = compile_spec(spec)?;
    if limits.max_duration.is_zero() {
        return Err(AdapterError::limit(
            "Text log capture reached its time limit",
        ));
    }

    let mut file = open_regular(path)?;
    let meta_before = file
        .metadata()
        .map_err(|_| AdapterError::unavailable("Text log metadata is unavailable"))?;
    if !ordinary_file(&meta_before) {
        return Err(AdapterError::path("Source is not an ordinary file"));
    }
    let id_before = file_identity_of_file(&file, &meta_before);
    let len_before = meta_before.len();
    let mtime_before = meta_before.modified().ok();

    let state = resolve_cursor_state(&mut file, &id_before, len_before, cursor)?;
    let generation = state.generation;
    let start_offset = state.start_offset;
    let mut current_record_index = state.record_index;
    let mut observed_shapes = state.observed_shapes;

    let utf8_session_id = match compiled {
        CompiledSpec::Utf8Lines => Some(digest_json(&Utf8SessionIdentity {
            domain: UTF8_SESSION_DOMAIN,
            source_id,
            path_ref,
            generation,
        })?),
        CompiledSpec::Jsonl(_) => None,
    };

    let available = len_before.saturating_sub(start_offset);
    let byte_budget = limits.max_file_bytes.min(limits.max_total_bytes);
    let read_cap = available.min(byte_budget);

    let mut records = Vec::new();
    let mut issues = Vec::new();
    let mut committed_offset = start_offset;
    let mut line_start_offset = start_offset;
    let mut line_buf = Vec::new();
    let mut seen_prefix = Vec::new();
    let mut seen_tail = Vec::new();
    let mut bytes_read = 0_u64;
    let mut hit_record_limit = false;
    let mut hit_time_limit = false;

    if available > 0 && limits.max_records == 0 {
        return Err(AdapterError::limit(
            "Text log capture reached its record limit",
        ));
    }
    if available > 0 && read_cap == 0 {
        return Err(AdapterError::limit("Text log exceeds its byte limit"));
    }

    if read_cap > 0 {
        file.seek(SeekFrom::Start(start_offset))
            .map_err(|_| AdapterError::unavailable("Text log seek is unavailable"))?;
        let mut chunk = [0_u8; READ_CHUNK_BYTES];
        'read_loop: while bytes_read < read_cap {
            if started.elapsed() >= limits.max_duration {
                if records.is_empty() {
                    return Err(AdapterError::limit(
                        "Text log capture reached its time limit",
                    ));
                }
                hit_time_limit = true;
                break;
            }
            if records.len() >= limits.max_records {
                hit_record_limit = true;
                break;
            }
            let remaining = (read_cap - bytes_read).min(READ_CHUNK_BYTES as u64) as usize;
            let count = file
                .read(&mut chunk[..remaining])
                .map_err(|_| AdapterError::unavailable("Text log read is unavailable"))?;
            if count == 0 {
                return Err(AdapterError::new(
                    IssueCode::Busy,
                    "Text log changed during read",
                ));
            }
            bytes_read += count as u64;
            let mut slice = &chunk[..count];
            while let Some(newline_pos) = slice.iter().position(|byte| *byte == b'\n') {
                if started.elapsed() >= limits.max_duration {
                    if records.is_empty() {
                        return Err(AdapterError::limit(
                            "Text log capture reached its time limit",
                        ));
                    }
                    hit_time_limit = true;
                    break 'read_loop;
                }
                if records.len() >= limits.max_records {
                    hit_record_limit = true;
                    break 'read_loop;
                }
                let piece = &slice[..=newline_pos];
                let raw_len = line_buf.len().saturating_add(piece.len());
                if raw_len > limits.max_record_bytes.saturating_add(2) {
                    return Err(AdapterError::limit(
                        "Text log record exceeds its byte limit",
                    ));
                }
                line_buf.extend_from_slice(piece);
                let frame = line_buf
                    .strip_suffix(b"\n")
                    .map(|value| value.strip_suffix(b"\r").unwrap_or(value))
                    .ok_or_else(|| AdapterError::bad_input("Text log framing is invalid"))?;
                if frame.len() > limits.max_record_bytes {
                    return Err(AdapterError::limit(
                        "Text log record exceeds its byte limit",
                    ));
                }
                let record = parse_line(
                    frame,
                    source_id,
                    path_ref,
                    generation,
                    current_record_index,
                    line_start_offset,
                    &compiled,
                    utf8_session_id.as_deref(),
                    &mut observed_shapes,
                )?;
                if start_offset == 0 && seen_prefix.len() < CONTEXT_WINDOW_BYTES {
                    let needed = CONTEXT_WINDOW_BYTES - seen_prefix.len();
                    let take = needed.min(line_buf.len());
                    seen_prefix.extend_from_slice(&line_buf[..take]);
                }
                push_tail_bytes(&mut seen_tail, &line_buf);
                records.push(record);
                committed_offset = line_start_offset
                    .checked_add(line_buf.len() as u64)
                    .ok_or_else(|| AdapterError::limit("Text log offset overflow"))?;
                line_start_offset = committed_offset;
                current_record_index = current_record_index
                    .checked_add(1)
                    .ok_or_else(|| AdapterError::limit("Text log record index overflow"))?;
                line_buf.clear();
                slice = &slice[newline_pos + 1..];
            }
            if !slice.is_empty() {
                let pending_len = line_buf.len().saturating_add(slice.len());
                if pending_len > limits.max_record_bytes.saturating_add(1) {
                    return Err(AdapterError::limit(
                        "Text log record exceeds its byte limit",
                    ));
                }
                line_buf.extend_from_slice(slice);
            }
        }
    }

    before_stability_check();

    let mut complete = true;
    if hit_record_limit {
        complete = false;
        issues.push(
            Issue::warning(
                IssueCode::Limit,
                "Text log capture reached its record limit",
            )
            .with_source_id(source_id),
        );
    } else if hit_time_limit {
        complete = false;
        issues.push(
            Issue::warning(IssueCode::Limit, "Text log capture reached its time limit")
                .with_source_id(source_id),
        );
    } else if available > read_cap {
        if records.is_empty() {
            return Err(AdapterError::limit("Text log exceeds its byte limit"));
        }
        complete = false;
        issues.push(
            Issue::warning(IssueCode::Limit, "Text log capture reached its byte limit")
                .with_source_id(source_id),
        );
    } else if !line_buf.is_empty() {
        complete = false;
        issues.push(
            Issue::info(
                IssueCode::Busy,
                "Incomplete trailing text log line was deferred",
            )
            .with_source_id(source_id),
        );
    }

    if let Some((prev_offset, prev_prefix_len, prev_prefix_digest, prev_ctx_len, prev_ctx_digest)) =
        state.resumed_from_offset
        && !verify_context_anchors(
            &mut file,
            prev_offset,
            prev_prefix_len,
            &prev_prefix_digest,
            prev_ctx_len,
            &prev_ctx_digest,
        )?
    {
        return Err(AdapterError::new(
            IssueCode::Busy,
            "Text log content changed during read",
        ));
    }

    let anchors = compute_context_anchors(&mut file, committed_offset)?;
    if start_offset == 0 && anchors.prefix_bytes != seen_prefix {
        return Err(AdapterError::new(
            IssueCode::Busy,
            "Text log content changed during read",
        ));
    }
    if !seen_tail.is_empty() && !anchors.context_bytes.ends_with(&seen_tail) {
        return Err(AdapterError::new(
            IssueCode::Busy,
            "Text log content changed during read",
        ));
    }

    let meta_after = file
        .metadata()
        .map_err(|_| AdapterError::unavailable("Text log metadata is unavailable"))?;
    if !ordinary_file(&meta_after) || file_identity_of_file(&file, &meta_after) != id_before {
        return Err(AdapterError::new(
            IssueCode::Busy,
            "Text log identity changed during read",
        ));
    }
    if meta_after.len() < len_before || meta_after.len() < committed_offset {
        return Err(AdapterError::new(
            IssueCode::Busy,
            "Text log was truncated during read",
        ));
    }
    let path_meta = fs::symlink_metadata(path)
        .map_err(|_| AdapterError::new(IssueCode::Busy, "Text log path changed during read"))?;
    if !ordinary_file(&path_meta) || file_identity_of_path(path, &path_meta) != id_before {
        return Err(AdapterError::new(
            IssueCode::Busy,
            "Text log path changed during read",
        ));
    }
    if meta_after.len() == len_before && meta_after.modified().ok() != mtime_before {
        return Err(AdapterError::new(
            IssueCode::Busy,
            "Text log was modified in place during read",
        ));
    }
    if meta_after.len() > len_before && complete {
        complete = false;
        issues.push(
            Issue::info(
                IssueCode::Busy,
                "Text log grew during read and requires another pass",
            )
            .with_source_id(source_id),
        );
    }

    let fingerprint = build_fingerprint(&compiled, &observed_shapes)?;
    let next_cursor = TextCursor {
        source_id: source_id.to_owned(),
        path_ref: path_ref.clone(),
        file_identity: id_before,
        generation,
        offset: committed_offset,
        record_index: current_record_index,
        prefix_digest: anchors.prefix_digest,
        prefix_len: anchors.prefix_bytes.len(),
        context_digest: anchors.context_digest,
        context_len: anchors.context_bytes.len(),
        observed_shapes,
    };

    Ok((
        CaptureResult {
            records,
            fingerprint,
            issues,
            complete,
        },
        next_cursor,
    ))
}

fn push_tail_bytes(tail: &mut Vec<u8>, bytes: &[u8]) {
    if bytes.len() >= CONTEXT_WINDOW_BYTES {
        tail.clear();
        tail.extend_from_slice(&bytes[bytes.len() - CONTEXT_WINDOW_BYTES..]);
        return;
    }
    let total = tail.len() + bytes.len();
    if total > CONTEXT_WINDOW_BYTES {
        tail.drain(..total - CONTEXT_WINDOW_BYTES);
    }
    tail.extend_from_slice(bytes);
}

fn validate_inputs(
    path: &Path,
    path_ref: &PathRef,
    source_id: &str,
    spec: &TextLogSpec,
    cursor: Option<&TextCursor>,
) -> Result<(), AdapterError> {
    if !is_slug(source_id) {
        return Err(AdapterError::bad_input("Source identifier is invalid"));
    }
    if !is_slug(&spec.root_id) {
        return Err(AdapterError::schema("Text log root identifier is invalid"));
    }
    if path_ref.root_id() != spec.root_id {
        return Err(AdapterError::path(
            "Logical path root does not match text log source",
        ));
    }
    if path_ref.segments().is_empty() {
        return Err(AdapterError::path(
            "Text log target requires a file segment",
        ));
    }
    if !spec.glob.matches(path_ref.segments()) {
        return Err(AdapterError::path(
            "Logical path does not match text log glob",
        ));
    }
    for segment in path_ref.segments() {
        if !local_component_allowed(segment) {
            return Err(AdapterError::path(
                "Text log path component is not portable",
            ));
        }
        if is_sensitive_name(segment) {
            return Err(AdapterError::new(
                IssueCode::Sensitive,
                "Sensitive text log path is denied",
            ));
        }
        if hard_denied_component(segment) {
            return Err(AdapterError::denied("Text log path component is denied"));
        }
    }
    let Some(file_name) = path.file_name().and_then(|value| value.to_str()) else {
        return Err(AdapterError::path("Text log file name is invalid"));
    };
    if is_sensitive_name(file_name) {
        return Err(AdapterError::new(
            IssueCode::Sensitive,
            "Sensitive text log path is denied",
        ));
    }
    if hard_denied_component(file_name) {
        return Err(AdapterError::denied("Text log path component is denied"));
    }
    if path_ref.segments().last().map(String::as_str) != Some(file_name) {
        return Err(AdapterError::path(
            "Physical path does not match logical path file name",
        ));
    }
    if let Some(expected) = spec.expected_fingerprint.as_deref()
        && !is_digest(expected)
    {
        return Err(AdapterError::schema(
            "Expected fingerprint must be a valid sha256 digest",
        ));
    }
    if let Some(prev) = cursor {
        if prev.source_id != source_id || prev.path_ref != *path_ref {
            return Err(AdapterError::bad_input(
                "Cursor does not match source or logical path",
            ));
        }
        if prev.generation == 0 {
            return Err(AdapterError::bad_input(
                "Cursor generation must be positive",
            ));
        }
        if prev.prefix_len > CONTEXT_WINDOW_BYTES || prev.context_len > CONTEXT_WINDOW_BYTES {
            return Err(AdapterError::bad_input(
                "Cursor context window exceeds its limit",
            ));
        }
        if prev.offset < prev.prefix_len as u64 || prev.offset < prev.context_len as u64 {
            return Err(AdapterError::bad_input(
                "Cursor offset is inconsistent with context length",
            ));
        }
        if prev.offset == 0 {
            if prev.record_index != 0 || prev.prefix_len != 0 || prev.context_len != 0 {
                return Err(AdapterError::bad_input(
                    "Zero-offset cursor must not carry records or context",
                ));
            }
        } else if prev.record_index == 0
            || prev.prefix_len == 0
            || prev.context_len == 0
            || !is_digest(&prev.prefix_digest)
            || !is_digest(&prev.context_digest)
        {
            return Err(AdapterError::bad_input(
                "Cursor endpoint context is invalid",
            ));
        }
    }
    Ok(())
}

fn compile_spec(spec: &TextLogSpec) -> Result<CompiledSpec, AdapterError> {
    match spec.encoding {
        TextEncoding::Jsonl => {
            let fields = spec.fields.as_ref().ok_or_else(|| {
                AdapterError::schema("JSONL text log requires an explicit field map")
            })?;
            Ok(CompiledSpec::Jsonl(Box::new(compile_field_map(fields)?)))
        }
        TextEncoding::Utf8Lines => {
            if spec.fields.is_some() {
                return Err(AdapterError::schema(
                    "UTF-8 line text log must not define a field map",
                ));
            }
            Ok(CompiledSpec::Utf8Lines)
        }
    }
}

fn compile_field_map(fields: &FieldMap) -> Result<CompiledFields, AdapterError> {
    Ok(CompiledFields {
        id: fields.id.as_deref().map(parse_json_pointer).transpose()?,
        session_id: parse_json_pointer(&fields.session_id)?,
        role: fields.role.as_deref().map(parse_json_pointer).transpose()?,
        text: parse_json_pointer(&fields.text)?,
        timestamp: fields
            .timestamp
            .as_deref()
            .map(parse_json_pointer)
            .transpose()?,
        parent_session_id: fields
            .parent_session_id
            .as_deref()
            .map(parse_json_pointer)
            .transpose()?,
        task_id: fields
            .task_id
            .as_deref()
            .map(parse_json_pointer)
            .transpose()?,
        artifact_id: fields
            .artifact_id
            .as_deref()
            .map(parse_json_pointer)
            .transpose()?,
    })
}

fn parse_json_pointer(raw: &str) -> Result<CompiledPointer, AdapterError> {
    let char_count = raw.chars().count();
    if char_count == 0 || char_count > MAX_POINTER_LEN {
        return Err(AdapterError::schema("JSON pointer length is invalid"));
    }
    let Some(rest) = raw.strip_prefix('/') else {
        return Err(AdapterError::schema("JSON pointer must start with a slash"));
    };
    if raw.chars().any(char::is_control) {
        return Err(AdapterError::schema(
            "JSON pointer must not contain control characters",
        ));
    }
    let mut tokens = Vec::new();
    for segment in rest.split('/') {
        let mut decoded = String::with_capacity(segment.len());
        let mut chars = segment.chars();
        while let Some(character) = chars.next() {
            if character == '~' {
                match chars.next() {
                    Some('0') => decoded.push('~'),
                    Some('1') => decoded.push('/'),
                    _ => {
                        return Err(AdapterError::schema(
                            "JSON pointer contains an invalid escape",
                        ));
                    }
                }
            } else {
                decoded.push(character);
            }
        }
        if is_sensitive_name(&decoded) || is_sensitive_name(&decoded.replace(['-', '/'], "_")) {
            return Err(AdapterError::new(
                IssueCode::Sensitive,
                "Sensitive JSON pointer selector is denied",
            ));
        }
        tokens.push(decoded);
        if tokens.len() > MAX_POINTER_DEPTH {
            return Err(AdapterError::schema(
                "JSON pointer exceeds maximum nesting depth",
            ));
        }
    }
    Ok(CompiledPointer {
        raw: raw.to_owned(),
        tokens,
    })
}

fn resolve_cursor_state(
    file: &mut File,
    current_identity: &str,
    current_len: u64,
    cursor: Option<&TextCursor>,
) -> Result<CursorState, AdapterError> {
    let Some(prev) = cursor else {
        return Ok(CursorState {
            generation: 1,
            start_offset: 0,
            record_index: 0,
            observed_shapes: BTreeMap::new(),
            resumed_from_offset: None,
        });
    };
    let rotated = prev.file_identity != current_identity;
    let truncated = current_len < prev.offset;
    let context_valid = if !rotated && !truncated && prev.offset > 0 {
        verify_context_anchors(
            file,
            prev.offset,
            prev.prefix_len,
            &prev.prefix_digest,
            prev.context_len,
            &prev.context_digest,
        )?
    } else {
        !rotated && !truncated
    };
    if rotated || truncated || !context_valid {
        let next_generation = prev
            .generation
            .checked_add(1)
            .ok_or_else(|| AdapterError::limit("Text log generation overflow"))?;
        return Ok(CursorState {
            generation: next_generation,
            start_offset: 0,
            record_index: 0,
            observed_shapes: BTreeMap::new(),
            resumed_from_offset: None,
        });
    }
    let resumed = if prev.offset > 0 {
        Some((
            prev.offset,
            prev.prefix_len,
            prev.prefix_digest.clone(),
            prev.context_len,
            prev.context_digest.clone(),
        ))
    } else {
        None
    };
    Ok(CursorState {
        generation: prev.generation,
        start_offset: prev.offset,
        record_index: prev.record_index,
        observed_shapes: prev.observed_shapes.clone(),
        resumed_from_offset: resumed,
    })
}

fn verify_context_anchors(
    file: &mut File,
    offset: u64,
    prefix_len: usize,
    prefix_digest: &str,
    context_len: usize,
    context_digest: &str,
) -> Result<bool, AdapterError> {
    let Some(prefix_bytes) = read_exact_at(file, 0, prefix_len)? else {
        return Ok(false);
    };
    if digest_bytes(&prefix_bytes) != prefix_digest {
        return Ok(false);
    }
    let Some(context_start) = offset.checked_sub(context_len as u64) else {
        return Ok(false);
    };
    let Some(context_bytes) = read_exact_at(file, context_start, context_len)? else {
        return Ok(false);
    };
    Ok(digest_bytes(&context_bytes) == context_digest)
}

fn compute_context_anchors(file: &mut File, offset: u64) -> Result<ContextAnchors, AdapterError> {
    if offset == 0 {
        let empty = digest_bytes(b"");
        return Ok(ContextAnchors {
            prefix_bytes: Vec::new(),
            prefix_digest: empty.clone(),
            context_bytes: Vec::new(),
            context_digest: empty,
        });
    }
    let prefix_len =
        usize::try_from(offset.min(CONTEXT_WINDOW_BYTES as u64)).unwrap_or(CONTEXT_WINDOW_BYTES);
    let prefix_bytes = read_exact_at(file, 0, prefix_len)?
        .ok_or_else(|| AdapterError::new(IssueCode::Busy, "Text log was truncated during read"))?;
    let context_len = prefix_len;
    let context_start = offset - context_len as u64;
    let context_bytes = read_exact_at(file, context_start, context_len)?
        .ok_or_else(|| AdapterError::new(IssueCode::Busy, "Text log was truncated during read"))?;
    let prefix_digest = digest_bytes(&prefix_bytes);
    let context_digest = digest_bytes(&context_bytes);
    Ok(ContextAnchors {
        prefix_bytes,
        prefix_digest,
        context_bytes,
        context_digest,
    })
}

fn read_exact_at(
    file: &mut File,
    offset: u64,
    len: usize,
) -> Result<Option<Vec<u8>>, AdapterError> {
    if len == 0 {
        return Ok(Some(Vec::new()));
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|_| AdapterError::unavailable("Text log seek is unavailable"))?;
    let mut buffer = vec![0_u8; len];
    let mut filled = 0;
    while filled < len {
        let count = file
            .read(&mut buffer[filled..])
            .map_err(|_| AdapterError::unavailable("Text log read is unavailable"))?;
        if count == 0 {
            return Ok(None);
        }
        filled += count;
    }
    Ok(Some(buffer))
}

#[allow(clippy::too_many_arguments)]
fn parse_line(
    frame: &[u8],
    source_id: &str,
    path_ref: &PathRef,
    generation: u64,
    record_index: u64,
    byte_offset: u64,
    compiled: &CompiledSpec,
    utf8_session_id: Option<&str>,
    observed_shapes: &mut BTreeMap<String, BTreeSet<String>>,
) -> Result<LogicalRecord, AdapterError> {
    if frame.contains(&0) {
        return Err(AdapterError::bad_input(
            "Text log record contains a NUL byte",
        ));
    }
    let line = std::str::from_utf8(frame)
        .map_err(|_| AdapterError::bad_input("Text log record is not valid UTF-8"))?;
    let fields = match compiled {
        CompiledSpec::Jsonl(field_map) => {
            if frame.starts_with(&[0xEF, 0xBB, 0xBF]) {
                return Err(AdapterError::bad_input(
                    "JSONL record must not contain a UTF-8 BOM",
                ));
            }
            let value = strict_json(frame)?;
            if exceeds_json_depth(&value, MAX_JSON_DEPTH) {
                return Err(AdapterError::limit(
                    "JSONL record exceeds maximum nesting depth",
                ));
            }
            let Value::Object(object) = value else {
                return Err(AdapterError::schema("JSONL record must be a JSON object"));
            };
            project_jsonl(&object, field_map, observed_shapes)?
        }
        CompiledSpec::Utf8Lines => {
            let session_id = utf8_session_id
                .ok_or_else(|| AdapterError::schema("UTF-8 line session identifier is missing"))?;
            LogicalFields {
                session_id: session_id.to_owned(),
                text: line.to_owned(),
                ..LogicalFields::default()
            }
        }
    };
    let content_digest = digest_json(&fields)?;
    let identity = TextRecordIdentity {
        domain: RECORD_IDENTITY_DOMAIN,
        path_ref,
        generation,
        record_index,
        byte_offset,
        content_digest: &content_digest,
    };
    build_record(source_id, fields, &identity)
}

fn exceeds_json_depth(root: &Value, max_depth: usize) -> bool {
    let mut stack = vec![(root, 1_usize)];
    while let Some((value, depth)) = stack.pop() {
        if depth > max_depth {
            return true;
        }
        match value {
            Value::Object(map) => {
                for child in map.values() {
                    stack.push((child, depth + 1));
                }
            }
            Value::Array(items) => {
                for child in items {
                    stack.push((child, depth + 1));
                }
            }
            _ => {}
        }
    }
    false
}

fn project_jsonl(
    object: &Map<String, Value>,
    field_map: &CompiledFields,
    observed_shapes: &mut BTreeMap<String, BTreeSet<String>>,
) -> Result<LogicalFields, AdapterError> {
    let session_id =
        extract_required_string(object, "sessionId", &field_map.session_id, observed_shapes)?;
    let text = extract_required_string(object, "text", &field_map.text, observed_shapes)?;
    let id = extract_optional_string(object, "id", field_map.id.as_ref(), observed_shapes)?;
    let role = extract_optional_string(object, "role", field_map.role.as_ref(), observed_shapes)?;
    let timestamp = extract_optional_string(
        object,
        "timestamp",
        field_map.timestamp.as_ref(),
        observed_shapes,
    )?;
    let parent_session_id = extract_optional_string(
        object,
        "parentSessionId",
        field_map.parent_session_id.as_ref(),
        observed_shapes,
    )?;
    let task_id = extract_optional_string(
        object,
        "taskId",
        field_map.task_id.as_ref(),
        observed_shapes,
    )?;
    let artifact_id = extract_optional_string(
        object,
        "artifactId",
        field_map.artifact_id.as_ref(),
        observed_shapes,
    )?;
    Ok(LogicalFields {
        id,
        session_id,
        role,
        text,
        timestamp,
        parent_session_id,
        task_id,
        artifact_id,
    })
}

fn extract_required_string(
    object: &Map<String, Value>,
    logical_name: &str,
    pointer: &CompiledPointer,
    observed_shapes: &mut BTreeMap<String, BTreeSet<String>>,
) -> Result<String, AdapterError> {
    let Some(value) = resolve_object_pointer(object, &pointer.tokens)? else {
        return Err(AdapterError::schema("Required JSONL field is missing"));
    };
    let Value::String(text) = value else {
        return Err(AdapterError::schema(
            "Projected JSONL field must be a string",
        ));
    };
    observed_shapes
        .entry(logical_name.to_owned())
        .or_default()
        .insert("string".to_owned());
    Ok(text.clone())
}

fn extract_optional_string(
    object: &Map<String, Value>,
    logical_name: &str,
    pointer: Option<&CompiledPointer>,
    observed_shapes: &mut BTreeMap<String, BTreeSet<String>>,
) -> Result<Option<String>, AdapterError> {
    let Some(pointer) = pointer else {
        return Ok(None);
    };
    match resolve_object_pointer(object, &pointer.tokens)? {
        None => {
            observed_shapes
                .entry(logical_name.to_owned())
                .or_default()
                .insert("absent".to_owned());
            Ok(None)
        }
        Some(Value::String(text)) => {
            observed_shapes
                .entry(logical_name.to_owned())
                .or_default()
                .insert("string".to_owned());
            Ok(Some(text.clone()))
        }
        Some(_) => Err(AdapterError::schema(
            "Projected JSONL field must be a string",
        )),
    }
}

fn resolve_object_pointer<'a>(
    root: &'a Map<String, Value>,
    tokens: &[String],
) -> Result<Option<&'a Value>, AdapterError> {
    let Some((last, parents)) = tokens.split_last() else {
        return Err(AdapterError::schema("JSON pointer is invalid"));
    };
    let mut current = root;
    for token in parents {
        match current.get(token) {
            Some(Value::Object(next)) => current = next,
            Some(_) => {
                return Err(AdapterError::schema(
                    "JSON pointer may only traverse object members",
                ));
            }
            None => return Ok(None),
        }
    }
    Ok(current.get(last))
}

fn build_fingerprint(
    compiled: &CompiledSpec,
    observed_shapes: &BTreeMap<String, BTreeSet<String>>,
) -> Result<String, AdapterError> {
    match compiled {
        CompiledSpec::Jsonl(fields) => {
            let mut selected_fields = BTreeMap::new();
            let entries: [(&'static str, Option<&CompiledPointer>); 8] = [
                ("id", fields.id.as_ref()),
                ("sessionId", Some(&fields.session_id)),
                ("role", fields.role.as_ref()),
                ("text", Some(&fields.text)),
                ("timestamp", fields.timestamp.as_ref()),
                ("parentSessionId", fields.parent_session_id.as_ref()),
                ("taskId", fields.task_id.as_ref()),
                ("artifactId", fields.artifact_id.as_ref()),
            ];
            for (name, pointer) in entries {
                if let Some(pointer) = pointer {
                    selected_fields.insert(
                        name,
                        SelectedFieldEvidence {
                            pointer: &pointer.raw,
                            observed_kinds: observed_shapes.get(name).cloned().unwrap_or_default(),
                        },
                    );
                }
            }
            digest_json(&TextFingerprintEvidence {
                domain: FINGERPRINT_DOMAIN,
                encoding: "jsonl",
                framing: "newline-utf8",
                selected_fields,
            })
        }
        CompiledSpec::Utf8Lines => digest_json(&TextFingerprintEvidence {
            domain: FINGERPRINT_DOMAIN,
            encoding: "utf8-lines",
            framing: "newline-utf8",
            selected_fields: BTreeMap::new(),
        }),
    }
}

#[cfg(test)]
mod tests;
