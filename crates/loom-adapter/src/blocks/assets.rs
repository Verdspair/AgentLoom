use crate::path_ref::{
    canonical_root, local_component_allowed, portable_name, reparse_or_symlink, valid_segment,
};
use crate::scan::{
    ScanBudget, file_identity_of_path, hard_denied_component, is_sensitive_name, is_sqlite_sidecar,
    ordinary_file, read_bounded,
};
use crate::{
    AdapterError, GlobPattern, Issue, IssueCode, PathRef, ScanLimits, Severity, WorkspaceAssetSpec,
    digest_bytes, digest_json, is_slug, resolve_path_ref,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as Sha2Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

const MAX_ISSUES: usize = 256;
const MAX_DIR_ENTRIES: usize = 100_000;
const MAX_GIT_META_BYTES: u64 = 4096;
const MAX_PACKED_REFS_BYTES: u64 = 4 * 1024 * 1024;
const MAX_REF_HOPS: usize = 4;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GitOidAlgorithm {
    Sha1,
    Sha256,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitOid {
    pub algorithm: GitOidAlgorithm,
    pub hex: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GitWipState {
    Detected,
    NoneObserved,
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetEntry {
    pub path: PathRef,
    pub size_bytes: u64,
    pub content_digest: String,
    pub executable: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitObservation {
    pub worktree_detected: bool,
    pub git_dir_within_root: bool,
    pub head_ref: Option<String>,
    pub head_oid: Option<GitOid>,
    pub detached_head: bool,
    pub unborn_head: bool,
    pub index_present: bool,
    pub index_readable: bool,
    pub tracked_in_scope_count: usize,
    pub modified_stat_count: usize,
    pub missing_tracked_count: usize,
    pub untracked_count: usize,
    pub unmerged_count: usize,
    pub staged_changes_suspected: bool,
    pub in_progress_operations: Vec<String>,
    pub wip_state: GitWipState,
    pub wip_detected: bool,
    pub complete_git_checkpoint: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetCapture {
    pub source_id: String,
    pub base: PathRef,
    pub assets: Vec<AssetEntry>,
    pub excluded_count: usize,
    pub denied_count: usize,
    pub denied_categories: Vec<String>,
    pub git: Option<GitObservation>,
    pub complete: bool,
    pub fingerprint: String,
    pub issues: Vec<Issue>,
}

pub struct WorkspaceAssetBlock;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AssetStructureFingerprint<'a> {
    block: &'static str,
    base: &'a PathRef,
    include: &'a [GlobPattern],
    exclude: &'a [GlobPattern],
    git_wip_requested: bool,
    git_worktree_detected: bool,
    git_dir_within_root: bool,
    git_index_readable: bool,
    complete: bool,
}

struct AssetStat {
    size_bytes: u64,
    mtime: Option<(u32, u32)>,
    blob_sha256: [u8; 32],
}

struct WalkState<'a> {
    source_id: &'a str,
    spec: &'a WorkspaceAssetSpec,
    limits: &'a ScanLimits,
    budget: ScanBudget,
    assets: Vec<AssetEntry>,
    asset_stats: BTreeMap<Vec<String>, AssetStat>,
    skipped_limited_paths: BTreeSet<Vec<String>>,
    excluded_count: usize,
    denied_count: usize,
    denied_categories: BTreeSet<String>,
    visited_dirs: BTreeSet<String>,
    issues: Vec<Issue>,
    complete: bool,
    halted: bool,
}

impl WorkspaceAssetBlock {
    pub fn collect(
        root: &Path,
        source_id: &str,
        spec: &WorkspaceAssetSpec,
        limits: &ScanLimits,
    ) -> Result<AssetCapture, AdapterError> {
        if !is_slug(source_id) {
            return Err(AdapterError::bad_input("Source identifier is invalid"));
        }
        if spec.include.is_empty() {
            return Err(AdapterError::schema(
                "Workspace assets require an include rule",
            ));
        }
        if spec
            .base
            .segments()
            .iter()
            .any(|segment| hard_denied_component(segment))
        {
            return Err(AdapterError::denied(
                "Workspace asset base targets a hard-denied component",
            ));
        }
        let canonical_root_dir = canonical_root(root)?;
        if canonical_root_dir
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(is_sensitive_name)
        {
            return Err(AdapterError::new(
                IssueCode::Sensitive,
                "The selected root is denied by a sensitive-name rule",
            ));
        }
        let base_dir = resolve_path_ref(&canonical_root_dir, &spec.base)?;
        let base_meta = fs::symlink_metadata(&base_dir)
            .map_err(|_| AdapterError::path("Workspace asset base is not accessible"))?;
        if !base_meta.is_dir() || reparse_or_symlink(&base_meta) {
            return Err(AdapterError::path(
                "Workspace asset base is not an ordinary directory",
            ));
        }

        let mut state = WalkState {
            source_id,
            spec,
            limits,
            budget: ScanBudget::new(limits),
            assets: Vec::new(),
            asset_stats: BTreeMap::new(),
            skipped_limited_paths: BTreeSet::new(),
            excluded_count: 0,
            denied_count: 0,
            denied_categories: BTreeSet::new(),
            visited_dirs: BTreeSet::new(),
            issues: Vec::new(),
            complete: true,
            halted: false,
        };
        state
            .visited_dirs
            .insert(file_identity_of_path(&base_dir, &base_meta));
        if limits.max_depth == 0 {
            state.complete = false;
            push_issue(
                &mut state.issues,
                IssueCode::Limit,
                Severity::Warning,
                "The scan reached its depth limit",
                source_id,
            );
        } else {
            walk_directory(&base_dir, Vec::new(), &mut state);
        }

        state
            .assets
            .sort_by(|left, right| left.path.cmp(&right.path));
        let git = if spec.git_wip {
            observe_git_readonly(&canonical_root_dir, &base_dir, &mut state)
        } else {
            None
        };

        let fingerprint = digest_json(&AssetStructureFingerprint {
            block: "workspaceAssets",
            base: &spec.base,
            include: &spec.include,
            exclude: &spec.exclude,
            git_wip_requested: spec.git_wip,
            git_worktree_detected: git.as_ref().is_some_and(|item| item.worktree_detected),
            git_dir_within_root: git.as_ref().is_some_and(|item| item.git_dir_within_root),
            git_index_readable: git.as_ref().is_some_and(|item| item.index_readable),
            complete: state.complete,
        })?;

        Ok(AssetCapture {
            source_id: source_id.to_owned(),
            base: spec.base.clone(),
            assets: state.assets,
            excluded_count: state.excluded_count,
            denied_count: state.denied_count,
            denied_categories: state.denied_categories.into_iter().collect(),
            git,
            complete: state.complete,
            fingerprint,
            issues: state.issues,
        })
    }
}

pub fn local_git_worktree(root: &Path) -> bool {
    let Ok(canonical_root_dir) = canonical_root(root) else {
        return false;
    };
    let dot_git = canonical_root_dir.join(".git");
    let Ok(meta) = fs::symlink_metadata(&dot_git) else {
        return false;
    };
    if reparse_or_symlink(&meta) {
        return false;
    }
    if meta.is_dir() {
        let head_ok = read_bounded(&dot_git.join("HEAD"), MAX_GIT_META_BYTES)
            .ok()
            .and_then(|bytes| parse_head_bytes(&bytes))
            .is_some();
        let objects_ok = fs::symlink_metadata(dot_git.join("objects"))
            .ok()
            .is_some_and(|obj| obj.is_dir() && !reparse_or_symlink(&obj));
        let commondir_ok = fs::symlink_metadata(dot_git.join("commondir"))
            .ok()
            .as_ref()
            .is_some_and(ordinary_file);
        return head_ok && (objects_ok || commondir_ok);
    }
    ordinary_file(&meta)
        && read_bounded(&dot_git, MAX_GIT_META_BYTES)
            .ok()
            .and_then(|bytes| parse_gitdir_pointer(&bytes))
            .is_some()
}

fn push_issue(
    issues: &mut Vec<Issue>,
    code: IssueCode,
    severity: Severity,
    message: &'static str,
    source_id: &str,
) {
    if issues.len() >= MAX_ISSUES {
        return;
    }
    let source = is_slug(source_id).then(|| source_id.to_owned());
    let (code, message) = if issues.len() == MAX_ISSUES - 1 {
        (IssueCode::Limit, "Diagnostic list reached its limit")
    } else {
        (code, message)
    };
    issues.push(Issue {
        code,
        severity,
        message: message.to_owned(),
        pointer: None,
        source_id: source,
    });
}

fn walk_directory(dir_path: &Path, rel_segments: Vec<String>, state: &mut WalkState<'_>) {
    if state.halted {
        return;
    }
    if state.budget.check().is_err() {
        state.complete = false;
        state.halted = true;
        push_issue(
            &mut state.issues,
            IssueCode::Limit,
            Severity::Warning,
            "The scan reached its time limit",
            state.source_id,
        );
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir_path) else {
        state.complete = false;
        push_issue(
            &mut state.issues,
            IssueCode::Unavailable,
            Severity::Warning,
            "Directory listing is unavailable",
            state.source_id,
        );
        return;
    };
    let mut entries: Vec<(OsString, PathBuf)> = Vec::new();
    for (index, item) in read_dir.enumerate() {
        if index >= MAX_DIR_ENTRIES {
            state.complete = false;
            push_issue(
                &mut state.issues,
                IssueCode::Limit,
                Severity::Warning,
                "Directory entry listing exceeded its bound",
                state.source_id,
            );
            break;
        }
        match item {
            Ok(entry) => entries.push((entry.file_name(), entry.path())),
            Err(_) => {
                state.complete = false;
                push_issue(
                    &mut state.issues,
                    IssueCode::Unavailable,
                    Severity::Warning,
                    "A directory entry is unavailable",
                    state.source_id,
                );
            }
        }
    }
    entries.sort_by(|left, right| left.0.as_encoded_bytes().cmp(right.0.as_encoded_bytes()));

    let mut portable_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (raw_name, _) in &entries {
        if let Some(name) = raw_name.to_str()
            && !hard_denied_component(name)
        {
            *portable_counts.entry(portable_name(name)).or_insert(0) += 1;
        }
    }

    let mut subdirs: Vec<(PathBuf, Vec<String>)> = Vec::new();
    for (raw_name, entry_path) in entries {
        if state.halted {
            break;
        }
        if state.budget.visit().is_err() {
            state.complete = false;
            state.halted = true;
            push_issue(
                &mut state.issues,
                IssueCode::Limit,
                Severity::Warning,
                "The scan reached its entry or time limit",
                state.source_id,
            );
            break;
        }
        let Some(name) = raw_name.to_str() else {
            state.complete = false;
            state.denied_count += 1;
            state.denied_categories.insert("path_escape".to_owned());
            push_issue(
                &mut state.issues,
                IssueCode::Path,
                Severity::Warning,
                "Skipped an entry with a non-UTF-8 name",
                state.source_id,
            );
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(&entry_path) else {
            state.complete = false;
            push_issue(
                &mut state.issues,
                IssueCode::Unavailable,
                Severity::Warning,
                "Entry metadata is unavailable",
                state.source_id,
            );
            continue;
        };

        let mut candidate_rel = rel_segments.clone();
        candidate_rel.push(name.to_owned());

        if hard_denied_component(name) {
            let excluded = is_excluded(&state.spec.exclude, &candidate_rel, meta.is_dir());
            let targeted = !excluded
                && (matches_any(&state.spec.include, &candidate_rel)
                    || (meta.is_dir()
                        && dir_may_match_include(&state.spec.include, &candidate_rel)));
            if targeted {
                state.denied_count += 1;
                if is_sensitive_name(name) {
                    state.denied_categories.insert("platform_login".to_owned());
                    push_issue(
                        &mut state.issues,
                        IssueCode::Sensitive,
                        Severity::Warning,
                        "Blocked a sensitive asset component",
                        state.source_id,
                    );
                } else {
                    state
                        .denied_categories
                        .insert("hard_denied_component".to_owned());
                    let msg = if is_sqlite_sidecar(name) {
                        "Blocked a database sidecar file"
                    } else {
                        "Blocked a hard-denied workspace component"
                    };
                    push_issue(
                        &mut state.issues,
                        IssueCode::Denied,
                        Severity::Warning,
                        msg,
                        state.source_id,
                    );
                }
            }
            continue;
        }

        if reparse_or_symlink(&meta) {
            if is_excluded(&state.spec.exclude, &candidate_rel, false) {
                state.excluded_count += 1;
            } else if matches_any(&state.spec.include, &candidate_rel)
                || dir_may_match_include(&state.spec.include, &candidate_rel)
            {
                state.denied_count += 1;
                state.denied_categories.insert("path_escape".to_owned());
                push_issue(
                    &mut state.issues,
                    IssueCode::Path,
                    Severity::Warning,
                    "Skipped a symlink or reparse point",
                    state.source_id,
                );
            }
            continue;
        }

        if !valid_segment(name) || !local_component_allowed(name) {
            let targeted = !valid_segment(name)
                || (!is_excluded(&state.spec.exclude, &candidate_rel, meta.is_dir())
                    && (matches_any(&state.spec.include, &candidate_rel)
                        || (meta.is_dir()
                            && dir_may_match_include(&state.spec.include, &candidate_rel))));
            if targeted {
                state.complete = false;
                state.denied_count += 1;
                state.denied_categories.insert("path_escape".to_owned());
                push_issue(
                    &mut state.issues,
                    IssueCode::Path,
                    Severity::Warning,
                    "Skipped an unportable path component",
                    state.source_id,
                );
            }
            continue;
        }

        if portable_counts
            .get(&portable_name(name))
            .copied()
            .unwrap_or(0)
            > 1
        {
            let targeted = !is_excluded(&state.spec.exclude, &candidate_rel, meta.is_dir())
                && (matches_any(&state.spec.include, &candidate_rel)
                    || (meta.is_dir()
                        && dir_may_match_include(&state.spec.include, &candidate_rel)));
            if targeted {
                state.complete = false;
                state.denied_count += 1;
                state.denied_categories.insert("path_collision".to_owned());
                push_issue(
                    &mut state.issues,
                    IssueCode::Path,
                    Severity::Warning,
                    "Skipped ambiguous cross-platform colliding names",
                    state.source_id,
                );
            }
            continue;
        }

        if meta.is_dir() {
            if is_excluded(&state.spec.exclude, &candidate_rel, true) {
                state.excluded_count += 1;
                continue;
            }
            if !dir_may_match_include(&state.spec.include, &candidate_rel) {
                continue;
            }
            if candidate_rel.len() >= state.limits.max_depth
                || state.spec.base.segments().len() + candidate_rel.len() >= 64
            {
                state.complete = false;
                push_issue(
                    &mut state.issues,
                    IssueCode::Limit,
                    Severity::Warning,
                    "The scan reached its depth limit",
                    state.source_id,
                );
                continue;
            }
            let dir_id = file_identity_of_path(&entry_path, &meta);
            if !dir_id.is_empty() && !state.visited_dirs.insert(dir_id) {
                state.complete = false;
                push_issue(
                    &mut state.issues,
                    IssueCode::Path,
                    Severity::Warning,
                    "Skipped a repeated directory identity",
                    state.source_id,
                );
                continue;
            }
            subdirs.push((entry_path, candidate_rel));
            continue;
        }

        if is_excluded(&state.spec.exclude, &candidate_rel, false) {
            state.excluded_count += 1;
            continue;
        }
        if !matches_any(&state.spec.include, &candidate_rel) {
            continue;
        }

        let mut full_segments = state.spec.base.segments().to_vec();
        full_segments.extend(candidate_rel.iter().cloned());
        let Ok(path_ref) = PathRef::new(state.spec.base.root_id(), full_segments.clone()) else {
            state.complete = false;
            state.denied_count += 1;
            state.denied_categories.insert("path_escape".to_owned());
            push_issue(
                &mut state.issues,
                IssueCode::Path,
                Severity::Warning,
                "Skipped an entry exceeding logical path limits",
                state.source_id,
            );
            continue;
        };

        if !ordinary_file(&meta) {
            state.denied_count += 1;
            state.denied_categories.insert("unknown_blob".to_owned());
            push_issue(
                &mut state.issues,
                IssueCode::Path,
                Severity::Warning,
                "Skipped a non-ordinary or hard-linked file",
                state.source_id,
            );
            continue;
        }

        let expected_size = meta.len();
        if expected_size > state.limits.max_file_bytes {
            state.complete = false;
            state.skipped_limited_paths.insert(full_segments);
            push_issue(
                &mut state.issues,
                IssueCode::Limit,
                Severity::Warning,
                "Skipped an asset exceeding the file byte limit",
                state.source_id,
            );
            continue;
        }
        let remaining = state.budget.remaining_bytes();
        if expected_size > remaining {
            state.complete = false;
            state.halted = true;
            state.skipped_limited_paths.insert(full_segments);
            push_issue(
                &mut state.issues,
                IssueCode::Limit,
                Severity::Warning,
                "The scan reached its total byte limit",
                state.source_id,
            );
            break;
        }

        let bytes = match read_bounded(&entry_path, state.limits.max_file_bytes.min(remaining)) {
            Ok(bytes) => bytes,
            Err(error) => {
                state.complete = false;
                if error.code == IssueCode::Limit {
                    state.skipped_limited_paths.insert(full_segments);
                }
                push_issue(
                    &mut state.issues,
                    error.code,
                    Severity::Warning,
                    "Skipped an asset that could not be safely read within bounds",
                    state.source_id,
                );
                continue;
            }
        };
        let size_bytes = bytes.len() as u64;
        if state.budget.charge_bytes(size_bytes).is_err() {
            state.complete = false;
            state.halted = true;
            state.skipped_limited_paths.insert(full_segments);
            push_issue(
                &mut state.issues,
                IssueCode::Limit,
                Severity::Warning,
                "The scan reached its byte or time limit",
                state.source_id,
            );
            break;
        }

        let content_digest = digest_bytes(&bytes);
        if state.spec.git_wip {
            state.asset_stats.insert(
                full_segments,
                AssetStat {
                    size_bytes,
                    mtime: file_mtime(&meta),
                    blob_sha256: git_blob_sha256(&bytes),
                },
            );
        }
        drop(bytes);

        state.assets.push(AssetEntry {
            path: path_ref,
            size_bytes,
            content_digest,
            executable: is_executable(&meta),
        });
    }

    for (subdir_path, subdir_rel) in subdirs {
        if state.halted {
            break;
        }
        walk_directory(&subdir_path, subdir_rel, state);
    }
}

fn file_mtime(meta: &fs::Metadata) -> Option<(u32, u32)> {
    let duration = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((duration.as_secs() as u32, duration.subsec_nanos()))
}

fn is_executable(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}

fn matches_any(globs: &[GlobPattern], path: &[String]) -> bool {
    globs.iter().any(|glob| glob.matches(path))
}

fn is_excluded(exclude: &[GlobPattern], path: &[String], is_dir: bool) -> bool {
    exclude.iter().any(|glob| {
        if is_dir {
            glob.segments().last().map(String::as_str) == Some("**") && glob.matches(path)
        } else {
            glob.matches(path)
        }
    })
}

fn dir_may_match_include(include: &[GlobPattern], dir: &[String]) -> bool {
    include.iter().any(|glob| {
        let has_wildcard_dir = glob.segments().iter().any(|seg| seg == "**");
        (has_wildcard_dir || dir.len() < glob.segments().len()) && glob.may_match_prefix(dir)
    })
}

fn git_blob_sha256(content: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(format!("blob {}\0", content.len()).as_bytes());
    hasher.update(content);
    hasher.finalize().into()
}

enum HeadSpec {
    Detached(GitOid),
    Symbolic(String),
}

enum GitDirResolution {
    NotPresent,
    SymlinkRejected,
    OutsideRoot,
    Resolved {
        git_dir: PathBuf,
        repo_to_base_prefix: Vec<String>,
    },
}

fn observe_git_readonly(
    canonical_root_dir: &Path,
    base_dir: &Path,
    state: &mut WalkState<'_>,
) -> Option<GitObservation> {
    if state.budget.check().is_err() {
        state.complete = false;
        push_issue(
            &mut state.issues,
            IssueCode::Limit,
            Severity::Warning,
            "Git observation reached the scan time limit",
            state.source_id,
        );
        return None;
    }

    let (git_dir, repo_to_base_prefix) =
        match locate_git_dir(canonical_root_dir, base_dir, state.spec.base.segments()) {
            GitDirResolution::NotPresent => return None,
            GitDirResolution::SymlinkRejected => {
                state.complete = false;
                state.denied_count += 1;
                state.denied_categories.insert("path_escape".to_owned());
                push_issue(
                    &mut state.issues,
                    IssueCode::Path,
                    Severity::Warning,
                    "Ignored symlinked git metadata",
                    state.source_id,
                );
                return Some(empty_git_observation(false, false));
            }
            GitDirResolution::OutsideRoot => {
                state.complete = false;
                state.denied_count += 1;
                state.denied_categories.insert("path_escape".to_owned());
                push_issue(
                    &mut state.issues,
                    IssueCode::Denied,
                    Severity::Warning,
                    "Git worktree metadata resolves outside the authorized root",
                    state.source_id,
                );
                return Some(empty_git_observation(true, false));
            }
            GitDirResolution::Resolved {
                git_dir,
                repo_to_base_prefix,
            } => (git_dir, repo_to_base_prefix),
        };

    let Ok(head_bytes) = read_bounded(&git_dir.join("HEAD"), MAX_GIT_META_BYTES) else {
        state.complete = false;
        push_issue(
            &mut state.issues,
            IssueCode::Unavailable,
            Severity::Warning,
            "Git HEAD metadata is unavailable",
            state.source_id,
        );
        return Some(empty_git_observation(false, true));
    };
    let Some(head_spec) = parse_head_bytes(&head_bytes) else {
        state.complete = false;
        push_issue(
            &mut state.issues,
            IssueCode::UnsupportedFormat,
            Severity::Warning,
            "Git HEAD metadata has an unsupported format",
            state.source_id,
        );
        return Some(empty_git_observation(false, true));
    };

    let (head_ref, head_oid, detached_head, unborn_head) = match head_spec {
        HeadSpec::Detached(oid) => (None, Some(oid), true, false),
        HeadSpec::Symbolic(ref_name) => {
            let resolved = resolve_symbolic_ref(
                &git_dir,
                &ref_name,
                state.limits.max_file_bytes.min(MAX_PACKED_REFS_BYTES),
            );
            let unborn = resolved.is_none();
            (Some(ref_name), resolved, false, unborn)
        }
    };
    let in_progress_operations = detect_in_progress_operations(&git_dir);

    let index_path = git_dir.join("index");
    let mut index_present = false;
    let mut index_readable = false;
    let mut tracked_in_scope_count = 0;
    let mut modified_stat_count = 0;
    let mut missing_tracked_count = 0;
    let mut untracked_count = 0;
    let mut unmerged_count = 0;
    let mut staged_changes_suspected = false;

    match fs::symlink_metadata(&index_path) {
        Ok(meta) if ordinary_file(&meta) => {
            index_present = true;
            let limit = state
                .limits
                .max_file_bytes
                .min(state.budget.remaining_bytes());
            match read_bounded(&index_path, limit) {
                Ok(index_bytes) => {
                    if let Some(parsed) = parse_dirc_index(
                        &index_bytes,
                        head_oid.as_ref().map(|oid| oid.algorithm),
                        state.limits.max_files,
                    ) {
                        index_readable = true;
                        let mut scoped_tracked: BTreeMap<Vec<String>, &ParsedIndexEntry> =
                            BTreeMap::new();
                        let mut any_intent_to_add = false;
                        for entry in &parsed.entries {
                            let Some(rel_segments) =
                                strip_prefix_segments(&entry.segments, &repo_to_base_prefix)
                            else {
                                continue;
                            };
                            if rel_segments.is_empty()
                                || rel_segments.iter().any(|seg| hard_denied_component(seg))
                                || !rel_segments
                                    .iter()
                                    .all(|seg| valid_segment(seg) && local_component_allowed(seg))
                                || is_excluded(&state.spec.exclude, rel_segments, false)
                                || !matches_any(&state.spec.include, rel_segments)
                            {
                                continue;
                            }
                            if entry.stage != 0 {
                                unmerged_count += 1;
                                continue;
                            }
                            if !matches!(entry.mode, 0o100644 | 0o100755) {
                                continue;
                            }
                            any_intent_to_add |= entry.intent_to_add;
                            let mut full_segments = state.spec.base.segments().to_vec();
                            full_segments.extend(rel_segments.iter().cloned());
                            scoped_tracked.insert(full_segments, entry);
                        }
                        tracked_in_scope_count = scoped_tracked.len();
                        for (full_segments, entry) in &scoped_tracked {
                            if let Some(stat) = state.asset_stats.get(full_segments) {
                                let modified = match parsed.algorithm {
                                    GitOidAlgorithm::Sha256 => {
                                        stat.blob_sha256.as_slice() != entry.oid.as_slice()
                                    }
                                    GitOidAlgorithm::Sha1 => {
                                        stat.size_bytes != u64::from(entry.file_size)
                                            || (entry.mtime_sec != 0
                                                && stat.mtime.is_some_and(|(sec, nsec)| {
                                                    sec != entry.mtime_sec
                                                        || (entry.mtime_nsec != 0
                                                            && nsec != entry.mtime_nsec)
                                                }))
                                    }
                                };
                                if modified {
                                    modified_stat_count += 1;
                                }
                            } else if !state.skipped_limited_paths.contains(full_segments)
                                && !path_exists_under_root(canonical_root_dir, full_segments)
                            {
                                missing_tracked_count += 1;
                            }
                        }
                        untracked_count = state
                            .asset_stats
                            .keys()
                            .filter(|path| !scoped_tracked.contains_key(*path))
                            .count();
                        staged_changes_suspected = any_intent_to_add
                            || (unborn_head && !parsed.entries.is_empty())
                            || (!parsed.entries.is_empty()
                                && (!parsed.has_tree_extension || parsed.tree_cache_invalidated));
                    } else {
                        state.complete = false;
                        push_issue(
                            &mut state.issues,
                            IssueCode::Unavailable,
                            Severity::Warning,
                            "Git index could not be verified",
                            state.source_id,
                        );
                    }
                }
                Err(error) => {
                    state.complete = false;
                    push_issue(
                        &mut state.issues,
                        error.code,
                        Severity::Warning,
                        "Git index read exceeded limits or was unavailable",
                        state.source_id,
                    );
                }
            }
        }
        Ok(_) => {
            index_present = true;
            state.complete = false;
            state.denied_count += 1;
            state.denied_categories.insert("path_escape".to_owned());
            push_issue(
                &mut state.issues,
                IssueCode::Path,
                Severity::Warning,
                "Skipped non-ordinary git index file",
                state.source_id,
            );
        }
        Err(_) => {
            untracked_count = state.assets.len();
        }
    }

    let wip_detected = modified_stat_count > 0
        || missing_tracked_count > 0
        || untracked_count > 0
        || unmerged_count > 0
        || staged_changes_suspected
        || !in_progress_operations.is_empty();
    let wip_state = if wip_detected {
        GitWipState::Detected
    } else if index_readable {
        GitWipState::NoneObserved
    } else {
        GitWipState::Unknown
    };

    Some(GitObservation {
        worktree_detected: true,
        git_dir_within_root: true,
        head_ref,
        head_oid,
        detached_head,
        unborn_head,
        index_present,
        index_readable,
        tracked_in_scope_count,
        modified_stat_count,
        missing_tracked_count,
        untracked_count,
        unmerged_count,
        staged_changes_suspected,
        in_progress_operations,
        wip_state,
        wip_detected,
        complete_git_checkpoint: false,
    })
}

fn empty_git_observation(worktree_detected: bool, git_dir_within_root: bool) -> GitObservation {
    GitObservation {
        worktree_detected,
        git_dir_within_root,
        head_ref: None,
        head_oid: None,
        detached_head: false,
        unborn_head: false,
        index_present: false,
        index_readable: false,
        tracked_in_scope_count: 0,
        modified_stat_count: 0,
        missing_tracked_count: 0,
        untracked_count: 0,
        unmerged_count: 0,
        staged_changes_suspected: false,
        in_progress_operations: Vec::new(),
        wip_state: GitWipState::Unknown,
        wip_detected: false,
        complete_git_checkpoint: false,
    }
}

fn locate_git_dir(
    canonical_root_dir: &Path,
    base_dir: &Path,
    base_segments: &[String],
) -> GitDirResolution {
    let candidates: Vec<(&Path, Vec<String>)> = if base_dir == canonical_root_dir {
        vec![(canonical_root_dir, Vec::new())]
    } else {
        vec![
            (base_dir, Vec::new()),
            (canonical_root_dir, base_segments.to_vec()),
        ]
    };
    for (repo_root, repo_to_base_prefix) in candidates {
        let dot_git = repo_root.join(".git");
        let Ok(meta) = fs::symlink_metadata(&dot_git) else {
            continue;
        };
        if reparse_or_symlink(&meta) {
            return GitDirResolution::SymlinkRejected;
        }
        if meta.is_dir() {
            return GitDirResolution::Resolved {
                git_dir: dot_git,
                repo_to_base_prefix,
            };
        }
        if ordinary_file(&meta) {
            let Ok(bytes) = read_bounded(&dot_git, MAX_GIT_META_BYTES) else {
                return GitDirResolution::OutsideRoot;
            };
            let Some(target) = parse_gitdir_pointer(&bytes) else {
                return GitDirResolution::NotPresent;
            };
            return match resolve_gitdir_within_root(canonical_root_dir, repo_root, &target) {
                Some(git_dir) => GitDirResolution::Resolved {
                    git_dir,
                    repo_to_base_prefix,
                },
                None => GitDirResolution::OutsideRoot,
            };
        }
        return GitDirResolution::SymlinkRejected;
    }
    GitDirResolution::NotPresent
}

fn parse_gitdir_pointer(bytes: &[u8]) -> Option<String> {
    let line = trim_single_newline(std::str::from_utf8(bytes).ok()?);
    let target = line.strip_prefix("gitdir: ")?;
    if target.is_empty() || target.len() > 2048 || target.chars().any(char::is_control) {
        return None;
    }
    Some(target.to_owned())
}

fn resolve_gitdir_within_root(
    canonical_root_dir: &Path,
    repo_root: &Path,
    target: &str,
) -> Option<PathBuf> {
    let target_path = Path::new(target);
    let mut stack: Vec<String> = Vec::new();
    if target_path.is_absolute() {
        push_normalized_components(
            &mut stack,
            target_path.strip_prefix(canonical_root_dir).ok()?,
        )?;
    } else {
        push_normalized_components(&mut stack, repo_root.strip_prefix(canonical_root_dir).ok()?)?;
        push_normalized_components(&mut stack, target_path)?;
    }
    if stack.is_empty() || stack.len() > 64 {
        return None;
    }
    let mut current = canonical_root_dir.to_path_buf();
    for segment in &stack {
        current.push(segment);
        let meta = fs::symlink_metadata(&current).ok()?;
        if !meta.is_dir() || reparse_or_symlink(&meta) {
            return None;
        }
    }
    let canonical = fs::canonicalize(&current).ok()?;
    (canonical == current && canonical.starts_with(canonical_root_dir)).then_some(current)
}

fn push_normalized_components(stack: &mut Vec<String>, path: &Path) -> Option<()> {
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                stack.pop()?;
            }
            Component::Normal(part) => {
                let text = part.to_str()?;
                if text.is_empty()
                    || text
                        .chars()
                        .any(|ch| ch.is_control() || matches!(ch, '/' | '\\' | ':'))
                {
                    return None;
                }
                stack.push(text.to_owned());
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(())
}

fn trim_single_newline(text: &str) -> &str {
    let text = text.strip_suffix('\n').unwrap_or(text);
    text.strip_suffix('\r').unwrap_or(text)
}

fn parse_head_bytes(bytes: &[u8]) -> Option<HeadSpec> {
    let line = trim_single_newline(std::str::from_utf8(bytes).ok()?);
    if let Some(ref_name) = line.strip_prefix("ref: ") {
        return valid_git_ref_name(ref_name).then(|| HeadSpec::Symbolic(ref_name.to_owned()));
    }
    parse_git_oid(line).map(HeadSpec::Detached)
}

fn valid_git_ref_name(ref_name: &str) -> bool {
    if !ref_name.starts_with("refs/") || ref_name.len() > 512 {
        return false;
    }
    let parts: Vec<&str> = ref_name.split('/').collect();
    (2..=32).contains(&parts.len())
        && parts.iter().all(|part| {
            valid_segment(part)
                && local_component_allowed(part)
                && !part.chars().any(char::is_whitespace)
                && !part.contains("..")
        })
}

fn parse_git_oid(text: &str) -> Option<GitOid> {
    let is_lower_hex = text
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'));
    if !is_lower_hex {
        return None;
    }
    match text.len() {
        40 => Some(GitOid {
            algorithm: GitOidAlgorithm::Sha1,
            hex: text.to_owned(),
        }),
        64 => Some(GitOid {
            algorithm: GitOidAlgorithm::Sha256,
            hex: text.to_owned(),
        }),
        _ => None,
    }
}

fn resolve_symbolic_ref(
    git_dir: &Path,
    initial_ref: &str,
    packed_refs_limit: u64,
) -> Option<GitOid> {
    let mut current_ref = initial_ref.to_owned();
    for _ in 0..MAX_REF_HOPS {
        if !valid_git_ref_name(&current_ref) {
            return None;
        }
        if let Some(loose_path) = safe_join_git_subpath(git_dir, &current_ref)
            && let Ok(bytes) = read_bounded(&loose_path, MAX_GIT_META_BYTES)
            && let Some(parsed) = parse_head_bytes(&bytes)
        {
            match parsed {
                HeadSpec::Detached(oid) => return Some(oid),
                HeadSpec::Symbolic(next_ref) => {
                    current_ref = next_ref;
                    continue;
                }
            }
        }
        return lookup_packed_ref(git_dir, &current_ref, packed_refs_limit);
    }
    None
}

fn safe_join_git_subpath(git_dir: &Path, ref_name: &str) -> Option<PathBuf> {
    let mut current = git_dir.to_path_buf();
    let segments: Vec<&str> = ref_name.split('/').collect();
    for (index, segment) in segments.iter().enumerate() {
        current.push(segment);
        let meta = fs::symlink_metadata(&current).ok()?;
        if reparse_or_symlink(&meta) {
            return None;
        }
        if index + 1 < segments.len() {
            if !meta.is_dir() {
                return None;
            }
        } else if !ordinary_file(&meta) {
            return None;
        }
    }
    Some(current)
}

fn lookup_packed_ref(git_dir: &Path, ref_name: &str, limit: u64) -> Option<GitOid> {
    let bytes = read_bounded(&git_dir.join("packed-refs"), limit).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    for raw_line in text.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() || line.starts_with('#') || line.starts_with('^') {
            continue;
        }
        if let Some((oid_str, target_ref)) = line.split_once(' ')
            && target_ref == ref_name
        {
            return parse_git_oid(oid_str);
        }
    }
    None
}

fn detect_in_progress_operations(git_dir: &Path) -> Vec<String> {
    let has_file = |name: &str| {
        fs::symlink_metadata(git_dir.join(name))
            .ok()
            .as_ref()
            .is_some_and(ordinary_file)
    };
    let has_dir = |name: &str| {
        fs::symlink_metadata(git_dir.join(name))
            .ok()
            .is_some_and(|m| m.is_dir() && !reparse_or_symlink(&m))
    };
    let mut ops = Vec::new();
    if has_file("MERGE_HEAD") {
        ops.push("merge".to_owned());
    }
    if has_file("REBASE_HEAD") || has_dir("rebase-merge") || has_dir("rebase-apply") {
        ops.push("rebase".to_owned());
    }
    if has_file("CHERRY_PICK_HEAD") {
        ops.push("cherry-pick".to_owned());
    }
    if has_file("REVERT_HEAD") {
        ops.push("revert".to_owned());
    }
    if has_file("BISECT_LOG") {
        ops.push("bisect".to_owned());
    }
    ops
}

fn strip_prefix_segments<'a>(segments: &'a [String], prefix: &[String]) -> Option<&'a [String]> {
    (segments.len() >= prefix.len() && segments[..prefix.len()] == *prefix)
        .then(|| &segments[prefix.len()..])
}

fn path_exists_under_root(canonical_root_dir: &Path, segments: &[String]) -> bool {
    let mut current = canonical_root_dir.to_path_buf();
    for (index, segment) in segments.iter().enumerate() {
        current.push(segment);
        let Ok(meta) = fs::symlink_metadata(&current) else {
            return false;
        };
        if reparse_or_symlink(&meta) || (index + 1 < segments.len() && !meta.is_dir()) {
            return false;
        }
    }
    true
}

struct ParsedIndexEntry {
    segments: Vec<String>,
    oid: Vec<u8>,
    mode: u32,
    file_size: u32,
    mtime_sec: u32,
    mtime_nsec: u32,
    stage: u8,
    intent_to_add: bool,
}

struct ParsedDircIndex {
    algorithm: GitOidAlgorithm,
    entries: Vec<ParsedIndexEntry>,
    has_tree_extension: bool,
    tree_cache_invalidated: bool,
}

fn parse_dirc_index(
    bytes: &[u8],
    expected_algorithm: Option<GitOidAlgorithm>,
    max_entries: usize,
) -> Option<ParsedDircIndex> {
    if bytes.len() < 12 || &bytes[0..4] != b"DIRC" {
        return None;
    }
    let version = u32::from_be_bytes(bytes[4..8].try_into().ok()?);
    let entry_count = u32::from_be_bytes(bytes[8..12].try_into().ok()?) as usize;
    if !matches!(version, 2..=4) || entry_count > max_entries {
        return None;
    }
    let is_verified_sha256 = bytes.len() >= 44
        && Sha256::digest(&bytes[..bytes.len() - 32]).as_slice() == &bytes[bytes.len() - 32..];
    let (algorithm, oid_len) = match expected_algorithm {
        Some(GitOidAlgorithm::Sha256) => {
            if !is_verified_sha256 {
                return None;
            }
            (GitOidAlgorithm::Sha256, 32)
        }
        Some(GitOidAlgorithm::Sha1) => (GitOidAlgorithm::Sha1, 20),
        None => {
            if is_verified_sha256 {
                (GitOidAlgorithm::Sha256, 32)
            } else {
                (GitOidAlgorithm::Sha1, 20)
            }
        }
    };
    if bytes.len() < 12 + oid_len {
        return None;
    }

    let payload = &bytes[..bytes.len() - oid_len];
    let mut offset = 12_usize;
    let mut entries = Vec::with_capacity(entry_count.min(1024));
    let mut prev_path: Vec<u8> = Vec::new();

    for _ in 0..entry_count {
        let entry_start = offset;
        let fixed_end = offset
            .checked_add(40)?
            .checked_add(oid_len)?
            .checked_add(2)?;
        if fixed_end > payload.len() {
            return None;
        }
        let mtime_sec = u32::from_be_bytes(payload[offset + 8..offset + 12].try_into().ok()?);
        let mtime_nsec = u32::from_be_bytes(payload[offset + 12..offset + 16].try_into().ok()?);
        let mode = u32::from_be_bytes(payload[offset + 24..offset + 28].try_into().ok()?);
        let file_size = u32::from_be_bytes(payload[offset + 36..offset + 40].try_into().ok()?);
        let oid = payload[offset + 40..offset + 40 + oid_len].to_vec();
        let flags = u16::from_be_bytes(payload[offset + 40 + oid_len..fixed_end].try_into().ok()?);
        let stage = ((flags >> 12) & 0x3) as u8;
        let extended = version >= 3 && (flags & 0x4000) != 0;
        offset = fixed_end;

        let intent_to_add = if extended {
            if offset + 2 > payload.len() {
                return None;
            }
            let ext_flags = u16::from_be_bytes(payload[offset..offset + 2].try_into().ok()?);
            offset += 2;
            (ext_flags & 0x2000) != 0
        } else {
            false
        };

        let raw_path = if version < 4 {
            let nul_pos = payload[offset..].iter().position(|byte| *byte == 0)?;
            let slice = payload[offset..offset + nul_pos].to_vec();
            offset += nul_pos + 1;
            let remainder = (offset - entry_start) % 8;
            if remainder != 0 {
                offset = offset.checked_add(8 - remainder)?;
            }
            if offset > payload.len() {
                return None;
            }
            slice
        } else {
            let strip_len = read_git_varint(payload, &mut offset)?;
            let nul_pos = payload[offset..].iter().position(|byte| *byte == 0)?;
            let suffix = &payload[offset..offset + nul_pos];
            offset += nul_pos + 1;
            let keep_len = prev_path.len().checked_sub(strip_len)?;
            let mut combined = Vec::with_capacity(keep_len + suffix.len());
            combined.extend_from_slice(&prev_path[..keep_len]);
            combined.extend_from_slice(suffix);
            combined
        };
        prev_path = raw_path.clone();

        if let Ok(path_text) = std::str::from_utf8(&raw_path) {
            let segments: Vec<String> = path_text.split('/').map(str::to_owned).collect();
            if !segments.is_empty() && segments.iter().all(|seg| !seg.is_empty()) {
                entries.push(ParsedIndexEntry {
                    segments,
                    oid,
                    mode,
                    file_size,
                    mtime_sec,
                    mtime_nsec,
                    stage,
                    intent_to_add,
                });
            }
        }
    }

    let mut has_tree_extension = false;
    let mut tree_cache_invalidated = false;
    while offset < payload.len() {
        if offset + 8 > payload.len() {
            return None;
        }
        let ext_sig = &payload[offset..offset + 4];
        if !ext_sig.iter().all(|byte| byte.is_ascii_alphabetic()) {
            return None;
        }
        let ext_len = u32::from_be_bytes(payload[offset + 4..offset + 8].try_into().ok()?) as usize;
        offset += 8;
        let ext_end = offset.checked_add(ext_len)?;
        if ext_end > payload.len() {
            return None;
        }
        if ext_sig == b"TREE" {
            has_tree_extension = true;
            if !tree_cache_is_valid(&payload[offset..ext_end], oid_len) {
                tree_cache_invalidated = true;
            }
        }
        offset = ext_end;
    }

    Some(ParsedDircIndex {
        algorithm,
        entries,
        has_tree_extension,
        tree_cache_invalidated,
    })
}

fn read_git_varint(bytes: &[u8], offset: &mut usize) -> Option<usize> {
    let mut byte = *bytes.get(*offset)?;
    *offset += 1;
    let mut value = (byte & 0x7f) as usize;
    while (byte & 0x80) != 0 {
        byte = *bytes.get(*offset)?;
        *offset += 1;
        value = value
            .checked_add(1)?
            .checked_shl(7)?
            .checked_add((byte & 0x7f) as usize)?;
    }
    Some(value)
}

fn tree_cache_is_valid(data: &[u8], oid_len: usize) -> bool {
    let mut offset = 0_usize;
    let mut saw_root = false;
    while offset < data.len() {
        let Some(nul) = data[offset..].iter().position(|byte| *byte == 0) else {
            return false;
        };
        let is_root = offset == 0 && nul == 0;
        offset += nul + 1;
        let Some(newline) = data[offset..].iter().position(|byte| *byte == b'\n') else {
            return false;
        };
        let Ok(header) = std::str::from_utf8(&data[offset..offset + newline]) else {
            return false;
        };
        offset += newline + 1;
        let Some((count_str, _)) = header.split_once(' ') else {
            return false;
        };
        let Ok(entry_count) = count_str.parse::<i64>() else {
            return false;
        };
        if is_root {
            saw_root = true;
        }
        if entry_count < 0 {
            return false;
        }
        let Some(next_offset) = offset.checked_add(oid_len) else {
            return false;
        };
        if next_offset > data.len() {
            return false;
        }
        offset = next_offset;
    }
    saw_root
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn glob(segments: &[&str]) -> GlobPattern {
        GlobPattern::new(segments.iter().map(|value| (*value).to_owned()).collect()).unwrap()
    }

    fn build_dirc_v2_sha1_index(
        entries: &[(&str, u32, u32, u8)],
        tree_entry_count: Option<i64>,
    ) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(b"DIRC");
        data.extend_from_slice(&2_u32.to_be_bytes());
        data.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        for (path, size, mode, stage) in entries {
            let entry_start = data.len();
            data.extend_from_slice(&[0_u8; 24]);
            data.extend_from_slice(&mode.to_be_bytes());
            data.extend_from_slice(&[0_u8; 8]);
            data.extend_from_slice(&size.to_be_bytes());
            data.extend_from_slice(&[0x33_u8; 20]);
            let flags = (((*stage as u16) & 0x3) << 12) | (path.len().min(0x0fff) as u16);
            data.extend_from_slice(&flags.to_be_bytes());
            data.extend_from_slice(path.as_bytes());
            data.push(0);
            let rem = (data.len() - entry_start) % 8;
            if rem != 0 {
                data.extend(std::iter::repeat_n(0_u8, 8 - rem));
            }
        }
        if let Some(count) = tree_entry_count {
            let mut ext = vec![0_u8];
            ext.extend_from_slice(format!("{count} 0\n").as_bytes());
            if count >= 0 {
                ext.extend_from_slice(&[0x11_u8; 20]);
            }
            data.extend_from_slice(b"TREE");
            data.extend_from_slice(&(ext.len() as u32).to_be_bytes());
            data.extend_from_slice(&ext);
        }
        data.extend_from_slice(&[0xaa_u8; 20]);
        data
    }

    fn build_dirc_v4_sha256_index(entries: &[(&str, [u8; 32], u32, u32)]) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(b"DIRC");
        data.extend_from_slice(&4_u32.to_be_bytes());
        data.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        let mut prev = String::new();
        for (path, oid, size, mode) in entries {
            data.extend_from_slice(&[0_u8; 24]);
            data.extend_from_slice(&mode.to_be_bytes());
            data.extend_from_slice(&[0_u8; 8]);
            data.extend_from_slice(&size.to_be_bytes());
            data.extend_from_slice(oid);
            data.extend_from_slice(&(path.len().min(0x0fff) as u16).to_be_bytes());
            let common = prev
                .bytes()
                .zip(path.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            data.push((prev.len() - common) as u8);
            data.extend_from_slice(&path.as_bytes()[common..]);
            data.push(0);
            prev = (*path).to_owned();
        }
        let mut ext = vec![0_u8];
        ext.extend_from_slice(format!("{} 0\n", entries.len()).as_bytes());
        ext.extend_from_slice(&[0x22_u8; 32]);
        data.extend_from_slice(b"TREE");
        data.extend_from_slice(&(ext.len() as u32).to_be_bytes());
        data.extend_from_slice(&ext);
        let checksum: [u8; 32] = Sha256::digest(&data).into();
        data.extend_from_slice(&checksum);
        data
    }

    #[test]
    fn collects_inventory_with_include_exclude_and_stable_structural_fingerprint() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("docs")).unwrap();
        fs::create_dir_all(root.path().join("src")).unwrap();
        fs::write(root.path().join("docs/guide.md"), b"SYNTHETIC_GUIDE_V1").unwrap();
        fs::write(root.path().join("docs/draft.tmp"), b"SYNTHETIC_TMP").unwrap();
        fs::write(root.path().join("src/app.rs"), b"fn main() {}\n").unwrap();

        let spec = WorkspaceAssetSpec {
            base: PathRef::new("workspace", vec![]).unwrap(),
            include: vec![glob(&["docs", "**"]), glob(&["src", "*.rs"])],
            exclude: vec![glob(&["docs", "*.tmp"])],
            git_wip: false,
        };
        let first = WorkspaceAssetBlock::collect(
            root.path(),
            "project-files",
            &spec,
            &ScanLimits::default(),
        )
        .unwrap();
        assert!(first.complete);
        assert_eq!(first.excluded_count, 1);
        assert_eq!(first.assets.len(), 2);
        assert_eq!(
            first.assets[0].content_digest,
            digest_bytes(b"SYNTHETIC_GUIDE_V1")
        );

        fs::write(
            root.path().join("docs/guide.md"),
            b"SYNTHETIC_GUIDE_V2_EDITED",
        )
        .unwrap();
        let second = WorkspaceAssetBlock::collect(
            root.path(),
            "project-files",
            &spec,
            &ScanLimits::default(),
        )
        .unwrap();
        assert_eq!(
            second.assets[0].content_digest,
            digest_bytes(b"SYNTHETIC_GUIDE_V2_EDITED")
        );
        assert_eq!(first.fingerprint, second.fingerprint);

        let serialized = serde_json::to_string(&second).unwrap();
        assert!(!serialized.contains("SYNTHETIC_GUIDE_V2_EDITED"));
        assert!(!serialized.contains("SYNTHETIC_TMP"));
        assert!(!serialized.contains(&*root.path().to_string_lossy()));
    }

    #[test]
    fn hard_deny_overrides_include_without_leaking_names_or_contents() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("docs")).unwrap();
        fs::create_dir_all(root.path().join(".ssh")).unwrap();
        fs::create_dir_all(root.path().join(".agent-sync")).unwrap();
        fs::write(root.path().join("docs/safe.md"), b"safe").unwrap();
        fs::write(root.path().join(".env"), b"SYNTHETIC_ENV_SECRET").unwrap();
        fs::write(root.path().join("session_token.json"), b"SYNTHETIC_TOKEN").unwrap();
        fs::write(root.path().join("sample.db-wal"), b"SYNTHETIC_WAL").unwrap();
        fs::write(root.path().join(".ssh/id_ed25519"), b"SYNTHETIC_SSH_KEY").unwrap();
        fs::write(
            root.path().join(".agent-sync/HANDOFF.md"),
            b"SYNTHETIC_HANDOFF",
        )
        .unwrap();

        let spec = WorkspaceAssetSpec {
            base: PathRef::new("workspace", vec![]).unwrap(),
            include: vec![
                glob(&["**"]),
                glob(&[".env"]),
                glob(&[".ssh", "**"]),
                glob(&[".agent-sync", "**"]),
            ],
            exclude: vec![],
            git_wip: false,
        };
        let capture =
            WorkspaceAssetBlock::collect(root.path(), "all-assets", &spec, &ScanLimits::default())
                .unwrap();
        assert!(capture.complete);
        assert_eq!(capture.assets.len(), 1);
        assert!(
            capture
                .denied_categories
                .contains(&"platform_login".to_owned())
        );
        assert!(
            capture
                .denied_categories
                .contains(&"hard_denied_component".to_owned())
        );
        assert!(
            capture
                .issues
                .iter()
                .any(|issue| issue.code == IssueCode::Sensitive)
        );

        let serialized = serde_json::to_string(&capture).unwrap();
        for banned in [
            ".env",
            "session_token.json",
            "sample.db-wal",
            "id_ed25519",
            "SYNTHETIC_ENV_SECRET",
            "SYNTHETIC_TOKEN",
            "SYNTHETIC_SSH_KEY",
            "SYNTHETIC_HANDOFF",
        ] {
            assert!(!serialized.contains(banned));
        }

        let denied_base = WorkspaceAssetSpec {
            base: PathRef::new("workspace", vec![".ssh".into()]).unwrap(),
            include: vec![glob(&["**"])],
            exclude: vec![],
            git_wip: false,
        };
        assert_eq!(
            WorkspaceAssetBlock::collect(
                root.path(),
                "denied",
                &denied_base,
                &ScanLimits::default()
            )
            .unwrap_err()
            .code,
            IssueCode::Denied
        );
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinks_hardlinks_and_unportable_names() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), b"OUTSIDE_DATA").unwrap();
        fs::write(root.path().join("allowed.md"), b"allowed").unwrap();
        fs::write(root.path().join("hard_a.md"), b"linked").unwrap();
        fs::hard_link(root.path().join("hard_a.md"), root.path().join("hard_b.md")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            root.path().join("link.md"),
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("link_dir")).unwrap();
        fs::write(root.path().join("CON.md"), b"reserved").unwrap();

        let spec = WorkspaceAssetSpec {
            base: PathRef::new("workspace", vec![]).unwrap(),
            include: vec![glob(&["**"])],
            exclude: vec![],
            git_wip: false,
        };
        let capture =
            WorkspaceAssetBlock::collect(root.path(), "safe-scan", &spec, &ScanLimits::default())
                .unwrap();
        assert!(!capture.complete);
        assert_eq!(capture.assets.len(), 1);
        assert!(
            capture
                .denied_categories
                .contains(&"path_escape".to_owned())
        );
        assert!(
            capture
                .denied_categories
                .contains(&"unknown_blob".to_owned())
        );
        let serialized = serde_json::to_string(&capture).unwrap();
        assert!(!serialized.contains("OUTSIDE_DATA"));
        assert!(!serialized.contains("CON.md"));
    }

    #[test]
    fn enforces_scan_bounds_for_depth_file_bytes_and_time() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("a/b/c")).unwrap();
        fs::write(root.path().join("a/b/c/deep.md"), b"deep").unwrap();
        fs::write(root.path().join("small.md"), b"ok").unwrap();
        fs::write(root.path().join("large.md"), vec![b'x'; 256]).unwrap();

        let spec = WorkspaceAssetSpec {
            base: PathRef::new("workspace", vec![]).unwrap(),
            include: vec![glob(&["**"])],
            exclude: vec![],
            git_wip: false,
        };
        let limits = ScanLimits {
            max_depth: 1,
            max_file_bytes: 32,
            ..ScanLimits::default()
        };
        let capture = WorkspaceAssetBlock::collect(root.path(), "bounded", &spec, &limits).unwrap();
        assert!(!capture.complete);
        assert_eq!(capture.assets.len(), 1);
        assert!(
            capture
                .issues
                .iter()
                .any(|issue| issue.code == IssueCode::Limit)
        );

        let timed = WorkspaceAssetBlock::collect(
            root.path(),
            "timed",
            &spec,
            &ScanLimits {
                max_duration: Duration::ZERO,
                ..ScanLimits::default()
            },
        )
        .unwrap();
        assert!(!timed.complete);
        assert!(timed.assets.is_empty());
    }

    #[test]
    fn detects_read_only_git_head_and_wip_without_executing_hooks_or_drifting_fingerprint() {
        let root = tempfile::tempdir().unwrap();
        let git_dir = root.path().join(".git");
        fs::create_dir_all(git_dir.join("refs/heads")).unwrap();
        fs::create_dir_all(git_dir.join("objects")).unwrap();
        fs::create_dir_all(git_dir.join("hooks")).unwrap();
        fs::create_dir_all(root.path().join("docs")).unwrap();

        let marker = root.path().join("hook_marker");
        let hook = format!("#!/bin/sh\ntouch {}\n", marker.display());
        fs::write(git_dir.join("hooks/pre-commit"), &hook).unwrap();
        fs::write(git_dir.join("hooks/fsmonitor-watchman"), &hook).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let exec = fs::Permissions::from_mode(0o755);
            fs::set_permissions(git_dir.join("hooks/pre-commit"), exec.clone()).unwrap();
            fs::set_permissions(git_dir.join("hooks/fsmonitor-watchman"), exec).unwrap();
        }
        fs::write(
            git_dir.join("config"),
            format!("[core]\n\tfsmonitor = touch {}\n[remote \"origin\"]\n\turl = SYNTHETIC_REMOTE_TOKEN@example.invalid:org/repo.git\n", marker.display()),
        ).unwrap();

        let head_commit = "0123456789abcdef0123456789abcdef01234567";
        fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(git_dir.join("refs/heads/main"), format!("{head_commit}\n")).unwrap();
        fs::write(git_dir.join("MERGE_HEAD"), format!("{head_commit}\n")).unwrap();

        fs::write(root.path().join("docs/clean.md"), b"clean\n").unwrap();
        fs::write(
            root.path().join("docs/modified.md"),
            b"modified longer body\n",
        )
        .unwrap();
        fs::write(root.path().join("docs/untracked.md"), b"untracked\n").unwrap();

        let index_bytes = build_dirc_v2_sha1_index(
            &[
                ("docs/clean.md", 6, 0o100644, 0),
                ("docs/deleted.md", 9, 0o100644, 0),
                ("docs/modified.md", 5, 0o100644, 0),
                ("docs/conflict.md", 6, 0o100644, 1),
            ],
            Some(-1),
        );
        fs::write(git_dir.join("index"), index_bytes).unwrap();

        assert!(local_git_worktree(root.path()));
        let spec = WorkspaceAssetSpec {
            base: PathRef::new("workspace", vec!["docs".into()]).unwrap(),
            include: vec![glob(&["*.md"])],
            exclude: vec![],
            git_wip: true,
        };
        let first =
            WorkspaceAssetBlock::collect(root.path(), "git-docs", &spec, &ScanLimits::default())
                .unwrap();
        assert!(!marker.exists());
        let git = first.git.as_ref().unwrap();
        assert!(git.worktree_detected && git.git_dir_within_root && git.index_readable);
        assert_eq!(git.head_ref.as_deref(), Some("refs/heads/main"));
        assert_eq!(
            git.head_oid,
            Some(GitOid {
                algorithm: GitOidAlgorithm::Sha1,
                hex: head_commit.to_owned()
            })
        );
        assert_eq!(git.tracked_in_scope_count, 3);
        assert_eq!(git.modified_stat_count, 1);
        assert_eq!(git.missing_tracked_count, 1);
        assert_eq!(git.untracked_count, 1);
        assert_eq!(git.unmerged_count, 1);
        assert!(git.staged_changes_suspected);
        assert_eq!(git.in_progress_operations, vec!["merge".to_owned()]);
        assert_eq!(git.wip_state, GitWipState::Detected);
        assert!(git.wip_detected);
        assert!(!git.complete_git_checkpoint);

        let next_commit = "fedcba9876543210fedcba9876543210fedcba98";
        fs::write(git_dir.join("refs/heads/main"), format!("{next_commit}\n")).unwrap();
        let second =
            WorkspaceAssetBlock::collect(root.path(), "git-docs", &spec, &ScanLimits::default())
                .unwrap();
        assert_eq!(first.fingerprint, second.fingerprint);

        let serialized = serde_json::to_string(&first).unwrap();
        assert!(!serialized.contains("SYNTHETIC_REMOTE_TOKEN"));
        assert!(!serialized.contains("example.invalid"));
    }

    #[test]
    fn clean_sha256_v4_git_repo_and_external_worktree_boundaries() {
        let root = tempfile::tempdir().unwrap();
        let git_dir = root.path().join(".git");
        fs::create_dir_all(git_dir.join("objects")).unwrap();
        fs::create_dir_all(root.path().join("docs")).unwrap();
        let head_oid = "a".repeat(64);
        fs::write(git_dir.join("HEAD"), "ref: refs/heads/release\n").unwrap();
        fs::write(
            git_dir.join("packed-refs"),
            format!("# pack-refs\n{head_oid} refs/heads/release\n"),
        )
        .unwrap();
        let file_a = b"alpha\n";
        let file_b = b"beta\n";
        fs::write(root.path().join("docs/alpha.md"), file_a).unwrap();
        fs::write(root.path().join("docs/alpha-two.md"), file_b).unwrap();
        fs::write(
            git_dir.join("index"),
            build_dirc_v4_sha256_index(&[
                (
                    "docs/alpha-two.md",
                    git_blob_sha256(file_b),
                    file_b.len() as u32,
                    0o100644,
                ),
                (
                    "docs/alpha.md",
                    git_blob_sha256(file_a),
                    file_a.len() as u32,
                    0o100644,
                ),
            ]),
        )
        .unwrap();

        let spec = WorkspaceAssetSpec {
            base: PathRef::new("workspace", vec![]).unwrap(),
            include: vec![glob(&["docs", "*.md"])],
            exclude: vec![],
            git_wip: true,
        };
        let clean =
            WorkspaceAssetBlock::collect(root.path(), "sha256-repo", &spec, &ScanLimits::default())
                .unwrap();
        let git = clean.git.as_ref().unwrap();
        assert!(git.index_readable);
        assert_eq!(git.wip_state, GitWipState::NoneObserved);
        assert!(!git.wip_detected);
        assert!(!git.complete_git_checkpoint);

        let linked = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside_git = outside.path().join("external_git_meta");
        fs::create_dir_all(&outside_git).unwrap();
        fs::write(
            outside_git.join("HEAD"),
            "0123456789abcdef0123456789abcdef01234567\n",
        )
        .unwrap();
        fs::write(
            linked.path().join(".git"),
            format!("gitdir: {}\n", outside_git.display()),
        )
        .unwrap();
        fs::write(linked.path().join("notes.md"), b"notes").unwrap();
        assert!(local_git_worktree(linked.path()));
        let linked_spec = WorkspaceAssetSpec {
            base: PathRef::new("workspace", vec![]).unwrap(),
            include: vec![glob(&["*.md"])],
            exclude: vec![],
            git_wip: true,
        };
        let blocked = WorkspaceAssetBlock::collect(
            linked.path(),
            "linked",
            &linked_spec,
            &ScanLimits::default(),
        )
        .unwrap();
        assert!(!blocked.complete);
        let bgit = blocked.git.as_ref().unwrap();
        assert!(bgit.worktree_detected && !bgit.git_dir_within_root && bgit.head_oid.is_none());
        assert_eq!(bgit.wip_state, GitWipState::Unknown);
        assert!(!bgit.complete_git_checkpoint);
        let json = serde_json::to_string(&blocked).unwrap();
        assert!(!json.contains("external_git_meta"));

        let traversal = tempfile::tempdir().unwrap();
        fs::create_dir_all(traversal.path().join(".git/objects")).unwrap();
        fs::write(
            traversal.path().join(".git/HEAD"),
            "ref: refs/../../escape\n",
        )
        .unwrap();
        assert!(!local_git_worktree(traversal.path()));

        let corrupt = tempfile::tempdir().unwrap();
        fs::create_dir_all(corrupt.path().join(".git/objects")).unwrap();
        fs::write(
            corrupt.path().join(".git/HEAD"),
            "0123456789abcdef0123456789abcdef01234567\n",
        )
        .unwrap();
        fs::write(
            corrupt.path().join(".git/index"),
            b"DIRC\x00\x00\x00\x02\x00\x00\x00\x01truncated",
        )
        .unwrap();
        let corrupt_capture = WorkspaceAssetBlock::collect(
            corrupt.path(),
            "corrupt",
            &linked_spec,
            &ScanLimits::default(),
        )
        .unwrap();
        assert!(!corrupt_capture.complete);
        let cgit = corrupt_capture.git.as_ref().unwrap();
        assert!(cgit.index_present && !cgit.index_readable);
        assert_eq!(cgit.wip_state, GitWipState::Unknown);
        assert!(!cgit.complete_git_checkpoint);
    }
}
