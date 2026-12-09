use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use loom_core::session_meta::{SessionFileMeta, inspect_jsonl_session_file};
use serde::{Deserialize, Serialize};

use crate::state_io::normalize_user_path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredLocalApp {
    pub app_id: String,
    pub display_name: String,
    pub data_dir: String,
    pub workspace_count: usize,
    pub session_count: usize,
    pub standalone_count: usize,
    pub latest_updated_at: String,
    pub sample_workspaces: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewSessionItem {
    pub session_id: String,
    pub title: String,
    pub workspace_id: String,
    pub workspace_name: String,
    pub is_standalone: bool,
    pub turn_count: usize,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewWorkspaceGroup {
    pub workspace_id: String,
    pub workspace_name: String,
    pub workspace_path: Option<String>,
    pub session_count: usize,
    pub latest_updated_at: String,
    pub sessions: Vec<PreviewSessionItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppScopePreview {
    pub data_dir: String,
    pub suggested_adapter_id: String,
    pub suggested_display_name: String,
    pub suggested_yaml: String,
    pub total_sessions: usize,
    pub workspaces: Vec<PreviewWorkspaceGroup>,
    pub standalone_sessions: Vec<PreviewSessionItem>,
    pub denied_categories: Vec<String>,
    pub partial: bool,
}

fn is_sensitive_component(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "credential",
        "auth",
        "token",
        "cookie",
        "secret",
        "password",
        "private_key",
        "apikey",
        "api_key",
        "keychain",
    ]
    .iter()
    .any(|m| lower.contains(m))
        || lower.starts_with(".env")
        || [".key", ".pem", ".p12", ".pfx", ".kdbx"]
            .iter()
            .any(|s| lower.ends_with(s))
        || matches!(
            lower.as_str(),
            ".ssh"
                | ".gnupg"
                | ".netrc"
                | ".npmrc"
                | ".pypirc"
                | ".git-credentials"
                | "id_rsa"
                | "id_ed25519"
        )
}

fn is_sqlite_lock_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with("-wal") || lower.ends_with("-shm") || lower.ends_with("-journal")
}

fn is_noise_directory(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".git"
            | ".hg"
            | ".svn"
            | ".venv"
            | "venv"
            | "kernel-venv"
            | "site-packages"
            | "file-history"
            | "shell-snapshots"
            | "session-artifacts"
            | "session-leases"
            | "rlm-ledger"
            | "daemon-workers"
            | "host-actions"
            | "snapshots"
            | "artifacts"
            | "leases"
            | "ledger"
            | "workers"
            | "ipc"
            | "sites"
            | "entries"
            | "entry"
            | "memories"
            | "memory"
            | "security-resources"
            | "node_modules"
            | "target"
            | "__pycache__"
            | ".cache"
            | "cache"
            | "caches"
            | "gpucache"
            | "code cache"
            | "dawngraphitecache"
            | "dawnwebgpucache"
            | "crashpad"
            | "crash dumps"
            | "logs"
            | "log"
            | "blob_storage"
            | "indexeddb"
            | "local storage"
            | "session storage"
            | "webstorage"
            | "service worker"
            | "shadercache"
            | "temp"
            | "tmp"
            | "bin"
            | "lib"
            | "libexec"
            | "releases"
            | "toolchain"
            | "toolchains"
            | "extensions"
            | "plugins"
            | "models"
            | "blobs"
            | "downloads"
            | "updates"
            | "backups"
            | "telemetry"
            | "metrics"
            | "registry"
            | ".cargo"
            | ".rustup"
            | ".npm"
            | ".pnpm-store"
            | ".yarn"
            | ".nvm"
            | ".pyenv"
            | ".rbenv"
            | ".gradle"
            | ".m2"
            | ".docker"
            | ".kube"
            | ".aws"
            | ".azure"
            | ".gcloud"
            | ".trash"
            | "agentloom"
            | ".agentloom"
            | "agent-loom"
            | "com.agentloom.app"
            | "apple"
            | "microsoft"
            | "google"
            | "mozilla"
            | "mozilla firefox"
            | "firefox"
            | "chromium"
            | "bravesoftware"
            | "edge"
            | "safari"
            | "steam"
            | "epic"
            | "nvidia"
            | "amd"
            | "intel"
            | "adobe"
            | "jetbrains"
            | "zoom"
            | "slack"
            | "discord"
            | "telegram"
            | "wechat"
            | "qq"
            | "spotify"
            | "1password"
            | "bitwarden"
            | "icloud"
            | "cloudkit"
            | "callhistorydb"
            | "addressbook"
            | "mail"
    ) || lower.ends_with("-venv")
        || lower.ends_with("_venv")
        || lower.starts_with("venv.")
        || lower.contains(".backup-")
}

fn dir_priority_rank(name: &str) -> u8 {
    match name {
        "sessions" | "session" | "projects" | "conversations" | "chats" | "chat" | "threads"
        | "transcripts" | "history" | "rollout" | "audit-log" | "audit_log" => 0,
        "agent" | "agents" | "data" | "messages" | "workspaces" | "storage" | "state" => 1,
        _ => 2,
    }
}

fn is_generic_container_name(name: &str) -> bool {
    let lower = name.trim_start_matches('.').to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "sessions"
            | "session"
            | "chats"
            | "chat"
            | "conversations"
            | "history"
            | "threads"
            | "transcripts"
            | "messages"
            | "data"
            | "agent"
            | "agents"
            | "state"
            | "storage"
            | "logs"
            | "local"
            | "share"
            | "config"
            | "roaming"
            | "appdata"
            | "application support"
            | "library"
            | "users"
            | "home"
    )
}

fn meaningful_app_segment(dir: &Path) -> String {
    let mut cur = Some(dir);
    let mut fallback = String::new();
    let mut hops = 0usize;
    while let Some(path) = cur {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            let trimmed = name.trim_start_matches('.');
            if fallback.is_empty() && !trimmed.is_empty() {
                fallback = trimmed.to_string();
            }
            if !trimmed.is_empty() && !is_generic_container_name(name) {
                return trimmed.to_string();
            }
        }
        cur = path.parent();
        hops += 1;
        if hops >= 5 {
            break;
        }
    }
    if fallback.is_empty() {
        "custom-tool".to_string()
    } else {
        fallback
    }
}

pub fn derive_adapter_slug(dir: &Path) -> String {
    let raw_owned = meaningful_app_segment(dir);
    let raw = raw_owned.as_str();
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            out.push(lower);
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() || !trimmed.as_bytes()[0].is_ascii_lowercase() {
        format!(
            "tool-{}",
            if trimmed.is_empty() {
                "custom"
            } else {
                &trimmed
            }
        )
    } else {
        trimmed
    }
}

pub fn derive_friendly_display_name(dir: &Path) -> String {
    let raw_owned = meaningful_app_segment(dir);
    let raw = raw_owned.as_str();
    let words: Vec<String> = raw
        .split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect();
    if words.is_empty() {
        "AI Tool".to_string()
    } else {
        words.join(" ")
    }
}

fn is_candidate_session_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".jsonl") || lower.ends_with(".ndjson")
}

fn collect_sessions_bfs(
    root: &Path,
    max_depth: usize,
    max_entries: usize,
    max_sessions: usize,
    deadline: Instant,
) -> (Vec<(PathBuf, SessionFileMeta)>, BTreeSet<String>, bool) {
    let mut queue: BinaryHeap<Reverse<(u8, usize, PathBuf)>> = BinaryHeap::new();
    queue.push(Reverse((0, 0, root.to_path_buf())));
    let mut found: Vec<(PathBuf, SessionFileMeta)> = Vec::new();
    let mut denied: BTreeSet<String> = BTreeSet::new();
    let mut visited = 0usize;
    let mut partial = false;

    while let Some(Reverse((rank, depth, dir))) = queue.pop() {
        if Instant::now() >= deadline || visited >= max_entries || found.len() >= max_sessions {
            partial = true;
            break;
        }
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        for entry_res in read_dir {
            if Instant::now() >= deadline || visited >= max_entries || found.len() >= max_sessions {
                partial = true;
                break;
            }
            let Ok(entry) = entry_res else {
                continue;
            };
            visited += 1;
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if is_sensitive_component(name) {
                denied.insert("platform_login".to_string());
                continue;
            }
            if is_sqlite_lock_file(name) {
                denied.insert("sqlite_lock".to_string());
                continue;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_symlink() {
                continue;
            }
            if meta.is_dir() {
                if depth < max_depth && !is_noise_directory(name) {
                    let lower_name = name.to_ascii_lowercase();
                    let child_rank = if depth > 0 && rank == 0 {
                        0
                    } else {
                        dir_priority_rank(&lower_name)
                    };
                    queue.push(Reverse((child_rank, depth + 1, path)));
                }
            } else if meta.is_file()
                && is_candidate_session_file(name)
                && let Some(session_meta) = inspect_jsonl_session_file(&path)
            {
                found.push((path, session_meta));
            }
        }
    }
    (found, denied, partial)
}

fn tightest_common_dir(root: &Path, files: &[(PathBuf, SessionFileMeta)]) -> PathBuf {
    let mut common: Option<PathBuf> = None;
    for (file_path, _) in files {
        let Some(parent) = file_path.parent() else {
            continue;
        };
        common = match common {
            None => Some(parent.to_path_buf()),
            Some(prev) => {
                let mut next = PathBuf::new();
                for (a, b) in prev.components().zip(parent.components()) {
                    if a == b {
                        next.push(a.as_os_str());
                    } else {
                        break;
                    }
                }
                Some(next)
            }
        };
    }
    match common {
        Some(dir) if dir.starts_with(root) && dir.is_dir() => dir,
        _ => root.to_path_buf(),
    }
}

fn build_adapter_yaml_for_dir(dir: &Path) -> (String, String, String) {
    let adapter_id = derive_adapter_slug(dir);
    let display_name = derive_friendly_display_name(dir);
    let root_id = format!("data-{adapter_id}");
    let root_id = if root_id.len() > 64 {
        root_id[..64].trim_end_matches('-').to_string()
    } else {
        root_id
    };
    let yaml = format!(
        "version: 1\nkind: Adapter\nid: {adapter_id}\nroots:\n  {root_id}: agentData\nsources:\n  session-log:\n    kind: textLog\n    encoding: utf8-lines\n    rootId: {root_id}\n    glob:\n      - '**'\n      - '*.jsonl'\noptions:\n  retain:\n    rollbackSnapshots: 10\n  handoffEnabled: true\n"
    );
    (adapter_id, display_name, yaml)
}

fn is_sensitive_dir_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(is_sensitive_component)
}

fn canonical_accessible_dir(path: &Path) -> Option<PathBuf> {
    if is_sensitive_dir_path(path) {
        return None;
    }
    let meta = fs::metadata(path).ok()?;
    if !meta.is_dir() {
        return None;
    }
    let canonical = fs::canonicalize(path).ok()?;
    if is_sensitive_dir_path(&canonical) {
        return None;
    }
    Some(canonical)
}

pub fn preview_app_scope(raw_dir: &str) -> Result<AppScopePreview, String> {
    let trimmed = raw_dir.trim();
    if trimmed.is_empty() {
        return Err("directory path cannot be empty".to_string());
    }
    let dir = normalize_user_path(trimmed);
    if is_sensitive_dir_path(&dir) {
        return Err("The selected root is denied by a sensitive-name rule".to_string());
    }
    let meta = fs::metadata(&dir).map_err(|_| "Root is not accessible".to_string())?;
    if !meta.is_dir() {
        return Err("Root is not an ordinary directory".to_string());
    }
    if fs::canonicalize(&dir)
        .ok()
        .is_some_and(|c| is_sensitive_dir_path(&c))
    {
        return Err("The selected root is denied by a sensitive-name rule".to_string());
    }

    let deadline = Instant::now() + Duration::from_millis(3500);
    let (raw_sessions, denied, partial) = collect_sessions_bfs(&dir, 7, 5000, 300, deadline);

    let mut deduped: BTreeMap<String, SessionFileMeta> = BTreeMap::new();
    for (_, sm) in raw_sessions {
        match deduped.get(&sm.session_id) {
            Some(prev) if prev.updated_at >= sm.updated_at => {}
            _ => {
                deduped.insert(sm.session_id.clone(), sm);
            }
        }
    }

    let mut ws_map: BTreeMap<String, PreviewWorkspaceGroup> = BTreeMap::new();
    let mut standalone_sessions: Vec<PreviewSessionItem> = Vec::new();

    for sm in deduped.into_values() {
        let item = PreviewSessionItem {
            session_id: sm.session_id,
            title: sm.title,
            workspace_id: sm.workspace_id.clone(),
            workspace_name: sm.workspace_name.clone(),
            is_standalone: sm.is_standalone,
            turn_count: sm.turn_count,
            updated_at: sm.updated_at.clone(),
        };
        if sm.is_standalone {
            standalone_sessions.push(item);
        } else {
            let group =
                ws_map
                    .entry(sm.workspace_id.clone())
                    .or_insert_with(|| PreviewWorkspaceGroup {
                        workspace_id: sm.workspace_id,
                        workspace_name: if sm.workspace_name.is_empty() {
                            item.workspace_id.clone()
                        } else {
                            sm.workspace_name
                        },
                        workspace_path: sm.workspace_path,
                        session_count: 0,
                        latest_updated_at: sm.updated_at.clone(),
                        sessions: Vec::new(),
                    });
            if sm.updated_at > group.latest_updated_at {
                group.latest_updated_at = sm.updated_at;
            }
            group.sessions.push(item);
        }
    }

    let mut workspaces: Vec<PreviewWorkspaceGroup> = ws_map
        .into_values()
        .map(|mut g| {
            g.sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            g.session_count = g.sessions.len();
            g
        })
        .collect();
    workspaces.sort_by(|a, b| b.latest_updated_at.cmp(&a.latest_updated_at));
    standalone_sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));

    let total_sessions =
        workspaces.iter().map(|w| w.session_count).sum::<usize>() + standalone_sessions.len();
    let (suggested_adapter_id, suggested_display_name, suggested_yaml) =
        build_adapter_yaml_for_dir(&dir);

    Ok(AppScopePreview {
        data_dir: dir.to_string_lossy().to_string(),
        suggested_adapter_id,
        suggested_display_name,
        suggested_yaml,
        total_sessions,
        workspaces,
        standalone_sessions,
        denied_categories: denied.into_iter().collect(),
        partial,
    })
}

fn candidate_user_app_roots_from_base(home: &Path) -> Vec<PathBuf> {
    let mut ordered = Vec::new();
    let mut seen = BTreeSet::new();

    let mut dot_dirs = Vec::new();
    if let Ok(entries) = fs::read_dir(home) {
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if name.starts_with('.')
                && !matches!(name, "." | ".." | ".local" | ".config")
                && !is_sensitive_component(name)
                && !is_noise_directory(name)
            {
                let path = entry.path();
                if let Some(canonical) = canonical_accessible_dir(&path) {
                    dot_dirs.push((path, canonical));
                }
            }
        }
    }
    dot_dirs.sort_by(|a, b| a.0.cmp(&b.0));
    for (p, canonical) in dot_dirs {
        if seen.insert(canonical) {
            ordered.push(p);
        }
    }

    let container_roots = vec![
        home.join(".local").join("share"),
        home.join(".config"),
        #[cfg(target_os = "macos")]
        home.join("Library").join("Application Support"),
        #[cfg(target_os = "windows")]
        home.join("AppData").join("Roaming"),
        #[cfg(target_os = "windows")]
        home.join("AppData").join("Local"),
    ];

    for parent in container_roots {
        let Ok(entries) = fs::read_dir(&parent) else {
            continue;
        };
        let mut tier = Vec::new();
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if is_sensitive_component(name) || is_noise_directory(name) {
                continue;
            }
            let path = entry.path();
            if let Some(canonical) = canonical_accessible_dir(&path) {
                tier.push((path, canonical));
            }
        }
        tier.sort_by(|a, b| a.0.cmp(&b.0));
        for (p, canonical) in tier {
            if seen.insert(canonical) {
                ordered.push(p);
            }
        }
    }

    ordered
}

pub fn discover_local_apps_in_home(home: &Path, max_duration: Duration) -> Vec<DiscoveredLocalApp> {
    let deadline = Instant::now() + max_duration;
    let candidates = candidate_user_app_roots_from_base(home);
    let mut apps = Vec::new();
    let mut seen_dirs = BTreeSet::new();

    for cand in candidates {
        if Instant::now() >= deadline {
            break;
        }
        let per_app_deadline = deadline.min(Instant::now() + Duration::from_millis(450));
        let (files, _denied, _partial) = collect_sessions_bfs(&cand, 5, 1200, 60, per_app_deadline);
        if files.is_empty() {
            continue;
        }
        let tight_dir = tightest_common_dir(&cand, &files);
        let dir_str = tight_dir.to_string_lossy().to_string();
        if !seen_dirs.insert(dir_str.clone()) {
            continue;
        }

        let mut ws_names: BTreeSet<String> = BTreeSet::new();
        let mut session_ids: BTreeSet<String> = BTreeSet::new();
        let mut standalone_ids: BTreeSet<String> = BTreeSet::new();
        let mut latest = String::new();
        for (_, sm) in &files {
            session_ids.insert(sm.session_id.clone());
            if sm.is_standalone {
                standalone_ids.insert(sm.session_id.clone());
            } else if !sm.workspace_name.is_empty() {
                ws_names.insert(sm.workspace_name.clone());
            }
            if sm.updated_at > latest {
                latest = sm.updated_at.clone();
            }
        }

        let app_id = derive_adapter_slug(&cand);
        let display_name = derive_friendly_display_name(&cand);
        apps.push(DiscoveredLocalApp {
            app_id,
            display_name,
            data_dir: dir_str,
            workspace_count: ws_names.len(),
            session_count: session_ids.len(),
            standalone_count: standalone_ids.len(),
            latest_updated_at: latest,
            sample_workspaces: ws_names.into_iter().take(3).collect(),
        });
    }

    apps.sort_by(|a, b| {
        b.latest_updated_at
            .cmp(&a.latest_updated_at)
            .then(b.session_count.cmp(&a.session_count))
    });
    apps
}

pub fn discover_local_apps() -> Vec<DiscoveredLocalApp> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    discover_local_apps_in_home(&home, Duration::from_secs(8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_sessions_despite_large_runtime_directories() {
        let fake_home = tempfile::tempdir().unwrap();
        let agent_dir = fake_home.path().join(".sample-coder").join("agent");
        for name in ["kernel-venv", "session-artifacts"] {
            let runtime_dir = agent_dir.join(name);
            fs::create_dir_all(&runtime_dir).unwrap();
            for index in 0..400 {
                fs::write(runtime_dir.join(format!("dummy-{index}.txt")), "").unwrap();
            }
        }
        let sessions_dir = agent_dir.join("sessions");
        fs::create_dir_all(&sessions_dir).unwrap();
        fs::write(
            sessions_dir.join("chat.jsonl"),
            "{\"session_id\":\"sample-session\",\"role\":\"user\",\"text\":\"Hello\"}\n",
        )
        .unwrap();

        let discovered = discover_local_apps_in_home(fake_home.path(), Duration::from_secs(2));
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].app_id, "sample-coder");
        assert_eq!(discovered[0].session_count, 1);
        assert_eq!(Path::new(&discovered[0].data_dir), sessions_dir);
    }

    #[test]
    fn discovers_generic_app_dirs_and_previews_workspaces_and_standalone() {
        let fake_home = tempfile::tempdir().unwrap();
        let app_dir = fake_home.path().join(".sample-coder").join("sessions");
        fs::create_dir_all(&app_dir).unwrap();
        fs::write(
            app_dir.join("s1.jsonl"),
            concat!(
                "{\"type\":\"session\",\"id\":\"sess-1\",\"cwd\":\"/Users/alice/work/AlphaProj\",\"timestamp\":\"2026-12-05T10:00:00.000Z\"}\n",
                "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":\"Build login flow\"}}\n"
            ),
        )
        .unwrap();
        fs::write(
            app_dir.join("s2.jsonl"),
            "{\"session_id\":\"sess-2\",\"role\":\"user\",\"text\":\"Quick DNS lookup\",\"timestamp\":\"2026-12-05T11:00:00.000Z\"}\n",
        )
        .unwrap();

        let ssh_dir = fake_home.path().join(".ssh");
        fs::create_dir_all(&ssh_dir).unwrap();
        fs::write(
            ssh_dir.join("ignored.jsonl"),
            "{\"role\":\"user\",\"text\":\"secret\"}\n",
        )
        .unwrap();

        let discovered = discover_local_apps_in_home(fake_home.path(), Duration::from_secs(2));
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].app_id, "sample-coder");
        assert_eq!(discovered[0].display_name, "Sample Coder");
        assert_eq!(discovered[0].workspace_count, 1);
        assert_eq!(discovered[0].session_count, 2);
        assert_eq!(discovered[0].standalone_count, 1);

        let preview = preview_app_scope(&discovered[0].data_dir).unwrap();
        assert_eq!(preview.suggested_adapter_id, "sample-coder");
        assert_eq!(preview.suggested_display_name, "Sample Coder");
        assert_eq!(preview.total_sessions, 2);
        assert_eq!(preview.workspaces.len(), 1);
        assert_eq!(preview.workspaces[0].workspace_name, "AlphaProj");
        assert_eq!(preview.standalone_sessions.len(), 1);
        assert_eq!(preview.standalone_sessions[0].title, "Quick DNS lookup");
    }

    #[test]
    fn discovers_messages_dir_and_prioritizes_nested_sessions_over_unknown_dirs() {
        let fake_home = tempfile::tempdir().unwrap();
        let app_root = fake_home.path().join(".sample-agent");
        let unknown_dir = app_root.join("aaa-custom-runtime");
        fs::create_dir_all(&unknown_dir).unwrap();
        for index in 0..1400 {
            fs::write(unknown_dir.join(format!("blob-{index}.txt")), "").unwrap();
        }
        let nested_sessions = app_root.join("agent").join("sessions").join("2026");
        fs::create_dir_all(&nested_sessions).unwrap();
        fs::write(
            nested_sessions.join("nested.jsonl"),
            "{\"session_id\":\"nested-1\",\"role\":\"user\",\"text\":\"Nested session\"}\n",
        )
        .unwrap();

        let msg_app = fake_home.path().join(".msg-agent").join("messages");
        fs::create_dir_all(&msg_app).unwrap();
        fs::write(
            msg_app.join("m1.jsonl"),
            "{\"session_id\":\"msg-1\",\"role\":\"user\",\"text\":\"Message log\"}\n",
        )
        .unwrap();

        let discovered = discover_local_apps_in_home(fake_home.path(), Duration::from_secs(2));
        let ids: BTreeSet<&str> = discovered.iter().map(|a| a.app_id.as_str()).collect();
        assert!(ids.contains("sample-agent"));
        assert!(ids.contains("msg-agent"));
        let msg_entry = discovered.iter().find(|a| a.app_id == "msg-agent").unwrap();
        assert_eq!(Path::new(&msg_entry.data_dir), msg_app);
        assert_eq!(msg_entry.session_count, 1);
    }

    #[cfg(unix)]
    #[test]
    fn discovers_and_previews_top_level_symlinked_app_root_without_duplicates() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_home = tmp.path().join("home");
        let relocated = tmp.path().join("external-drive").join("tool-data");
        let sessions = relocated.join("agent").join("sessions");
        fs::create_dir_all(&fake_home).unwrap();
        fs::create_dir_all(&sessions).unwrap();
        fs::write(
            sessions.join("s1.jsonl"),
            "{\"type\":\"session\",\"id\":\"sess-link\",\"cwd\":\"/Users/alice/work/LinkedProj\",\"timestamp\":\"2026-12-08T10:00:00.000Z\"}\n{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":\"Verify symlinked root\"}}\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(&relocated, fake_home.join(".linked-tool")).unwrap();

        let discovered = discover_local_apps_in_home(&fake_home, Duration::from_secs(2));
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].app_id, "linked-tool");
        assert_eq!(discovered[0].session_count, 1);

        let preview = preview_app_scope(fake_home.join(".linked-tool").to_str().unwrap()).unwrap();
        assert_eq!(preview.total_sessions, 1);
        assert_eq!(preview.workspaces[0].workspace_name, "LinkedProj");
    }
}
