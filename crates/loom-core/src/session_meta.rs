use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::uhl::format_utc_millis;

const MAX_PREVIEW_BYTES: u64 = 256 * 1024;
const MAX_PREVIEW_LINES: usize = 160;
const MAX_TITLE_CHARS: usize = 88;
const MAX_GIT_CONFIG_BYTES: u64 = 64 * 1024;
const MAX_GIT_PARENT_LEVELS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFileMeta {
    pub session_id: String,
    pub title: String,
    pub workspace_id: String,
    pub workspace_name: String,
    pub workspace_path: Option<String>,
    #[serde(default)]
    pub repo_fingerprint: Option<String>,
    pub is_standalone: bool,
    pub turn_count: usize,
    pub updated_at: String,
    pub highlights: Vec<String>,
}

fn strip_default_port(host_port: &str) -> &str {
    if host_port.starts_with('[') {
        return host_port;
    }
    if let Some((host, port)) = host_port.rsplit_once(':')
        && matches!(port, "22" | "80" | "443")
    {
        return host;
    }
    host_port
}

fn normalize_git_path(raw_path: &str) -> Option<String> {
    let mut cleaned = raw_path.replace('\\', "/");
    cleaned = cleaned.trim_matches('/').to_string();
    let lower = cleaned.to_ascii_lowercase();
    if lower.ends_with(".git") {
        cleaned.truncate(cleaned.len() - 4);
    }
    let normalized = cleaned.trim_matches('/').to_ascii_lowercase();
    if normalized.is_empty()
        || normalized.contains("..")
        || normalized.contains('@')
        || normalized.chars().any(char::is_whitespace)
    {
        return None;
    }
    Some(normalized)
}

fn normalize_git_remote_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return None;
    }
    let no_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed).trim();
    if no_query.is_empty() {
        return None;
    }

    let (host_raw, path_raw) = if let Some((_scheme, rest)) = no_query.split_once("://") {
        let (authority, path_part) = rest.split_once('/')?;
        let host_port = authority
            .rsplit_once('@')
            .map(|(_, h)| h)
            .unwrap_or(authority);
        (strip_default_port(host_port), path_part)
    } else if let Some((left, path_part)) = no_query.split_once(':') {
        if (left.len() == 1 && left.as_bytes()[0].is_ascii_alphabetic())
            || left.contains('/')
            || left.contains('\\')
        {
            return None;
        }
        let host = left.rsplit_once('@').map(|(_, h)| h).unwrap_or(left);
        (host, path_part)
    } else {
        return None;
    };

    let host = host_raw.trim().to_ascii_lowercase();
    if host.is_empty() || host.contains('@') || host.chars().any(char::is_whitespace) {
        return None;
    }
    let repo_path = normalize_git_path(path_raw)?;
    Some(format!("{host}/{repo_path}"))
}

fn parse_git_config_origin_fingerprint(config_path: &Path) -> Option<String> {
    let file = File::open(config_path).ok()?;
    let mut content = String::new();
    file.take(MAX_GIT_CONFIG_BYTES)
        .read_to_string(&mut content)
        .ok()?;
    let mut in_origin = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let inner = trimmed[1..trimmed.len() - 1].trim();
            let mut parts = inner.splitn(2, char::is_whitespace);
            let section = parts.next().unwrap_or("");
            let subsection = parts.next().map(str::trim).unwrap_or("");
            in_origin = section.eq_ignore_ascii_case("remote") && subsection == "\"origin\"";
            continue;
        }
        if in_origin
            && let Some((key, val)) = trimmed.split_once('=')
            && key.trim().eq_ignore_ascii_case("url")
        {
            return normalize_git_remote_url(val);
        }
    }
    None
}

pub fn detect_git_origin_fingerprint(dir: &Path) -> Option<String> {
    let mut current = Some(dir);
    for _ in 0..=MAX_GIT_PARENT_LEVELS {
        let Some(candidate) = current else {
            break;
        };
        let git_dir = candidate.join(".git");
        if let Ok(git_meta) = fs::symlink_metadata(&git_dir)
            && !git_meta.is_symlink()
            && git_meta.is_dir()
        {
            let config_path = git_dir.join("config");
            if let Ok(cfg_meta) = fs::symlink_metadata(&config_path)
                && cfg_meta.is_file()
                && !cfg_meta.is_symlink()
                && let Some(fp) = parse_git_config_origin_fingerprint(&config_path)
            {
                return Some(fp);
            }
        }
        current = candidate.parent();
    }
    None
}

pub fn sanitize_workspace_slug(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "default-workspace".to_string();
    }
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch == '.' || ch == ' ')
            && !out.is_empty()
            && !prev_dash
        {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 60 {
            break;
        }
    }
    let cleaned = out.trim_matches('-').to_string();
    if cleaned.is_empty() {
        let digest = crate::store::sha256_prefixed(trimmed.as_bytes());
        format!("ws-{}", &digest[7..17])
    } else if !cleaned.as_bytes()[0].is_ascii_alphanumeric() {
        format!("ws-{cleaned}")
    } else {
        cleaned
    }
}

pub fn workspace_name_from_path(raw_path: &str) -> Option<(String, String)> {
    let trimmed = raw_path.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed
        .rsplit(['/', '\\'])
        .find(|seg| !seg.trim().is_empty())?
        .trim();
    if base.is_empty() || base.ends_with(':') {
        return None;
    }
    let slug = sanitize_workspace_slug(base);
    Some((slug, base.to_string()))
}

fn clean_snippet(raw: &str) -> Option<String> {
    let mut text = raw.trim();
    if text.is_empty() {
        return None;
    }
    if text.starts_with("[compaction-summary]")
        || text.starts_with("[python-state")
        || text.starts_with("[harness-digest]")
        || text.starts_with("[auto-refinement]")
        || text.starts_with("[bash-done")
        || text.starts_with("<system")
        || text.starts_with("<environment_context")
    {
        return None;
    }
    if let Some(rest) = text.strip_prefix("<USER_REQUEST>") {
        text = rest.trim();
    }
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| {
            !l.is_empty() && !l.starts_with("```") && !l.starts_with('<') && !l.starts_with('[')
        })
        .unwrap_or(text);
    let compact: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return None;
    }
    let truncated: String = compact.chars().take(MAX_TITLE_CHARS).collect();
    if compact.chars().count() > MAX_TITLE_CHARS {
        Some(format!("{truncated}..."))
    } else {
        Some(truncated)
    }
}

fn extract_text_from_value(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => clean_snippet(s),
        Value::Array(items) => {
            for item in items {
                if let Some(obj) = item.as_object() {
                    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("");
                    if matches!(kind, "" | "text" | "input_text" | "output_text")
                        && let Some(t) = obj
                            .get("text")
                            .or_else(|| obj.get("content"))
                            .and_then(Value::as_str)
                            .and_then(clean_snippet)
                    {
                        return Some(t);
                    }
                } else if let Some(s) = item.as_str().and_then(clean_snippet) {
                    return Some(s);
                }
            }
            None
        }
        Value::Object(map) => {
            for key in ["text", "content", "summary", "prompt", "title", "message"] {
                if let Some(inner) = map.get(key)
                    && let Some(found) = extract_text_from_value(inner)
                {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn extract_str_by_keys<'a>(
    obj: &'a serde_json::Map<String, Value>,
    keys: &[&str],
) -> Option<&'a str> {
    for key in keys {
        if let Some(s) = obj.get(*key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

fn extract_cwd_from_json(val: &Value) -> Option<String> {
    let obj = val.as_object()?;
    let keys = [
        "cwd",
        "workspace",
        "workspacePath",
        "workspace_path",
        "projectPath",
        "project_path",
        "working_dir",
        "workdir",
    ];
    if let Some(found) = extract_str_by_keys(obj, &keys) {
        return Some(found.to_string());
    }
    for nested_key in ["payload", "meta", "session", "context", "metadata"] {
        if let Some(nested) = obj.get(nested_key).and_then(Value::as_object)
            && let Some(found) = extract_str_by_keys(nested, &keys)
        {
            return Some(found.to_string());
        }
    }
    None
}

fn extract_role_and_text(val: &Value) -> (Option<String>, Option<String>) {
    let Some(obj) = val.as_object() else {
        return (None, None);
    };
    let direct_role =
        extract_str_by_keys(obj, &["role", "sender", "author"]).map(str::to_ascii_lowercase);
    if let Some(role) = direct_role {
        let text = obj
            .get("text")
            .or_else(|| obj.get("content"))
            .or_else(|| obj.get("message"))
            .and_then(extract_text_from_value);
        return (Some(role), text);
    }
    for container in ["message", "payload", "data", "item"] {
        if let Some(inner) = obj.get(container).and_then(Value::as_object)
            && let Some(role) = extract_str_by_keys(inner, &["role", "sender", "author"])
                .map(str::to_ascii_lowercase)
        {
            let text = inner
                .get("content")
                .or_else(|| inner.get("text"))
                .and_then(extract_text_from_value);
            return (Some(role), text);
        }
    }
    if let Some(prompt) = obj.get("prompt").and_then(extract_text_from_value) {
        return (Some("user".to_string()), Some(prompt));
    }
    (None, None)
}

fn has_conversation_signal(val: &Value) -> bool {
    let Some(obj) = val.as_object() else {
        return false;
    };
    if obj.contains_key("role")
        || obj.contains_key("session_id")
        || obj.contains_key("sessionId")
        || obj.contains_key("conversation_id")
        || obj.contains_key("thread_id")
        || obj.contains_key("prompt")
    {
        return true;
    }
    if let Some(kind) = obj.get("type").and_then(Value::as_str) {
        let lower = kind.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "session"
                | "session_meta"
                | "message"
                | "user"
                | "assistant"
                | "response_item"
                | "event_msg"
                | "turn"
                | "chat"
                | "conversation"
        ) {
            return true;
        }
    }
    if let Some(inner) = obj.get("message").and_then(Value::as_object)
        && (inner.contains_key("role")
            || inner.contains_key("content")
            || inner.contains_key("text"))
    {
        return true;
    }
    false
}

pub fn inspect_jsonl_session_file(path: &Path) -> Option<SessionFileMeta> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.is_symlink() || meta.len() == 0 {
        return None;
    }
    let file = File::open(path).ok()?;
    let reader = BufReader::new(file.take(MAX_PREVIEW_BYTES));

    let mut parsed_json_lines = 0usize;
    let mut signal_lines = 0usize;
    let mut session_id: Option<String> = None;
    let mut explicit_title: Option<String> = None;
    let mut first_user_text: Option<String> = None;
    let mut first_any_text: Option<String> = None;
    let mut workspace_path: Option<String> = None;
    let mut latest_ts: Option<String> = None;
    let mut turn_count = 0usize;
    let mut highlights: Vec<String> = Vec::new();

    for line_res in reader.lines().take(MAX_PREVIEW_LINES) {
        let Ok(line) = line_res else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        parsed_json_lines += 1;
        if has_conversation_signal(&val) {
            signal_lines += 1;
        }

        if let Some(obj) = val.as_object() {
            if session_id.is_none() {
                if let Some(sid) = extract_str_by_keys(
                    obj,
                    &["sessionId", "session_id", "conversation_id", "thread_id"],
                ) {
                    session_id = Some(sid.to_string());
                } else if obj
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|t| matches!(t, "session" | "session_meta"))
                {
                    if let Some(sid) = extract_str_by_keys(obj, &["id"]) {
                        session_id = Some(sid.to_string());
                    } else if let Some(payload) = obj.get("payload").and_then(Value::as_object)
                        && let Some(sid) = extract_str_by_keys(payload, &["id", "session_id"])
                    {
                        session_id = Some(sid.to_string());
                    }
                }
            }
            if explicit_title.is_none()
                && let Some(title) = extract_str_by_keys(obj, &["title", "sessionTitle", "name"])
                    .and_then(clean_snippet)
            {
                explicit_title = Some(title);
            }
            if workspace_path.is_none() {
                workspace_path = extract_cwd_from_json(&val);
            }
            if let Some(ts) = extract_str_by_keys(
                obj,
                &["timestamp", "observed_at", "created_at", "updated_at"],
            ) && DateTime::parse_from_rfc3339(ts).is_ok()
            {
                latest_ts = Some(ts.to_string());
            }
        }

        let (role, text) = extract_role_and_text(&val);
        if let Some(ref r) = role
            && matches!(r.as_str(), "user" | "human" | "assistant" | "model")
        {
            turn_count += 1;
        }
        if let Some(snippet) = text {
            if first_any_text.is_none() {
                first_any_text = Some(snippet.clone());
            }
            if role
                .as_deref()
                .is_some_and(|r| matches!(r, "user" | "human"))
                && first_user_text.is_none()
            {
                first_user_text = Some(snippet.clone());
            }
            if highlights.len() < 5 {
                let prefix = role.as_deref().unwrap_or("msg");
                highlights.push(format!("[{prefix}] {snippet}"));
            }
        }
    }

    if parsed_json_lines == 0 || signal_lines == 0 {
        return None;
    }

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("session")
        .to_string();
    let final_session_id = session_id.unwrap_or_else(|| stem.clone());
    let final_title = explicit_title
        .or(first_user_text)
        .or(first_any_text)
        .unwrap_or(stem);

    let repo_fingerprint = workspace_path
        .as_deref()
        .map(Path::new)
        .filter(|p| p.is_dir())
        .and_then(detect_git_origin_fingerprint);

    let (mut workspace_id, mut workspace_name, mut is_standalone) =
        match workspace_path.as_deref().and_then(workspace_name_from_path) {
            Some((slug, name)) => (slug, name, false),
            None => ("default-workspace".to_string(), String::new(), true),
        };

    if let Some(ref fp) = repo_fingerprint
        && let Some(repo_seg) = fp.rsplit('/').find(|seg| !seg.is_empty())
    {
        workspace_id = sanitize_workspace_slug(repo_seg);
        if workspace_name.is_empty() {
            workspace_name = repo_seg.to_string();
        }
        is_standalone = false;
    }

    let updated_at = latest_ts.unwrap_or_else(|| {
        meta.modified()
            .ok()
            .map(DateTime::<Utc>::from)
            .map(format_utc_millis)
            .unwrap_or_else(|| format_utc_millis(Utc::now()))
    });

    Some(SessionFileMeta {
        session_id: final_session_id,
        title: final_title,
        workspace_id,
        workspace_name,
        workspace_path,
        repo_fingerprint,
        is_standalone,
        turn_count: turn_count.max(1),
        updated_at,
        highlights,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_workspace_title_and_standalone_from_heterogeneous_jsonl() {
        let dir = tempfile::tempdir().unwrap();
        let ws_file = dir.path().join("sess-ws.jsonl");
        fs::write(
            &ws_file,
            concat!(
                "{\"type\":\"session\",\"id\":\"s-alpha\",\"cwd\":\"/Users/alice/projects/AgentLoom\",\"timestamp\":\"2026-12-01T10:00:00.000Z\"}\n",
                "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"Fix Windows path scanning bug\"}]}}\n",
                "{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"Done.\"}]}}\n"
            ),
        )
        .unwrap();

        let meta = inspect_jsonl_session_file(&ws_file).unwrap();
        assert_eq!(meta.session_id, "s-alpha");
        assert_eq!(meta.workspace_id, "agentloom");
        assert_eq!(meta.workspace_name, "AgentLoom");
        assert!(!meta.is_standalone);
        assert_eq!(meta.title, "Fix Windows path scanning bug");
        assert_eq!(meta.turn_count, 2);

        let solo_file = dir.path().join("solo.jsonl");
        fs::write(
            &solo_file,
            "{\"session_id\":\"s-solo\",\"role\":\"user\",\"text\":\"Quick network check\"}\n",
        )
        .unwrap();
        let solo = inspect_jsonl_session_file(&solo_file).unwrap();
        assert_eq!(solo.session_id, "s-solo");
        assert!(solo.is_standalone);
        assert_eq!(solo.workspace_id, "default-workspace");
        assert_eq!(solo.title, "Quick network check");
    }

    #[test]
    fn git_origin_fingerprint_matches_across_different_folder_names_and_strips_credentials() {
        let tmp = tempfile::tempdir().unwrap();
        let dir_mac = tmp.path().join("alpha-repo-local");
        let dir_win = tmp.path().join("AlphaApp-Dev");
        fs::create_dir_all(dir_mac.join(".git")).unwrap();
        fs::create_dir_all(dir_win.join(".git")).unwrap();
        let nested_sub = dir_mac.join("crates/core");
        fs::create_dir_all(&nested_sub).unwrap();

        fs::write(
            dir_mac.join(".git/config"),
            "[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = git@example.org:AliceOrg/AlphaApp.git\n",
        )
        .unwrap();
        fs::write(
            dir_win.join(".git/config"),
            "[remote \"origin\"]\n\turl = https://alice:synthetic_pass_99@example.org/AliceOrg/AlphaApp.git\n",
        )
        .unwrap();

        let fp_nested = detect_git_origin_fingerprint(&nested_sub).unwrap();
        let fp_win = detect_git_origin_fingerprint(&dir_win).unwrap();
        assert_eq!(fp_nested, "example.org/aliceorg/alphaapp");
        assert_eq!(fp_win, fp_nested);
        assert!(!fp_win.contains("synthetic_pass_99"));
        assert!(!fp_win.contains("alice:"));

        let sess_mac = tmp.path().join("mac.jsonl");
        let sess_win = tmp.path().join("win.jsonl");
        let mac_cwd = serde_json::to_string(&dir_mac.to_string_lossy().to_string()).unwrap();
        let win_cwd = serde_json::to_string(&dir_win.to_string_lossy().to_string()).unwrap();
        fs::write(
            &sess_mac,
            format!(
                "{{\"type\":\"session\",\"id\":\"s-1\",\"cwd\":{mac_cwd}}}\n{{\"role\":\"user\",\"text\":\"Sync from first folder\"}}\n"
            ),
        )
        .unwrap();
        fs::write(
            &sess_win,
            format!(
                "{{\"type\":\"session\",\"id\":\"s-2\",\"cwd\":{win_cwd}}}\n{{\"role\":\"user\",\"text\":\"Sync from second folder\"}}\n"
            ),
        )
        .unwrap();

        let meta_mac = inspect_jsonl_session_file(&sess_mac).unwrap();
        let meta_win = inspect_jsonl_session_file(&sess_win).unwrap();
        assert_eq!(
            meta_mac.repo_fingerprint.as_deref(),
            Some("example.org/aliceorg/alphaapp")
        );
        assert_eq!(meta_mac.repo_fingerprint, meta_win.repo_fingerprint);
        assert_eq!(meta_mac.workspace_id, "alphaapp");
        assert_eq!(meta_mac.workspace_id, meta_win.workspace_id);
        assert!(!meta_mac.is_standalone);
        assert!(!meta_win.is_standalone);
    }
}
