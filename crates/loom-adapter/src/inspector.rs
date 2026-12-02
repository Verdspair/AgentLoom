use crate::blocks::{assets::local_git_worktree, sqlite::inspect_sqlite};
use crate::path_ref::{canonical_root, local_component_allowed, reparse_or_symlink};
use crate::scan::{
    ScanBudget, hard_denied_component, is_sensitive_name, open_regular, ordinary_file, strict_json,
};
use crate::{
    AdapterError, Capability, Completeness, Confidence, Finding, FindingKind, InspectResult,
    IssueCode, ScanLimits, Signal, SignalCode, digest_json,
};
use chrono::{Duration as ChronoDuration, Utc};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;
use uuid::Uuid;
use walkdir::WalkDir;

const MAX_FINDINGS: usize = 64;
const MAX_SAMPLE_BYTES: u64 = 128 * 1024;
const MAX_SAMPLE_RECORDS: usize = 64;

pub struct AutoInspector;

impl AutoInspector {
    pub fn inspect_directory(
        dir: impl AsRef<Path>,
        limits: &ScanLimits,
    ) -> Result<InspectResult, AdapterError> {
        inspect_directory(dir, limits)
    }
}

pub fn inspect_directory(
    dir: impl AsRef<Path>,
    limits: &ScanLimits,
) -> Result<InspectResult, AdapterError> {
    let root = canonical_root(dir.as_ref())?;
    let mut budget = ScanBudget::new(limits);
    let mut findings = Vec::new();
    let mut denied = BTreeSet::new();
    let mut partial = false;
    let mut has_unknown = false;
    if root
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_sensitive_name)
    {
        return Err(AdapterError::new(
            IssueCode::Sensitive,
            "The selected root is denied by a sensitive-name rule",
        ));
    }
    if budget.check().is_ok() && local_git_worktree(&root) {
        findings.push(finding(
            FindingKind::WorkspaceAssets,
            Confidence::Medium,
            vec![Capability::Inspect],
            vec![signal(SignalCode::LocalWorktree, None)],
            Some(digest_json(&("local_worktree", 1))?),
        ));
    }
    let mut walk = WalkDir::new(&root)
        .follow_links(false)
        .follow_root_links(false)
        .max_depth(limits.max_depth.saturating_add(1))
        .into_iter();
    while let Some(entry) = walk.next() {
        let entry = match entry {
            Ok(entry) if entry.depth() == 0 => continue,
            Ok(entry) => entry,
            Err(_) => {
                partial = true;
                continue;
            }
        };
        if budget.visit().is_err() || findings.len() >= MAX_FINDINGS - 1 {
            partial = true;
            break;
        }
        if entry.depth() > limits.max_depth {
            partial = true;
            continue;
        }
        let Some(name) = entry
            .file_name()
            .to_str()
            .filter(|name| local_component_allowed(name))
        else {
            if entry.file_type().is_dir() {
                walk.skip_current_dir();
            }
            denied.insert("path_escape".to_owned());
            continue;
        };
        if hard_denied_component(name) {
            if entry.file_type().is_dir() {
                walk.skip_current_dir();
            }
            if is_sensitive_name(name) {
                denied.insert("platform_login".to_owned());
            }
            continue;
        }
        let metadata = match fs::symlink_metadata(entry.path()) {
            Ok(metadata) => metadata,
            Err(_) => {
                partial = true;
                continue;
            }
        };
        if reparse_or_symlink(&metadata) {
            if entry.file_type().is_dir() {
                walk.skip_current_dir();
            }
            denied.insert("path_escape".to_owned());
            continue;
        }
        if metadata.is_dir() {
            continue;
        }
        if !ordinary_file(&metadata) {
            denied.insert("unknown_blob".to_owned());
            continue;
        }
        let sample_limits = budget.scoped_limits();
        let sample_cap = sample_limits
            .max_file_bytes
            .min(sample_limits.max_total_bytes)
            .min(MAX_SAMPLE_BYTES);
        let sample = match read_sample(entry.path(), metadata.len().min(sample_cap), &budget) {
            Ok(sample) => sample,
            Err(_) => {
                partial = true;
                continue;
            }
        };
        if budget.charge_bytes(sample.len() as u64).is_err() {
            partial = true;
            break;
        }
        if sample.starts_with(b"SQLite format 3\0") {
            let mut slice_limits = budget.scoped_limits();
            let bytes = match sqlite_extent(entry.path(), metadata.len(), &slice_limits) {
                Ok(bytes) => bytes,
                Err(error) => {
                    if error.code == IssueCode::Path {
                        denied.insert("path_escape".to_owned());
                    }
                    partial = true;
                    continue;
                }
            };
            if budget.charge_total_bytes(bytes).is_err() {
                partial = true;
                continue;
            }
            slice_limits.max_total_bytes = bytes;
            match inspect_sqlite(entry.path(), &slice_limits) {
                Ok(result) => {
                    denied.extend(result.denied_categories);
                    if result.ordinary_tables > 0 && result.safe_columns > 0 {
                        findings.push(finding(
                            FindingKind::SqliteSlice,
                            Confidence::High,
                            vec![Capability::Inspect, Capability::Capture, Capability::Uhl],
                            vec![
                                signal(SignalCode::OrdinaryTable, Some(result.ordinary_tables)),
                                signal(SignalCode::SafeColumns, Some(result.safe_columns)),
                            ],
                            Some(result.fingerprint),
                        ));
                    } else {
                        has_unknown = true;
                    }
                }
                Err(error) => {
                    partial = true;
                    if error.code == IssueCode::Sensitive {
                        denied.insert("platform_login".to_owned());
                    }
                    if error.code == IssueCode::Path {
                        denied.insert("path_escape".to_owned());
                    }
                }
            }
        } else if sample.is_empty() {
            partial |= metadata.len() > 0;
        } else {
            match text_evidence(
                &sample,
                name,
                limits.max_record_bytes,
                limits.max_records,
                &budget,
            )? {
                Some(result) => findings.push(result),
                None => {
                    has_unknown = true;
                    if std::str::from_utf8(&sample).is_err() || sample.contains(&0) {
                        denied.insert("unknown_blob".to_owned());
                    }
                }
            }
            partial |= metadata.len() > sample.len() as u64;
        }
    }
    partial |= budget.check().is_err();
    if partial || has_unknown {
        let mut signals = Vec::new();
        if has_unknown {
            signals.push(signal(SignalCode::FormatUnknown, None));
        }
        if partial {
            signals.push(signal(SignalCode::ReadLimited, None));
        }
        findings.push(finding(
            FindingKind::Unknown,
            Confidence::Low,
            vec![Capability::Inspect],
            signals,
            None,
        ));
    }
    Ok(InspectResult {
        inspection_id: Uuid::new_v4().simple().to_string(),
        expires_at: Utc::now() + ChronoDuration::minutes(5),
        root_labels: vec!["selected-root".to_owned()],
        findings,
        denied_categories: denied.into_iter().collect(),
        completeness: if partial {
            Completeness::Partial
        } else {
            Completeness::Complete
        },
    })
}

fn sqlite_extent(path: &Path, length: u64, limits: &ScanLimits) -> Result<u64, AdapterError> {
    let mut extent = length;
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        match fs::symlink_metadata(Path::new(&sidecar)) {
            Ok(metadata) if !ordinary_file(&metadata) => {
                return Err(AdapterError::path(
                    "A database companion is not safe to inspect",
                ));
            }
            Ok(metadata) if metadata.len() > limits.max_file_bytes => {
                return Err(AdapterError::limit(
                    "A database companion exceeds its size limit",
                ));
            }
            Ok(metadata) => extent = extent.saturating_add(metadata.len()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                return Err(AdapterError::unavailable(
                    "A database companion is not accessible",
                ));
            }
        }
    }
    Ok(extent)
}

fn read_sample(path: &Path, max_bytes: u64, budget: &ScanBudget) -> Result<Vec<u8>, AdapterError> {
    if max_bytes == 0 {
        return Ok(Vec::new());
    }
    let mut file = open_regular(path)?.take(max_bytes);
    let mut sample = Vec::new();
    let mut buffer = [0; 4096];
    while budget.check().is_ok() {
        let count = file
            .read(&mut buffer)
            .map_err(|_| AdapterError::unavailable("Inspection read is unavailable"))?;
        if count == 0 {
            return Ok(sample);
        }
        sample.extend_from_slice(&buffer[..count]);
    }
    Err(AdapterError::limit("Inspection reached its time limit"))
}

fn text_evidence(
    sample: &[u8],
    name: &str,
    max_record_bytes: usize,
    max_records: usize,
    budget: &ScanBudget,
) -> Result<Option<Finding>, AdapterError> {
    let mut complete = 0_u32;
    let mut shapes = BTreeSet::new();
    let mut json = name.to_ascii_lowercase().ends_with(".jsonl");
    let mut valid_json = true;
    for frame in sample
        .split_inclusive(|byte| *byte == b'\n')
        .take(MAX_SAMPLE_RECORDS.min(max_records))
    {
        if budget.check().is_err() {
            return Ok(None);
        }
        let Some(frame) = frame.strip_suffix(b"\n") else {
            break;
        };
        let frame = frame.strip_suffix(b"\r").unwrap_or(frame);
        if frame.len() > max_record_bytes
            || frame.contains(&0)
            || std::str::from_utf8(frame).is_err()
        {
            return Ok(None);
        }
        if complete == 0 {
            json |= frame
                .iter()
                .find(|byte| !byte.is_ascii_whitespace())
                .is_some_and(|byte| matches!(byte, b'{' | b'['));
        }
        complete += 1;
        match strict_json(frame) {
            Ok(Value::Object(object)) => {
                shapes.insert(shape(&Value::Object(object), 0));
            }
            _ => valid_json = false,
        }
    }
    if complete == 0 || (json && !valid_json) {
        return Ok(None);
    }
    let is_jsonl = valid_json && !shapes.is_empty();
    let fingerprint = if is_jsonl {
        digest_json(&("jsonl", shapes))?
    } else {
        digest_json(&("utf8-lines", 1))?
    };
    Ok(Some(finding(
        FindingKind::TextLog,
        if is_jsonl {
            Confidence::High
        } else {
            Confidence::Medium
        },
        vec![Capability::Inspect, Capability::Capture, Capability::Uhl],
        vec![signal(SignalCode::CompleteRecords, Some(complete))],
        Some(fingerprint),
    )))
}

fn shape(value: &Value, depth: usize) -> String {
    if depth >= 8 {
        return "depth".to_owned();
    }
    match value {
        Value::Object(object) => {
            let mut shapes = object
                .values()
                .map(|value| shape(value, depth + 1))
                .collect::<Vec<_>>();
            shapes.sort_unstable();
            format!("{{{}}}", shapes.join(","))
        }
        Value::Array(values) => {
            let shapes = values
                .iter()
                .take(64)
                .map(|value| shape(value, depth + 1))
                .collect::<BTreeSet<_>>();
            format!("[{shapes:?}]")
        }
        Value::Null => "null".to_owned(),
        Value::Bool(_) => "bool".to_owned(),
        Value::Number(_) => "number".to_owned(),
        Value::String(_) => "string".to_owned(),
    }
}

fn signal(code: SignalCode, count: Option<u32>) -> Signal {
    Signal { code, count }
}

fn finding(
    kind: FindingKind,
    confidence: Confidence,
    capabilities: Vec<Capability>,
    signals: Vec<Signal>,
    fingerprint: Option<String>,
) -> Finding {
    Finding {
        finding_id: Uuid::new_v4().simple().to_string(),
        kind,
        confidence,
        capabilities,
        signals,
        fingerprint,
        safe_selectors: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_report_has_no_record_values_paths_or_credential_names() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("synthetic-chat.jsonl"),
            b"{\"private_selector\":\"SYNTHETIC_PRIVATE_CONTENT\"}\n{\"unfinished\":",
        )
        .unwrap();
        fs::write(
            root.path().join("synthetic_password.json"),
            b"SYNTHETIC_DENIED_CONTENT",
        )
        .unwrap();
        let path = root.path().join("synthetic.sqlite");
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE messages(id INTEGER PRIMARY KEY, body TEXT, internal_auth TEXT); CREATE TABLE synthetic_credential_fixture (cookie_value TEXT); INSERT INTO synthetic_credential_fixture VALUES ('PLACEHOLDER_SYNTHETIC');").unwrap();
        drop(conn);
        let output = AutoInspector::inspect_directory(root.path(), &ScanLimits::default()).unwrap();
        let json = serde_json::to_string(&output).unwrap();
        for banned in [
            "private_selector",
            "SYNTHETIC_PRIVATE_CONTENT",
            "SYNTHETIC_DENIED_CONTENT",
            "synthetic-chat.jsonl",
            "synthetic_password.json",
            "synthetic_credential_fixture",
            "internal_auth",
            "cookie_value",
            "PLACEHOLDER_SYNTHETIC",
            "native",
        ] {
            assert!(!json.contains(banned));
        }
        assert!(!json.contains(&*root.path().to_string_lossy()));
        assert!(json.contains("platform_login"));
        assert!(json.contains("complete_records"));
        assert!(json.contains("ordinary_table"));
        assert!(json.contains("sha256:"));
    }

    #[test]
    fn limit_marks_partial_without_rendering_paths() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("event.log"), "synthetic\n").unwrap();
        let limits = ScanLimits {
            max_files: 0,
            ..ScanLimits::default()
        };
        let report = inspect_directory(root.path(), &limits).unwrap();
        assert!(matches!(report.completeness, Completeness::Partial));
        assert!(matches!(
            report.findings[0].signals[0].code,
            SignalCode::ReadLimited
        ));
    }
}
