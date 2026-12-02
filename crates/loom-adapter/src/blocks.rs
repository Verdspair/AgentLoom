pub(crate) mod assets;
mod graph;
pub(crate) mod sqlite;
mod text;

pub use assets::*;
pub use graph::*;
pub use sqlite::{SqliteReadMode, SqliteSliceBlock};
pub use text::*;

use crate::{AdapterError, Issue, digest_json, is_slug};
use serde::Serialize;

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LogicalFields {
    pub(crate) id: Option<String>,
    pub(crate) session_id: String,
    pub(crate) role: Option<String>,
    pub(crate) text: String,
    pub(crate) timestamp: Option<String>,
    pub(crate) parent_session_id: Option<String>,
    pub(crate) task_id: Option<String>,
    pub(crate) artifact_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogicalRecord {
    pub record_id: String,
    pub source_id: String,
    pub session_id: String,
    pub role: Option<String>,
    pub text: String,
    pub timestamp: Option<String>,
    pub parent_session_id: Option<String>,
    pub task_id: Option<String>,
    pub artifact_id: Option<String>,
    pub content_digest: String,
}

#[derive(Clone, Debug)]
pub struct CaptureResult {
    pub records: Vec<LogicalRecord>,
    pub fingerprint: String,
    pub issues: Vec<Issue>,
    pub complete: bool,
}

fn build_record(
    source_id: &str,
    fields: LogicalFields,
    identity: &impl Serialize,
) -> Result<LogicalRecord, AdapterError> {
    if !is_slug(source_id) {
        return Err(AdapterError::bad_input("Source identifier is invalid"));
    }
    if fields.session_id.is_empty()
        || [
            &fields.id,
            &fields.parent_session_id,
            &fields.task_id,
            &fields.artifact_id,
        ]
        .into_iter()
        .any(|value| value.as_ref().is_some_and(String::is_empty))
    {
        return Err(AdapterError::schema("Record identifiers must not be empty"));
    }
    if let Some(role) = fields.role.as_deref()
        && !matches!(role, "user" | "assistant" | "tool" | "system" | "unknown")
    {
        return Err(AdapterError::schema("Record role is unsupported"));
    }
    if let Some(timestamp) = fields.timestamp.as_deref()
        && chrono::DateTime::parse_from_rfc3339(timestamp).is_err()
    {
        return Err(AdapterError::schema("Record timestamp is not RFC 3339"));
    }
    let content_digest = digest_json(&fields)?;
    let record_id = if let Some(native_id) = &fields.id {
        digest_json(&(source_id, "native", native_id))?
    } else {
        digest_json(&(source_id, "derived", identity))?
    };
    Ok(LogicalRecord {
        record_id,
        source_id: source_id.to_owned(),
        session_id: fields.session_id,
        role: fields.role,
        text: fields.text,
        timestamp: fields.timestamp,
        parent_session_id: fields.parent_session_id,
        task_id: fields.task_id,
        artifact_id: fields.artifact_id,
        content_digest,
    })
}
