use crate::{Issue, IssueCode, Severity, Status, is_slug};
use thiserror::Error;

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("{message}")]
pub struct AdapterError {
    pub code: IssueCode,
    message: &'static str,
}

impl AdapterError {
    pub const fn new(code: IssueCode, message: &'static str) -> Self {
        Self { code, message }
    }

    pub const fn bad_input(message: &'static str) -> Self {
        Self::new(IssueCode::BadInput, message)
    }

    pub const fn schema(message: &'static str) -> Self {
        Self::new(IssueCode::Schema, message)
    }

    pub const fn denied(message: &'static str) -> Self {
        Self::new(IssueCode::Denied, message)
    }

    pub const fn path(message: &'static str) -> Self {
        Self::new(IssueCode::Path, message)
    }

    pub const fn limit(message: &'static str) -> Self {
        Self::new(IssueCode::Limit, message)
    }

    pub const fn unavailable(message: &'static str) -> Self {
        Self::new(IssueCode::Unavailable, message)
    }

    pub fn issue(&self) -> Issue {
        self.source_issue(None)
    }

    pub fn source_issue(&self, source_id: Option<&str>) -> Issue {
        Issue {
            code: self.code,
            severity: Severity::Error,
            message: self.message.to_owned(),
            pointer: None,
            source_id: source_id.filter(|value| is_slug(value)).map(str::to_owned),
        }
    }

    pub fn status(&self) -> Status {
        self.code.default_status()
    }
}
