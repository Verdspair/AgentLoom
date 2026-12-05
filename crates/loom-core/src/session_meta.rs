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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFileMeta {
    pub session_id: String,
    pub title: String,
    pub workspace_id: String,
    pub workspace_name: String,
    pub workspace_path: Option<String>,
    pub is_standalone: bool,
    pub turn_count: usize,
    pub updated_at: String,
    pub highlights: Vec<String>,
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

    let (workspace_id, workspace_name, is_standalone) =
        match workspace_path.as_deref().and_then(workspace_name_from_path) {
            Some((slug, name)) => (slug, name, false),
            None => ("default-workspace".to_string(), String::new(), true),
        };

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
}
