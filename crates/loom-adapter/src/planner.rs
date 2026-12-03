use crate::path_ref::{canonical_root, local_component_allowed};
use crate::scan::{ScanBudget, file_identity, hard_denied_component, ordinary_file};
use crate::{
    AdapterDoc, AdapterError, Candidate, Capability, Change, ChangeAction, ChangeRisk, Check,
    CheckOutcome, DryRunResult, Envelope, Issue, IssueCode, Operation, OptionsSpec, PathRef,
    PolicyCaps, RootKind, ScanLimits, Scope, SourceSpec, SqliteReadMode, SqliteSliceBlock, Status,
    TextLogBlock, TextLogSpec, ValidateResult, WorkspaceAssetBlock, digest_json, is_digest,
    is_slug, parse_adapter_yaml, resolve_effective_options, resolve_path_ref,
};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;
use uuid::Uuid;
use walkdir::WalkDir;

#[derive(Clone, Debug)]
pub struct ValidationContext {
    pub authorized_scope: Scope,
}

#[derive(Clone)]
pub struct RootBinding {
    pub kind: RootKind,
    pub local_directory: PathBuf,
}

#[derive(Clone)]
pub struct InspectionPermit {
    pub inspection_id: String,
    pub scope: Scope,
    pub expires_at: DateTime<Utc>,
    pub root_mapping_digest: String,
}

pub struct DryRunContext<'a> {
    pub validation: &'a ValidationContext,
    pub current_revision: Option<&'a str>,
    pub active_adapter: Option<&'a AdapterDoc>,
    pub root_bindings: &'a BTreeMap<String, RootBinding>,
    pub inspection: Option<&'a InspectionPermit>,
    pub global: Option<&'a OptionsSpec>,
    pub device: Option<&'a OptionsSpec>,
    pub workspace: Option<&'a OptionsSpec>,
    pub policy_caps: &'a PolicyCaps,
    pub policy_head: &'a str,
    pub approved_fingerprints: &'a BTreeMap<String, String>,
    pub limits: &'a ScanLimits,
}

pub struct PreparedPlan {
    pub plan_id: String,
    pub expires_at: DateTime<Utc>,
    pub scope: Scope,
    pub adapter_id: String,
    pub config_digest: String,
    pub base_revision: Option<String>,
    pub policy_head: String,
    pub root_mapping_digest: String,
    pub inheritance_digest: String,
    pub fingerprints: BTreeMap<String, String>,
}

pub fn validate_candidate(
    candidate: &Candidate,
    context: &ValidationContext,
) -> Envelope<ValidateResult> {
    match checked_candidate(candidate, context) {
        Ok(parsed) => Envelope::new(
            Operation::Validate,
            Status::Ok,
            Some(ValidateResult {
                valid: true,
                config_digest: Some(parsed.config_digest),
                base_revision: candidate.base_revision.clone(),
            }),
            vec![],
        ),
        Err(error) => Envelope::new(
            Operation::Validate,
            error.status(),
            safe_validation_failure(candidate),
            vec![error.issue()],
        ),
    }
}

fn safe_validation_failure(candidate: &Candidate) -> Option<ValidateResult> {
    candidate
        .base_revision
        .as_ref()
        .is_none_or(|revision| is_digest(revision))
        .then(|| ValidateResult {
            valid: false,
            config_digest: None,
            base_revision: candidate.base_revision.clone(),
        })
}

fn same_scope(left: &Scope, right: &Scope) -> bool {
    left.workspace_id == right.workspace_id && left.device_id == right.device_id
}

fn checked_candidate(
    candidate: &Candidate,
    context: &ValidationContext,
) -> Result<crate::ParsedAdapter, AdapterError> {
    candidate.validate()?;
    if !same_scope(&candidate.scope, &context.authorized_scope) {
        return Err(AdapterError::denied(
            "The caller is not authorized for the requested scope",
        ));
    }
    parse_adapter_yaml(&candidate.config_yaml)
}

pub fn validate_adapter_semantics(adapter: &AdapterDoc) -> Result<(), AdapterError> {
    for source in adapter.sources.values() {
        match source {
            SourceSpec::TextLog(spec) => {
                require_root(adapter, &spec.root_id, &[RootKind::AgentData])?;
                if matches!(spec.encoding, crate::TextEncoding::Jsonl) != spec.fields.is_some() {
                    return Err(AdapterError::schema(
                        "Only JSONL sources must declare field selectors",
                    ));
                }
            }
            SourceSpec::SqliteSlice(spec) => {
                require_root(adapter, spec.path.root_id(), &[RootKind::AgentData])?;
                let mut table_names = BTreeSet::new();
                for table in &spec.tables {
                    if !table_names.insert(table.name.to_ascii_lowercase()) {
                        return Err(AdapterError::schema(
                            "SQLite table selections must be case-insensitively unique",
                        ));
                    }
                    let columns = [
                        &table.columns.id,
                        &table.columns.role,
                        &table.columns.timestamp,
                        &table.columns.parent_session_id,
                        &table.columns.task_id,
                        &table.columns.artifact_id,
                    ];
                    let selected = columns.into_iter().filter_map(Option::as_deref).chain([
                        table.columns.session_id.as_str(),
                        table.columns.text.as_str(),
                    ]);
                    let selected = selected
                        .map(str::to_ascii_lowercase)
                        .collect::<BTreeSet<_>>();
                    let mut unique_key = BTreeSet::new();
                    for key in &table.key {
                        let key = key.to_ascii_lowercase();
                        if !selected.contains(&key) || !unique_key.insert(key) {
                            return Err(AdapterError::schema(
                                "Each SQLite key column must be a unique member of the explicit projection",
                            ));
                        }
                    }
                }
            }
            SourceSpec::WorkspaceAssets(spec) => {
                require_root(
                    adapter,
                    spec.base.root_id(),
                    &[RootKind::Workspace, RootKind::GlobalAssets],
                )?;
                if spec.git_wip {
                    require_root(adapter, spec.base.root_id(), &[RootKind::Workspace])?;
                }
            }
        }
    }
    Ok(())
}

fn require_root(
    adapter: &AdapterDoc,
    root_id: &str,
    allowed: &[RootKind],
) -> Result<(), AdapterError> {
    if !adapter
        .roots
        .get(root_id)
        .is_some_and(|kind| allowed.contains(kind))
    {
        return Err(AdapterError::schema(
            "A source requires a declared root of the matching kind",
        ));
    }
    Ok(())
}

pub fn root_mapping_digest(
    bindings: &BTreeMap<String, RootBinding>,
) -> Result<String, AdapterError> {
    let mut normalized = Vec::with_capacity(bindings.len());
    for (id, binding) in bindings {
        if !is_slug(id) {
            return Err(AdapterError::bad_input(
                "An authorized root identifier is invalid",
            ));
        }
        let path = canonical_root(&binding.local_directory)?;
        let metadata = fs::symlink_metadata(&path)
            .map_err(|_| AdapterError::path("A bound root is not accessible"))?;
        let identity = file_identity(&metadata);
        let encoded = path.as_os_str().as_encoded_bytes().to_vec();
        normalized.push((id, binding.kind, encoded, identity));
    }
    digest_json(&normalized)
}

pub fn dry_run_candidate(
    candidate: &Candidate,
    context: &DryRunContext<'_>,
) -> Envelope<DryRunResult> {
    prepare_candidate_plan(candidate, context).0
}

pub fn prepare_candidate_plan(
    candidate: &Candidate,
    context: &DryRunContext<'_>,
) -> (Envelope<DryRunResult>, Option<PreparedPlan>) {
    let no_result = |error: AdapterError| {
        (
            Envelope::new(Operation::DryRun, error.status(), None, vec![error.issue()]),
            None,
        )
    };
    let parsed = match checked_candidate(candidate, context.validation) {
        Ok(parsed) => parsed,
        Err(error) => return no_result(error),
    };
    let mut result = DryRunResult {
        adapter_id: parsed.document.id.clone(),
        scope: candidate.scope.clone(),
        base_revision: candidate.base_revision.clone(),
        config_digest: parsed.config_digest.clone(),
        plan_id: None,
        expires_at: None,
        checks: vec![],
        changes: vec![],
        provenance: vec![],
        approval_required: false,
    };
    let fail = |result, error: AdapterError| {
        (
            Envelope::new(
                Operation::DryRun,
                error.status(),
                Some(result),
                vec![error.issue()],
            ),
            None,
        )
    };
    if context.current_revision != candidate.base_revision.as_deref() {
        return fail(
            result,
            AdapterError::new(IssueCode::BaseChanged, "The active revision changed"),
        );
    }
    if !is_digest(context.policy_head)
        || (context.current_revision.is_some() != context.active_adapter.is_some())
        || context
            .active_adapter
            .is_some_and(|active| active.id != parsed.document.id)
    {
        return fail(
            result,
            AdapterError::unavailable("Authoritative policy or revision evidence is unavailable"),
        );
    }
    let started = Instant::now();
    let binding_digest = match root_mapping_digest(context.root_bindings) {
        Ok(value) => value,
        Err(error) => return fail(result, error),
    };
    if let Some(inspection_id) = candidate.inspection_id.as_ref()
        && !context.inspection.is_some_and(|permit| {
            permit.inspection_id == *inspection_id
                && same_scope(&permit.scope, &candidate.scope)
                && permit.expires_at > Utc::now()
                && permit.root_mapping_digest == binding_digest
        })
    {
        return fail(
            result,
            AdapterError::new(
                IssueCode::PlanStale,
                "The authorized inspection is no longer valid",
            ),
        );
    }
    let mut actual_caps = context.policy_caps.clone();
    let cap_record = u32::try_from(context.limits.max_record_bytes).unwrap_or(u32::MAX);
    let cap_files = u32::try_from(context.limits.max_files).unwrap_or(u32::MAX);
    actual_caps.max_record_bytes = Some(
        actual_caps
            .max_record_bytes
            .map_or(cap_record, |cap| cap.min(cap_record)),
    );
    actual_caps.max_scan_files = Some(
        actual_caps
            .max_scan_files
            .map_or(cap_files, |cap| cap.min(cap_files)),
    );
    let effective = resolve_effective_options(
        context.global,
        context.device,
        Some(&parsed.document.options),
        context.workspace,
        &actual_caps,
    );
    let (max_record_bytes, max_scan_files, handoff_enabled) = (
        effective.max_record_bytes,
        effective.max_scan_files,
        effective.handoff_enabled,
    );
    result.provenance = effective.provenance;
    if max_record_bytes == 0 || max_scan_files == 0 {
        return fail(
            result,
            AdapterError::denied("Local policy prohibits source capture"),
        );
    }
    let changes = safe_changes(context.active_adapter, &parsed.document);
    result.changes = match changes {
        Ok(changes) => changes,
        Err(error) => return fail(result, error),
    };
    let mut issues = Vec::new();
    let mut fingerprints = BTreeMap::new();
    let mut blocked = false;
    let mut unavailable = false;
    let source_count = parsed.document.sources.len().max(1);
    if parsed.document.roots.iter().any(|(id, kind)| {
        !context
            .root_bindings
            .get(id)
            .is_some_and(|binding| binding.kind == *kind)
    }) {
        return fail(
            result,
            AdapterError::denied("A root is not authorized for its declared use"),
        );
    }
    for (source_id, source) in &parsed.document.sources {
        let limits = ScanLimits {
            max_files: context.limits.max_files.min(max_scan_files as usize) / source_count,
            max_total_bytes: context.limits.max_total_bytes / source_count as u64,
            max_record_bytes: context
                .limits
                .max_record_bytes
                .min(max_record_bytes as usize),
            max_duration: context
                .limits
                .max_duration
                .saturating_sub(started.elapsed()),
            ..context.limits.clone()
        };
        let (root_id, expected) = match source {
            SourceSpec::TextLog(spec) => {
                (spec.root_id.as_str(), spec.expected_fingerprint.as_deref())
            }
            SourceSpec::SqliteSlice(spec) => {
                (spec.path.root_id(), spec.expected_fingerprint.as_deref())
            }
            SourceSpec::WorkspaceAssets(spec) => (spec.base.root_id(), None),
        };
        let root = &context.root_bindings[root_id].local_directory;
        let evidence = if root
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(crate::scan::is_sensitive_name)
        {
            Err(AdapterError::new(
                IssueCode::Sensitive,
                "The bound root is subject to a hard deny",
            ))
        } else {
            live_fingerprint(root, source_id, source, &limits)
        };
        match evidence {
            Ok(fingerprint) => {
                let approved = context
                    .approved_fingerprints
                    .get(source_id)
                    .map(String::as_str);
                let baseline_changed = approved.is_some_and(|digest| digest != fingerprint);
                let pinned_mismatch = expected.is_some_and(|digest| digest != fingerprint);
                let same_selection = context
                    .active_adapter
                    .and_then(|active| active.sources.get(source_id))
                    == Some(source);
                let evidence_changed = baseline_changed || pinned_mismatch;
                let requires_new_selection =
                    pinned_mismatch || (expected.is_none() && same_selection && baseline_changed);
                if requires_new_selection {
                    let error = AdapterError::new(
                        IssueCode::FingerprintChanged,
                        "Source evidence changed and needs new review",
                    );
                    issues.push(error.source_issue(Some(source_id)));
                    blocked = true;
                } else {
                    fingerprints.insert(source_id.clone(), fingerprint.clone());
                }
                result.checks.push(Check {
                    source_id: source_id.clone(),
                    outcome: if requires_new_selection {
                        CheckOutcome::Blocked
                    } else {
                        CheckOutcome::Pass
                    },
                    capabilities: if requires_new_selection {
                        vec![Capability::Inspect]
                    } else if handoff_enabled {
                        vec![Capability::Inspect, Capability::Capture, Capability::Uhl]
                    } else {
                        vec![Capability::Inspect, Capability::Capture]
                    },
                    fingerprint: Some(fingerprint),
                    evidence_changed,
                });
            }
            Err(error) => {
                if error.status() == Status::Unavailable {
                    unavailable = true;
                } else {
                    blocked = true;
                }
                let evidence_changed = error.code == IssueCode::FingerprintChanged;
                issues.push(error.source_issue(Some(source_id)));
                result.checks.push(Check {
                    source_id: source_id.clone(),
                    outcome: CheckOutcome::Blocked,
                    capabilities: vec![],
                    fingerprint: None,
                    evidence_changed,
                });
            }
        }
    }
    if blocked || unavailable {
        return (
            Envelope::new(
                Operation::DryRun,
                if blocked {
                    Status::Blocked
                } else {
                    Status::Unavailable
                },
                Some(result),
                issues,
            ),
            None,
        );
    }
    if root_mapping_digest(context.root_bindings).ok().as_deref() != Some(binding_digest.as_str()) {
        return fail(
            result,
            AdapterError::new(
                IssueCode::PlanStale,
                "A local root mapping changed during preview",
            ),
        );
    }
    let inheritance_digest = match digest_json(&result.provenance) {
        Ok(digest) => digest,
        Err(error) => return fail(result, error),
    };
    let plan_id = Uuid::new_v4().simple().to_string();
    let expires_at = Utc::now() + ChronoDuration::minutes(5);
    result.plan_id = Some(plan_id.clone());
    result.expires_at = Some(expires_at);
    let binding = PreparedPlan {
        plan_id,
        expires_at,
        scope: candidate.scope.clone(),
        adapter_id: parsed.document.id,
        config_digest: parsed.config_digest,
        base_revision: candidate.base_revision.clone(),
        policy_head: context.policy_head.to_owned(),
        root_mapping_digest: binding_digest,
        inheritance_digest,
        fingerprints,
    };
    (
        Envelope::new(Operation::DryRun, Status::Ok, Some(result), issues),
        Some(binding),
    )
}

fn live_fingerprint(
    root: &Path,
    source_id: &str,
    source: &SourceSpec,
    limits: &ScanLimits,
) -> Result<String, AdapterError> {
    match source {
        SourceSpec::TextLog(spec) => text_fingerprint(root, source_id, spec, limits),
        SourceSpec::SqliteSlice(spec) => {
            if spec
                .path
                .segments()
                .iter()
                .any(|name| hard_denied_component(name))
            {
                return Err(AdapterError::new(
                    IssueCode::Sensitive,
                    "The selected file is subject to a hard deny",
                ));
            }
            let path = resolve_path_ref(root, &spec.path)?;
            let result = SqliteSliceBlock::collect(
                &path,
                source_id,
                &spec.tables,
                limits,
                SqliteReadMode::Direct,
            )?;
            require_complete(result.complete, &result.issues)?;
            Ok(result.fingerprint)
        }
        SourceSpec::WorkspaceAssets(spec) => {
            let result = WorkspaceAssetBlock::collect(root, source_id, spec, limits)?;
            require_complete(result.complete, &result.issues)?;
            Ok(result.fingerprint)
        }
    }
}

fn require_complete(complete: bool, issues: &[Issue]) -> Result<(), AdapterError> {
    if complete {
        return Ok(());
    }
    if issues
        .iter()
        .any(|issue| issue.code == IssueCode::Sensitive)
    {
        return Err(AdapterError::new(
            IssueCode::Sensitive,
            "The selected source has denied data",
        ));
    }
    if issues.iter().any(|issue| {
        matches!(
            issue.code,
            IssueCode::Path
                | IssueCode::Schema
                | IssueCode::UnsupportedFormat
                | IssueCode::Denied
                | IssueCode::BadInput
        )
    }) {
        return Err(AdapterError::denied(
            "An authorized source selection could not be safely verified",
        ));
    }
    Err(AdapterError::limit(
        "The source could not be fully verified within its bounds",
    ))
}

fn text_fingerprint(
    root: &Path,
    source_id: &str,
    spec: &TextLogSpec,
    limits: &ScanLimits,
) -> Result<String, AdapterError> {
    let root = canonical_root(root)?;
    let variable_depth = spec.glob.segments().iter().any(|segment| segment == "**");
    let required_depth = if variable_depth {
        64
    } else {
        spec.glob.segments().len()
    };
    let depth = required_depth.min(limits.max_depth).min(64);
    let mut walk = WalkDir::new(&root)
        .follow_links(false)
        .follow_root_links(false)
        .max_depth(depth.saturating_add(usize::from(depth < required_depth)))
        .into_iter();
    let mut budget = ScanBudget::new(limits);
    let mut fingerprints = BTreeSet::new();
    while let Some(entry) = walk.next() {
        let entry = entry.map_err(|_| {
            AdapterError::unavailable("The source directory is temporarily unavailable")
        })?;
        if entry.depth() == 0 {
            continue;
        }
        budget.visit()?;
        let relative = entry
            .path()
            .strip_prefix(&root)
            .map_err(|_| AdapterError::path("A source escaped its bound root"))?;
        let Some(segments) = relative
            .iter()
            .map(|name| name.to_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
        else {
            if entry.file_type().is_dir() {
                walk.skip_current_dir();
            }
            continue;
        };
        if entry.depth() > depth && spec.glob.may_match_prefix(&segments) {
            return Err(AdapterError::limit(
                "The text selection exceeds the scan depth",
            ));
        }
        if entry.file_type().is_dir()
            && (!spec.glob.may_match_prefix(&segments)
                || segments.iter().any(|segment| {
                    hard_denied_component(segment) || !local_component_allowed(segment)
                }))
        {
            walk.skip_current_dir();
            continue;
        }
        if !spec.glob.matches(&segments) || entry.file_type().is_dir() {
            continue;
        }
        if segments
            .iter()
            .any(|segment| hard_denied_component(segment))
        {
            return Err(AdapterError::new(
                IssueCode::Sensitive,
                "A selected log is subject to a hard deny",
            ));
        }
        let logical = PathRef::new(&spec.root_id, segments)?;
        let safe_path = resolve_path_ref(&root, &logical)?;
        let metadata = fs::symlink_metadata(&safe_path)
            .map_err(|_| AdapterError::path("A selected log is not accessible"))?;
        if !ordinary_file(&metadata) {
            return Err(AdapterError::path("A selected log is not an ordinary file"));
        }
        let scoped = budget.scoped_limits();
        budget.charge_bytes(metadata.len())?;
        let (result, _) =
            TextLogBlock::collect(&safe_path, &logical, source_id, spec, &scoped, None)?;
        require_complete(result.complete, &result.issues)?;
        if !result.records.is_empty() {
            fingerprints.insert(result.fingerprint);
        }
    }
    if fingerprints.is_empty() {
        return Err(AdapterError::new(
            IssueCode::UnsupportedFormat,
            "No complete authorized text records could be verified",
        ));
    }
    if fingerprints.len() == 1 {
        return Ok(fingerprints
            .into_iter()
            .next()
            .expect("a single fingerprint"));
    }
    digest_json(&("textSource", fingerprints))
}

fn safe_changes(
    before: Option<&AdapterDoc>,
    after: &AdapterDoc,
) -> Result<Vec<Change>, AdapterError> {
    let previous = before
        .map(serde_json::to_value)
        .transpose()
        .map_err(|_| AdapterError::schema("The prior rule cannot be compared"))?;
    let current = serde_json::to_value(after)
        .map_err(|_| AdapterError::schema("The candidate rule cannot be compared"))?;
    let mut changes = Vec::new();
    diff(previous.as_ref(), Some(&current), "", &mut changes)?;
    Ok(changes)
}

fn diff(
    before: Option<&Value>,
    after: Option<&Value>,
    pointer: &str,
    changes: &mut Vec<Change>,
) -> Result<(), AdapterError> {
    if before == after {
        return Ok(());
    }
    let old_map = before.and_then(Value::as_object);
    let new_map = after.and_then(Value::as_object);
    if (before.is_none() || old_map.is_some()) && (after.is_none() || new_map.is_some()) {
        let keys = old_map
            .into_iter()
            .chain(new_map)
            .flat_map(|object| object.keys())
            .collect::<BTreeSet<_>>();
        if !keys.is_empty() {
            for key in keys {
                let segment = key.replace('~', "~0").replace('/', "~1");
                diff(
                    old_map.and_then(|map| map.get(key)),
                    new_map.and_then(|map| map.get(key)),
                    &format!("{pointer}/{segment}"),
                    changes,
                )?;
            }
            return Ok(());
        }
    }
    let old_list = before.and_then(Value::as_array);
    let new_list = after.and_then(Value::as_array);
    if (before.is_none() || old_list.is_some()) && (after.is_none() || new_list.is_some()) {
        let count = old_list
            .map_or(0, Vec::len)
            .max(new_list.map_or(0, Vec::len));
        if count > 0 {
            for index in 0..count {
                diff(
                    old_list.and_then(|list| list.get(index)),
                    new_list.and_then(|list| list.get(index)),
                    &format!("{pointer}/{index}"),
                    changes,
                )?;
            }
            return Ok(());
        }
    }
    if changes.len() >= 256 {
        return Err(AdapterError::denied(
            "A complete authorization-sensitive difference cannot fit within the result limit",
        ));
    }
    let action = match (before, after) {
        (None, Some(_)) => ChangeAction::Add,
        (Some(_), None) => ChangeAction::Remove,
        _ => ChangeAction::Change,
    };
    let risk = if pointer.ends_with("/gitWip") {
        ChangeRisk::WriteBoundary
    } else if pointer.starts_with("/roots/") || pointer.starts_with("/sources/") {
        ChangeRisk::CaptureScope
    } else {
        ChangeRisk::Ordinary
    };
    changes.push(Change {
        pointer: pointer.to_owned(),
        action,
        risk,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANDIDATE: &str = r#"version: 1
kind: Adapter
id: demo-cli
roots:
  agentdata: agentData
sources:
  session-log:
    kind: textLog
    encoding: jsonl
    rootId: agentdata
    glob: [sessions, '*.jsonl']
    fields:
      id: /record_id
      sessionId: /session_id
      role: /role
      text: /message/text
      timestamp: /observed_at
options:
  capture:
    maxRecordBytes: 32768
"#;

    #[test]
    fn dry_run_needs_bindings_and_blocks_explicit_fingerprint_mismatch() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("sessions")).unwrap();
        fs::write(root.path().join("sessions/events.jsonl"), b"{\"record_id\":\"record-example\",\"session_id\":\"session-example\",\"role\":\"user\",\"message\":{\"text\":\"synthetic content\"},\"observed_at\":\"2026-01-01T00:00:00Z\"}\n").unwrap();
        let validation = ValidationContext {
            authorized_scope: Scope {
                device_id: "synthetic-device".into(),
                workspace_id: "synthetic-workspace".into(),
            },
        };
        let mut candidate = Candidate {
            api_version: 1,
            scope: validation.authorized_scope.clone(),
            config_yaml: CANDIDATE.into(),
            base_revision: None,
            inspection_id: None,
        };
        assert_eq!(
            validate_candidate(&candidate, &validation).status,
            Status::Ok
        );
        let bindings = BTreeMap::from([(
            "agentdata".into(),
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: root.path().to_owned(),
            },
        )]);
        let policy_head = crate::digest_bytes(b"synthetic policy");
        let context = DryRunContext {
            validation: &validation,
            current_revision: None,
            active_adapter: None,
            root_bindings: &bindings,
            inspection: None,
            global: None,
            device: None,
            workspace: None,
            policy_caps: &PolicyCaps::default(),
            policy_head: &policy_head,
            approved_fingerprints: &BTreeMap::new(),
            limits: &ScanLimits::default(),
        };
        let (successful, plan) = prepare_candidate_plan(&candidate, &context);
        assert_eq!(successful.status, Status::Ok, "{:?}", successful.issues);
        let plan = plan.unwrap();
        assert_eq!(
            successful.result.as_ref().unwrap().plan_id.as_ref(),
            Some(&plan.plan_id)
        );
        let blocked = dry_run_candidate(
            &candidate,
            &DryRunContext {
                root_bindings: &BTreeMap::new(),
                ..context
            },
        );
        assert_eq!(blocked.status, Status::Blocked);
        assert!(blocked.result.unwrap().plan_id.is_none());
        let injected = format!(
            "    expectedFingerprint: {}\n    fields:",
            crate::digest_bytes(b"other evidence")
        );
        candidate.config_yaml = candidate.config_yaml.replace("    fields:", &injected);
        let (mismatch, plan) = prepare_candidate_plan(&candidate, &context);
        assert_eq!(mismatch.status, Status::Blocked);
        assert_eq!(mismatch.issues[0].code, IssueCode::FingerprintChanged);
        let result = mismatch.result.unwrap();
        assert!(result.plan_id.is_none());
        assert!(result.checks[0].evidence_changed);
        assert!(plan.is_none());
    }

    #[test]
    fn example_b_only_plans_the_safe_sqlite_projection() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("storage")).unwrap();
        let selected = root.path().join("storage/demo-chat.sqlite");
        let database = rusqlite::Connection::open(&selected).unwrap();
        database.execute_batch("CREATE TABLE chat_event(event_id INTEGER PRIMARY KEY, thread_id TEXT, body_text TEXT, recorded_at TEXT, internal_auth TEXT); CREATE TABLE platform_credentials(cookie_name TEXT); INSERT INTO chat_event VALUES (7, 'synthetic-thread', 'SYNTHETIC_TEXT', '2026-01-01T00:00:00Z', 'SYNTHETIC_UNSELECTED_CREDENTIAL'); INSERT INTO platform_credentials VALUES ('SYNTHETIC_DENIED_CREDENTIAL');").unwrap();
        drop(database);
        let yaml = r#"version: 1
kind: Adapter
id: demo-ide
roots:
  agentdata: agentData
sources:
  transcript:
    kind: sqliteSlice
    path:
      rootId: agentdata
      segments: [storage, demo-chat.sqlite]
    tables:
      - name: chat_event
        key: [event_id]
        columns:
          id: event_id
          sessionId: thread_id
          text: body_text
          timestamp: recorded_at
options:
  retain:
    rollbackSnapshots: 10
"#;
        let validation = ValidationContext {
            authorized_scope: Scope {
                device_id: "synthetic-device".into(),
                workspace_id: "synthetic-workspace".into(),
            },
        };
        let mut candidate = Candidate {
            api_version: 1,
            scope: validation.authorized_scope.clone(),
            config_yaml: yaml.into(),
            base_revision: None,
            inspection_id: None,
        };
        let bindings = BTreeMap::from([(
            "agentdata".into(),
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: root.path().to_owned(),
            },
        )]);
        let policy_head = crate::digest_bytes(b"synthetic policy");
        let context = DryRunContext {
            validation: &validation,
            current_revision: None,
            active_adapter: None,
            root_bindings: &bindings,
            inspection: None,
            global: None,
            device: None,
            workspace: None,
            policy_caps: &PolicyCaps::default(),
            policy_head: &policy_head,
            approved_fingerprints: &BTreeMap::new(),
            limits: &ScanLimits::default(),
        };
        let result = dry_run_candidate(&candidate, &context);
        assert_eq!(result.status, Status::Ok, "{:?}", result.issues);
        let output = serde_json::to_string(&result).unwrap();
        for forbidden in [
            "platform_credentials",
            "internal_auth",
            "cookie_name",
            "SYNTHETIC_TEXT",
            "SYNTHETIC_UNSELECTED_CREDENTIAL",
            "SYNTHETIC_DENIED_CREDENTIAL",
        ] {
            assert!(!output.contains(forbidden));
        }
        candidate.config_yaml = yaml.replace("text: body_text", "text: internal_auth");
        let result = dry_run_candidate(&candidate, &context);
        assert_eq!(result.status, Status::Blocked);
        let output = serde_json::to_string(&result).unwrap();
        assert!(!output.contains("internal_auth"));
        assert!(!output.contains("planId"));
        candidate.config_yaml = yaml.replace("key: [event_id]", "key: [unselected]");
        assert_eq!(
            validate_candidate(&candidate, &validation).status,
            Status::Invalid
        );
    }
}
