use crate::scan::strict_json;
use crate::{
    AdapterError, MAX_YAML_BYTES, SCHEMA_DIALECT, SCHEMA_VERSION, adapter_schema_digest,
    adapter_schema_json, is_digest, is_slug,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::fmt;
use uuid::Uuid;

pub const API_VERSION: u32 = 1;
pub const MAX_STDIN_REQUEST_BYTES: usize = 512 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_ISSUES: usize = 256;
pub const MAX_FINDINGS: usize = 64;
pub const MAX_CHECKS: usize = 64;
pub const MAX_SIGNALS: usize = 32;
pub const MAX_CAPABILITIES: usize = 32;
pub const MAX_SAFE_SELECTORS: usize = 32;
pub const MAX_CHANGES: usize = 256;
pub const MAX_PROVENANCE: usize = 256;
pub const MAX_OPAQUE_ID_LEN: usize = 128;
pub const MAX_POINTER_LEN: usize = 512;
pub const MAX_APPROVAL_TOKEN_LEN: usize = 512;
const MAX_JSON_DEPTH: usize = 32;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Operation {
    Inspect,
    Schema,
    Validate,
    DryRun,
    Apply,
    Propose,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Invalid,
    Blocked,
    Unavailable,
}

impl Status {
    pub const fn exit_code(self) -> i32 {
        match self {
            Self::Ok => 0,
            Self::Invalid => 2,
            Self::Blocked => 3,
            Self::Unavailable => 4,
        }
    }

    pub const fn is_ok(self) -> bool {
        matches!(self, Self::Ok)
    }

    pub const fn is_error(self) -> bool {
        !self.is_ok()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IssueCode {
    BadInput,
    UnsupportedVersion,
    UnsupportedFormat,
    Schema,
    Scope,
    Path,
    Denied,
    Sensitive,
    FingerprintChanged,
    BaseChanged,
    PlanStale,
    ApprovalRequired,
    Conflict,
    Limit,
    Busy,
    Unavailable,
}

impl IssueCode {
    pub const fn default_status(self) -> Status {
        match self {
            Self::BadInput
            | Self::UnsupportedVersion
            | Self::UnsupportedFormat
            | Self::Schema
            | Self::Scope => Status::Invalid,
            Self::Limit | Self::Busy | Self::Unavailable => Status::Unavailable,
            Self::Path
            | Self::Denied
            | Self::Sensitive
            | Self::FingerprintChanged
            | Self::BaseChanged
            | Self::PlanStale
            | Self::ApprovalRequired
            | Self::Conflict => Status::Blocked,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Issue {
    pub code: IssueCode,
    pub severity: Severity,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
}

impl Issue {
    pub fn info(code: IssueCode, message: impl Into<String>) -> Self {
        Self {
            code,
            severity: Severity::Info,
            message: message.into(),
            pointer: None,
            source_id: None,
        }
    }

    pub fn warning(code: IssueCode, message: impl Into<String>) -> Self {
        Self {
            code,
            severity: Severity::Warning,
            message: message.into(),
            pointer: None,
            source_id: None,
        }
    }

    pub fn error(code: IssueCode, message: impl Into<String>) -> Self {
        Self {
            code,
            severity: Severity::Error,
            message: message.into(),
            pointer: None,
            source_id: None,
        }
    }

    pub fn with_pointer(mut self, pointer: impl Into<String>) -> Self {
        let candidate = pointer.into();
        if is_safe_pointer(&candidate) {
            self.pointer = Some(candidate);
        }
        self
    }

    pub fn with_source_id(mut self, source_id: impl Into<String>) -> Self {
        let candidate = source_id.into();
        if is_slug(&candidate) {
            self.source_id = Some(candidate);
        }
        self
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Envelope<T> {
    pub api_version: u32,
    pub operation: Operation,
    pub request_id: String,
    pub status: Status,
    pub result: Option<T>,
    pub issues: Vec<Issue>,
}

impl<T> Envelope<T> {
    pub fn new(
        operation: Operation,
        status: Status,
        result: Option<T>,
        issues: Vec<Issue>,
    ) -> Self {
        let request_id = format!("req-{}", Uuid::new_v4().simple());
        Self::with_request_id(request_id, operation, status, result, issues)
    }

    pub fn with_request_id(
        request_id: impl Into<String>,
        operation: Operation,
        status: Status,
        result: Option<T>,
        issues: Vec<Issue>,
    ) -> Self {
        let request_id = request_id.into();
        let request_id = if is_opaque_id(&request_id) {
            request_id
        } else {
            format!("req-{}", Uuid::new_v4().simple())
        };
        Self {
            api_version: API_VERSION,
            operation,
            request_id,
            status,
            result,
            issues: bound_issues(issues),
        }
    }

    pub fn ok(operation: Operation, result: T) -> Self {
        Self::new(operation, Status::Ok, Some(result), Vec::new())
    }

    pub fn error(operation: Operation, status: Status, issues: Vec<Issue>) -> Self {
        Self::new(operation, status, None, issues)
    }

    pub fn exit_code(&self) -> i32 {
        self.status.exit_code()
    }
}

impl<T: Serialize> Envelope<T> {
    pub fn to_json_line(&self) -> Result<String, AdapterError> {
        let encoded = serde_json::to_string(self)
            .map_err(|_| AdapterError::unavailable("Response could not be encoded"))?;
        if encoded.len() > MAX_RESPONSE_BYTES {
            return Err(AdapterError::limit(
                "Response exceeds the protocol byte limit",
            ));
        }
        if encoded.contains('\n') || encoded.contains('\r') {
            return Err(AdapterError::unavailable(
                "Encoded response is not single-line JSON",
            ));
        }
        Ok(encoded)
    }

    pub fn to_bounded_json_line(&self) -> String {
        match self.to_json_line() {
            Ok(line) => line,
            Err(_) => {
                let request_id = if is_opaque_id(&self.request_id) {
                    self.request_id.clone()
                } else {
                    format!("req-{}", Uuid::new_v4().simple())
                };
                let fallback: Envelope<Value> = Envelope::with_request_id(
                    request_id,
                    self.operation,
                    Status::Unavailable,
                    None,
                    vec![Issue::error(
                        IssueCode::Limit,
                        "Response exceeded the maximum protocol payload size",
                    )],
                );
                serde_json::to_string(&fallback).expect("bounded fallback envelope serialization")
            }
        }
    }
}

pub fn bound_issues(mut issues: Vec<Issue>) -> Vec<Issue> {
    if issues.len() > MAX_ISSUES {
        issues.truncate(MAX_ISSUES - 1);
        issues.push(Issue::warning(
            IssueCode::Limit,
            "Diagnostic issues exceeded the protocol limit",
        ));
    }
    issues
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scope {
    pub workspace_id: String,
    pub device_id: String,
}

impl Scope {
    pub fn validate(&self) -> Result<(), AdapterError> {
        if !is_slug(&self.workspace_id) || !is_slug(&self.device_id) {
            return Err(AdapterError::new(
                IssueCode::Scope,
                "Scope identifiers must be valid slugs",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Candidate {
    pub api_version: u32,
    pub scope: Scope,
    pub config_yaml: String,
    pub base_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inspection_id: Option<String>,
}

impl fmt::Debug for Candidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Candidate")
            .field("api_version", &self.api_version)
            .field("scope", &self.scope)
            .field("config_yaml", &"[REDACTED]")
            .field("base_revision", &self.base_revision)
            .field("inspection_id", &self.inspection_id)
            .finish()
    }
}

impl Candidate {
    pub fn validate(&self) -> Result<(), AdapterError> {
        validate_api_version(self.api_version)?;
        self.scope.validate()?;
        if self.config_yaml.is_empty() {
            return Err(AdapterError::bad_input("Candidate YAML cannot be empty"));
        }
        if self.config_yaml.starts_with('\u{FEFF}') {
            return Err(AdapterError::bad_input(
                "Candidate YAML must not contain a UTF-8 BOM",
            ));
        }
        if self.config_yaml.len() > MAX_YAML_BYTES {
            return Err(AdapterError::limit("Candidate YAML exceeds the size limit"));
        }
        if let Some(revision) = self.base_revision.as_deref()
            && !is_digest(revision)
        {
            return Err(AdapterError::bad_input("Invalid baseRevision digest"));
        }
        if let Some(inspection_id) = self.inspection_id.as_deref()
            && !is_opaque_id(inspection_id)
        {
            return Err(AdapterError::bad_input("Invalid inspectionId format"));
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApplyRequest {
    pub api_version: u32,
    pub scope: Scope,
    pub plan_id: String,
    pub config_digest: String,
    pub base_revision: Option<String>,
    #[serde(default)]
    pub approval_token: String,
    pub operation_id: String,
}

impl fmt::Debug for ApplyRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApplyRequest")
            .field("api_version", &self.api_version)
            .field("scope", &self.scope)
            .field("plan_id", &self.plan_id)
            .field("config_digest", &self.config_digest)
            .field("base_revision", &self.base_revision)
            .field("approval_token", &"[REDACTED]")
            .field("operation_id", &self.operation_id)
            .finish()
    }
}

impl ApplyRequest {
    pub fn validate(&self) -> Result<(), AdapterError> {
        validate_api_version(self.api_version)?;
        self.scope.validate()?;
        if !is_opaque_id(&self.plan_id) {
            return Err(AdapterError::bad_input("Invalid planId format"));
        }
        if !is_digest(&self.config_digest) {
            return Err(AdapterError::bad_input("Invalid configDigest format"));
        }
        if let Some(revision) = self.base_revision.as_deref()
            && !is_digest(revision)
        {
            return Err(AdapterError::bad_input("Invalid baseRevision digest"));
        }
        if self.approval_token.len() > MAX_APPROVAL_TOKEN_LEN {
            return Err(AdapterError::limit(
                "Approval token exceeds the protocol limit",
            ));
        }
        if self
            .approval_token
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
        {
            return Err(AdapterError::bad_input("Invalid approvalToken format"));
        }
        if !is_opaque_id(&self.operation_id) {
            return Err(AdapterError::bad_input("Invalid operationId format"));
        }
        Ok(())
    }

    pub fn idempotency_payload(&self) -> Value {
        serde_json::json!({
            "apiVersion": self.api_version,
            "scope": self.scope,
            "planId": self.plan_id,
            "configDigest": self.config_digest,
            "baseRevision": self.base_revision,
            "approvalTokenDigest": crate::digest_bytes(self.approval_token.as_bytes()),
            "operationId": self.operation_id,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProposeRequest {
    pub api_version: u32,
    pub scope: Scope,
    pub plan_id: String,
    pub config_digest: String,
    pub base_revision: Option<String>,
}

impl ProposeRequest {
    pub fn validate(&self) -> Result<(), AdapterError> {
        validate_api_version(self.api_version)?;
        self.scope.validate()?;
        if !is_opaque_id(&self.plan_id) {
            return Err(AdapterError::bad_input("Invalid planId format"));
        }
        if !is_digest(&self.config_digest) {
            return Err(AdapterError::bad_input("Invalid configDigest format"));
        }
        if let Some(revision) = self.base_revision.as_deref()
            && !is_digest(revision)
        {
            return Err(AdapterError::bad_input("Invalid baseRevision digest"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectAgentDirRequest {
    pub api_version: u32,
    pub root_grant: String,
}

impl InspectAgentDirRequest {
    pub fn validate(&self) -> Result<(), AdapterError> {
        validate_api_version(self.api_version)?;
        if self.root_grant.contains(['/', '\\', ':']) {
            return Err(AdapterError::path(
                "rootGrant must be an opaque handle rather than a path",
            ));
        }
        if !is_opaque_id(&self.root_grant) {
            return Err(AdapterError::bad_input("Invalid rootGrant format"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetAdapterSchemaRequest {
    pub api_version: u32,
}

impl GetAdapterSchemaRequest {
    pub fn validate(&self) -> Result<(), AdapterError> {
        validate_api_version(self.api_version)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigLayer {
    Default,
    Global,
    Device,
    Adapter,
    Workspace,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Restriction {
    HardDeny,
    PolicyCap,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(untagged)]
pub enum OptionValue {
    Bool(bool),
    U32(u32),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProvenanceStep {
    pub layer: ConfigLayer,
    pub value: OptionValue,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProvenanceEntry {
    pub pointer: String,
    pub effective: OptionValue,
    pub winner: ConfigLayer,
    pub chain: Vec<ProvenanceStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restriction: Option<Restriction>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Completeness {
    Complete,
    Partial,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FindingKind {
    TextLog,
    SqliteSlice,
    WorkspaceAssets,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Inspect,
    Capture,
    Uhl,
    Stage,
    Native,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalCode {
    CompleteRecords,
    OrdinaryTable,
    SafeColumns,
    LocalWorktree,
    FormatUnknown,
    ReadLimited,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Signal {
    pub code: SignalCode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Finding {
    pub finding_id: String,
    pub kind: FindingKind,
    pub confidence: Confidence,
    pub capabilities: Vec<Capability>,
    pub signals: Vec<Signal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safe_selectors: Option<Vec<String>>,
}

impl Finding {
    pub fn validate(&self) -> Result<(), AdapterError> {
        if !is_opaque_id(&self.finding_id) {
            return Err(AdapterError::bad_input("Invalid findingId format"));
        }
        if self.capabilities.len() > MAX_CAPABILITIES {
            return Err(AdapterError::limit(
                "Finding capabilities exceed the protocol limit",
            ));
        }
        if self.signals.len() > MAX_SIGNALS {
            return Err(AdapterError::limit(
                "Finding signals exceed the protocol limit",
            ));
        }
        if let Some(fingerprint) = self.fingerprint.as_deref()
            && !is_digest(fingerprint)
        {
            return Err(AdapterError::bad_input(
                "Invalid finding fingerprint digest",
            ));
        }
        if let Some(selectors) = self.safe_selectors.as_ref()
            && selectors.len() > MAX_SAFE_SELECTORS
        {
            return Err(AdapterError::limit(
                "Finding safeSelectors exceed the protocol limit",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectResult {
    pub inspection_id: String,
    #[serde(with = "rfc3339_utc")]
    pub expires_at: DateTime<Utc>,
    pub root_labels: Vec<String>,
    pub findings: Vec<Finding>,
    pub denied_categories: Vec<String>,
    pub completeness: Completeness,
}

impl InspectResult {
    pub fn validate(&self) -> Result<(), AdapterError> {
        if !is_opaque_id(&self.inspection_id) {
            return Err(AdapterError::bad_input("Invalid inspectionId format"));
        }
        if !self.root_labels.iter().all(|label| is_slug(label)) {
            return Err(AdapterError::bad_input(
                "All rootLabels must be valid slugs",
            ));
        }
        if self.findings.len() > MAX_FINDINGS {
            return Err(AdapterError::limit("Findings exceed the protocol limit"));
        }
        for finding in &self.findings {
            finding.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchemaResult {
    pub schema_version: u32,
    pub dialect: String,
    pub schema_digest: String,
    pub schema: Value,
}

impl SchemaResult {
    pub fn local_adapter_schema() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            dialect: SCHEMA_DIALECT.to_owned(),
            schema_digest: adapter_schema_digest().to_owned(),
            schema: adapter_schema_json().clone(),
        }
    }

    pub fn validate(&self) -> Result<(), AdapterError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(AdapterError::new(
                IssueCode::UnsupportedVersion,
                "Unsupported schemaVersion",
            ));
        }
        if self.dialect != SCHEMA_DIALECT {
            return Err(AdapterError::schema(
                "Schema dialect does not match Draft 2020-12",
            ));
        }
        if !is_digest(&self.schema_digest) {
            return Err(AdapterError::bad_input("Invalid schemaDigest format"));
        }
        if !self.schema.is_object() {
            return Err(AdapterError::schema("Schema payload must be a JSON object"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ValidateResult {
    pub valid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_digest: Option<String>,
    pub base_revision: Option<String>,
}

impl ValidateResult {
    pub fn validate(&self, status: Status) -> Result<(), AdapterError> {
        if let Some(revision) = self.base_revision.as_deref()
            && !is_digest(revision)
        {
            return Err(AdapterError::bad_input("Invalid baseRevision digest"));
        }
        if let Some(digest) = self.config_digest.as_deref()
            && !is_digest(digest)
        {
            return Err(AdapterError::bad_input("Invalid configDigest format"));
        }
        if status.is_ok() && (!self.valid || self.config_digest.is_none()) {
            return Err(AdapterError::schema(
                "Successful validation requires valid=true and configDigest",
            ));
        }
        if status.is_error() && self.valid {
            return Err(AdapterError::schema(
                "Non-ok validation cannot report valid=true",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckOutcome {
    Pass,
    Degraded,
    Blocked,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Check {
    pub source_id: String,
    pub outcome: CheckOutcome,
    pub capabilities: Vec<Capability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    pub evidence_changed: bool,
}

impl Check {
    pub fn validate(&self) -> Result<(), AdapterError> {
        if !is_slug(&self.source_id) {
            return Err(AdapterError::bad_input(
                "Check sourceId must be a valid slug",
            ));
        }
        if self.capabilities.len() > MAX_CAPABILITIES {
            return Err(AdapterError::limit(
                "Check capabilities exceed the protocol limit",
            ));
        }
        if let Some(fingerprint) = self.fingerprint.as_deref()
            && !is_digest(fingerprint)
        {
            return Err(AdapterError::bad_input("Invalid check fingerprint digest"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeAction {
    Add,
    Change,
    Remove,
    Unchanged,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeRisk {
    Ordinary,
    CaptureScope,
    WriteBoundary,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Change {
    pub pointer: String,
    pub action: ChangeAction,
    pub risk: ChangeRisk,
}

impl Change {
    pub fn validate(&self) -> Result<(), AdapterError> {
        if !is_safe_pointer(&self.pointer) {
            return Err(AdapterError::bad_input(
                "Change pointer must be a valid JSON pointer",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DryRunResult {
    pub adapter_id: String,
    pub scope: Scope,
    pub base_revision: Option<String>,
    pub config_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "rfc3339_utc_opt"
    )]
    pub expires_at: Option<DateTime<Utc>>,
    pub checks: Vec<Check>,
    pub changes: Vec<Change>,
    pub provenance: Vec<ProvenanceEntry>,
    pub approval_required: bool,
}

impl DryRunResult {
    pub fn validate(&self, status: Status) -> Result<(), AdapterError> {
        if !is_slug(&self.adapter_id) {
            return Err(AdapterError::bad_input("adapterId must be a valid slug"));
        }
        self.scope.validate()?;
        if let Some(revision) = self.base_revision.as_deref()
            && !is_digest(revision)
        {
            return Err(AdapterError::bad_input("Invalid baseRevision digest"));
        }
        if !is_digest(&self.config_digest) {
            return Err(AdapterError::bad_input("Invalid configDigest format"));
        }
        if self.checks.len() > MAX_CHECKS {
            return Err(AdapterError::limit(
                "Dry-run checks exceed the protocol limit",
            ));
        }
        for check in &self.checks {
            check.validate()?;
        }
        if self.changes.len() > MAX_CHANGES {
            return Err(AdapterError::limit(
                "Dry-run changes exceed the protocol limit",
            ));
        }
        for change in &self.changes {
            change.validate()?;
        }
        if self.provenance.len() > MAX_PROVENANCE {
            return Err(AdapterError::limit(
                "Dry-run provenance exceeds the protocol limit",
            ));
        }
        for entry in &self.provenance {
            if !is_safe_pointer(&entry.pointer) {
                return Err(AdapterError::bad_input(
                    "Provenance pointer must be a valid JSON pointer",
                ));
            }
        }
        if let Some(plan_id) = self.plan_id.as_deref()
            && !is_opaque_id(plan_id)
        {
            return Err(AdapterError::bad_input("Invalid planId format"));
        }
        if status.is_ok() {
            if self.plan_id.is_none() || self.expires_at.is_none() {
                return Err(AdapterError::schema(
                    "Successful dry-run requires planId and expiresAt",
                ));
            }
        } else if self.plan_id.is_some() || self.expires_at.is_some() {
            return Err(AdapterError::denied(
                "Blocked or failed dry-run must not issue planId or expiresAt",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplyState {
    Active,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApplyResult {
    pub operation_id: String,
    pub adapter_id: String,
    pub revision: String,
    pub previous_revision: Option<String>,
    pub state: ApplyState,
    pub replayed: bool,
}

impl ApplyResult {
    pub fn validate(&self) -> Result<(), AdapterError> {
        if !is_opaque_id(&self.operation_id) {
            return Err(AdapterError::bad_input("Invalid operationId format"));
        }
        if !is_slug(&self.adapter_id) {
            return Err(AdapterError::bad_input("Invalid adapterId slug"));
        }
        if !is_digest(&self.revision) {
            return Err(AdapterError::bad_input("Invalid revision digest"));
        }
        if let Some(previous) = self.previous_revision.as_deref()
            && !is_digest(previous)
        {
            return Err(AdapterError::bad_input("Invalid previousRevision digest"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposeState {
    PendingReview,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProposeResult {
    pub draft_id: String,
    pub plan_id: String,
    pub state: ProposeState,
    #[serde(with = "rfc3339_utc")]
    pub expires_at: DateTime<Utc>,
}

impl ProposeResult {
    pub fn validate(&self) -> Result<(), AdapterError> {
        if !is_opaque_id(&self.draft_id) {
            return Err(AdapterError::bad_input("Invalid draftId format"));
        }
        if !is_opaque_id(&self.plan_id) {
            return Err(AdapterError::bad_input("Invalid planId format"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpTextContent {
    #[serde(rename = "type")]
    pub content_type: String,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpToolResponse<T> {
    pub content: Vec<McpTextContent>,
    pub structured_content: Envelope<T>,
    pub is_error: bool,
}

impl<T> McpToolResponse<T> {
    pub fn from_envelope(structured_content: Envelope<T>, summary: impl Into<String>) -> Self {
        let is_error = structured_content.status.is_error();
        Self {
            content: vec![McpTextContent {
                content_type: "text".to_owned(),
                text: summary.into(),
            }],
            structured_content,
            is_error,
        }
    }
}

pub fn is_opaque_id(value: &str) -> bool {
    let mut bytes = value.bytes();
    !value.is_empty()
        && value.len() <= MAX_OPAQUE_ID_LEN
        && bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && bytes
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-'))
}

pub fn is_safe_pointer(value: &str) -> bool {
    if value.is_empty() || value.chars().count() > MAX_POINTER_LEN || !value.starts_with('/') {
        return false;
    }
    let mut chars = value.chars();
    while let Some(character) = chars.next() {
        if character.is_control() {
            return false;
        }
        if character == '~' && !matches!(chars.next(), Some('0' | '1')) {
            return false;
        }
    }
    true
}

pub fn parse_candidate(bytes: &[u8]) -> Result<Candidate, AdapterError> {
    let candidate: Candidate = parse_strict_request(bytes, &["baseRevision"], &["inspectionId"])?;
    candidate.validate()?;
    Ok(candidate)
}

pub fn parse_apply_request(bytes: &[u8]) -> Result<ApplyRequest, AdapterError> {
    let request: ApplyRequest = parse_strict_request(bytes, &["baseRevision"], &[])?;
    request.validate()?;
    Ok(request)
}

pub fn parse_propose_request(bytes: &[u8]) -> Result<ProposeRequest, AdapterError> {
    let request: ProposeRequest = parse_strict_request(bytes, &["baseRevision"], &[])?;
    request.validate()?;
    Ok(request)
}

pub fn parse_inspect_agent_dir_request(
    bytes: &[u8],
) -> Result<InspectAgentDirRequest, AdapterError> {
    let request: InspectAgentDirRequest = parse_strict_request(bytes, &[], &[])?;
    request.validate()?;
    Ok(request)
}

pub fn parse_get_adapter_schema_request(
    bytes: &[u8],
) -> Result<GetAdapterSchemaRequest, AdapterError> {
    let request: GetAdapterSchemaRequest = parse_strict_request(bytes, &[], &[])?;
    request.validate()?;
    Ok(request)
}

fn parse_strict_request<T: DeserializeOwned>(
    bytes: &[u8],
    required_nullable_keys: &[&str],
    non_null_optional_keys: &[&str],
) -> Result<T, AdapterError> {
    if bytes.len() > MAX_STDIN_REQUEST_BYTES {
        return Err(AdapterError::limit(
            "Request exceeds the 512 KiB protocol limit",
        ));
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Err(AdapterError::bad_input(
            "UTF-8 BOM is not allowed in JSON input",
        ));
    }
    let value = strict_json(bytes)?;
    if json_depth(&value) > MAX_JSON_DEPTH {
        return Err(AdapterError::limit(
            "Request nesting exceeds the protocol depth limit",
        ));
    }
    let Value::Object(map) = &value else {
        return Err(AdapterError::bad_input(
            "Request payload must be a JSON object",
        ));
    };
    let Some(version_value) = map.get("apiVersion") else {
        return Err(AdapterError::bad_input("Missing required apiVersion field"));
    };
    validate_json_api_version(version_value)?;
    for key in required_nullable_keys {
        if !map.contains_key(*key) {
            return Err(AdapterError::bad_input(
                "Missing required nullable request field",
            ));
        }
    }
    for key in non_null_optional_keys {
        if matches!(map.get(*key), Some(Value::Null)) {
            return Err(AdapterError::bad_input(
                "Optional request field cannot be null",
            ));
        }
    }
    serde_json::from_value(value).map_err(|_| {
        AdapterError::bad_input("Request payload does not match the closed protocol schema")
    })
}

fn validate_api_version(version: u32) -> Result<(), AdapterError> {
    if version != API_VERSION {
        return Err(AdapterError::new(
            IssueCode::UnsupportedVersion,
            "Unsupported protocol apiVersion",
        ));
    }
    Ok(())
}

fn validate_json_api_version(value: &Value) -> Result<(), AdapterError> {
    let Value::Number(number) = value else {
        return Err(AdapterError::bad_input("apiVersion must be integer 1"));
    };
    if let Some(unsigned) = number.as_u64() {
        if unsigned == u64::from(API_VERSION) {
            return Ok(());
        }
        return Err(AdapterError::new(
            IssueCode::UnsupportedVersion,
            "Unsupported protocol apiVersion",
        ));
    }
    if number.as_i64().is_some() {
        return Err(AdapterError::new(
            IssueCode::UnsupportedVersion,
            "Unsupported protocol apiVersion",
        ));
    }
    Err(AdapterError::bad_input("apiVersion must be an integer"))
}

fn json_depth(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(json_depth).max().unwrap_or(0),
        Value::Object(entries) => 1 + entries.values().map(json_depth).max().unwrap_or(0),
        _ => 1,
    }
}

fn parse_utc_rfc3339(raw: &str) -> Result<DateTime<Utc>, &'static str> {
    if !(raw.ends_with('Z') || raw.ends_with("+00:00")) {
        return Err("timestamp must be UTC RFC 3339");
    }
    let parsed = DateTime::parse_from_rfc3339(raw).map_err(|_| "invalid RFC 3339 timestamp")?;
    if parsed.offset().local_minus_utc() != 0 {
        return Err("timestamp offset must be UTC");
    }
    Ok(parsed.with_timezone(&Utc))
}

mod rfc3339_utc {
    use super::*;

    pub fn serialize<S: Serializer>(
        value: &DateTime<Utc>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_rfc3339_opts(SecondsFormat::Millis, true))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<DateTime<Utc>, D::Error> {
        let raw = String::deserialize(deserializer)?;
        parse_utc_rfc3339(&raw).map_err(serde::de::Error::custom)
    }
}

mod rfc3339_utc_opt {
    use super::*;

    pub fn serialize<S: Serializer>(
        value: &Option<DateTime<Utc>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(timestamp) => rfc3339_utc::serialize(timestamp, serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<DateTime<Utc>>, D::Error> {
        let raw = Option::<String>::deserialize(deserializer)?;
        match raw {
            Some(text) => parse_utc_rfc3339(&text)
                .map(Some)
                .map_err(serde::de::Error::custom),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::digest_bytes;
    use chrono::TimeZone;

    fn sample_digest() -> String {
        digest_bytes(b"synthetic-payload")
    }

    #[test]
    fn status_exit_codes_and_issue_code_wire_names_match_spec() {
        assert_eq!(Status::Ok.exit_code(), 0);
        assert_eq!(Status::Invalid.exit_code(), 2);
        assert_eq!(Status::Blocked.exit_code(), 3);
        assert_eq!(Status::Unavailable.exit_code(), 4);

        let expected = [
            (IssueCode::BadInput, "\"BAD_INPUT\""),
            (IssueCode::UnsupportedVersion, "\"UNSUPPORTED_VERSION\""),
            (IssueCode::UnsupportedFormat, "\"UNSUPPORTED_FORMAT\""),
            (IssueCode::Schema, "\"SCHEMA\""),
            (IssueCode::Scope, "\"SCOPE\""),
            (IssueCode::Path, "\"PATH\""),
            (IssueCode::Denied, "\"DENIED\""),
            (IssueCode::Sensitive, "\"SENSITIVE\""),
            (IssueCode::FingerprintChanged, "\"FINGERPRINT_CHANGED\""),
            (IssueCode::BaseChanged, "\"BASE_CHANGED\""),
            (IssueCode::PlanStale, "\"PLAN_STALE\""),
            (IssueCode::ApprovalRequired, "\"APPROVAL_REQUIRED\""),
            (IssueCode::Conflict, "\"CONFLICT\""),
            (IssueCode::Limit, "\"LIMIT\""),
            (IssueCode::Busy, "\"BUSY\""),
            (IssueCode::Unavailable, "\"UNAVAILABLE\""),
        ];
        for (code, wire) in expected {
            assert_eq!(serde_json::to_string(&code).unwrap(), wire);
            assert_eq!(serde_json::from_str::<IssueCode>(wire).unwrap(), code);
        }

        assert_eq!(
            serde_json::to_string(&Operation::DryRun).unwrap(),
            "\"dry-run\""
        );
        assert_eq!(
            serde_json::to_string(&Operation::Propose).unwrap(),
            "\"propose\""
        );
        assert_eq!(
            serde_json::to_string(&Restriction::HardDeny).unwrap(),
            "\"hard_deny\""
        );
        assert_eq!(
            serde_json::to_string(&Restriction::PolicyCap).unwrap(),
            "\"policy_cap\""
        );
        assert_eq!(
            serde_json::to_string(&Restriction::Unsupported).unwrap(),
            "\"unsupported\""
        );
        assert_eq!(
            serde_json::to_string(&ChangeRisk::CaptureScope).unwrap(),
            "\"capture_scope\""
        );
        assert_eq!(
            serde_json::to_string(&ChangeRisk::WriteBoundary).unwrap(),
            "\"write_boundary\""
        );
        assert_eq!(
            serde_json::to_string(&ApplyState::Active).unwrap(),
            "\"active\""
        );
        assert_eq!(
            serde_json::to_string(&ProposeState::PendingReview).unwrap(),
            "\"pending_review\""
        );
    }

    #[test]
    fn envelope_serializes_single_line_and_caps_issues_at_256() {
        let issues = (0..300)
            .map(|_| Issue::warning(IssueCode::Schema, "synthetic issue"))
            .collect::<Vec<_>>();
        let envelope =
            Envelope::<ValidateResult>::new(Operation::Validate, Status::Invalid, None, issues);
        assert_eq!(envelope.issues.len(), MAX_ISSUES);
        assert_eq!(envelope.issues.last().unwrap().code, IssueCode::Limit);
        let line = envelope.to_json_line().unwrap();
        assert!(!line.contains('\n'));
        assert!(!line.contains('\r'));
        let parsed: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed["apiVersion"], 1);
        assert_eq!(parsed["operation"], "validate");
        assert_eq!(parsed["status"], "invalid");
        assert!(parsed["result"].is_null());
        assert_eq!(parsed["issues"].as_array().unwrap().len(), MAX_ISSUES);
    }

    #[test]
    fn envelope_oversized_response_uses_bounded_limit_envelope_without_truncating_json() {
        let huge = "x".repeat(MAX_RESPONSE_BYTES + 128);
        let envelope = Envelope::with_request_id(
            "req-oversized-01",
            Operation::Validate,
            Status::Ok,
            Some(huge),
            Vec::new(),
        );
        assert_eq!(envelope.to_json_line().unwrap_err().code, IssueCode::Limit);
        let fallback_line = envelope.to_bounded_json_line();
        assert!(fallback_line.len() <= MAX_RESPONSE_BYTES);
        let parsed: Envelope<Value> = serde_json::from_str(&fallback_line).unwrap();
        assert_eq!(parsed.request_id, "req-oversized-01");
        assert_eq!(parsed.status, Status::Unavailable);
        assert!(parsed.result.is_none());
        assert_eq!(parsed.issues.len(), 1);
        assert_eq!(parsed.issues[0].code, IssueCode::Limit);
    }

    #[test]
    fn strict_candidate_parser_enforces_closed_schema_types_and_limits() {
        let valid_json = serde_json::json!({
            "apiVersion": 1,
            "scope": {"workspaceId": "ws-demo", "deviceId": "dev-demo"},
            "configYaml": "version: 1\nkind: Adapter\n",
            "baseRevision": null,
            "inspectionId": "insp-demo-01"
        });
        let candidate = parse_candidate(valid_json.to_string().as_bytes()).unwrap();
        assert_eq!(candidate.api_version, 1);
        assert_eq!(candidate.scope.workspace_id, "ws-demo");
        assert_eq!(candidate.base_revision, None);
        assert_eq!(candidate.inspection_id.as_deref(), Some("insp-demo-01"));
        let debug_text = format!("{candidate:?}");
        assert!(!debug_text.contains("kind: Adapter"));
        assert!(debug_text.contains("[REDACTED]"));

        let missing_base = br#"{"apiVersion":1,"scope":{"workspaceId":"ws-demo","deviceId":"dev-demo"},"configYaml":"version: 1"}"#;
        assert_eq!(
            parse_candidate(missing_base).unwrap_err().code,
            IssueCode::BadInput
        );

        let null_inspection = br#"{"apiVersion":1,"scope":{"workspaceId":"ws-demo","deviceId":"dev-demo"},"configYaml":"version: 1","baseRevision":null,"inspectionId":null}"#;
        assert_eq!(
            parse_candidate(null_inspection).unwrap_err().code,
            IssueCode::BadInput
        );

        let duplicate_key = br#"{"apiVersion":1,"apiVersion":1,"scope":{"workspaceId":"ws-demo","deviceId":"dev-demo"},"configYaml":"version: 1","baseRevision":null}"#;
        assert_eq!(
            parse_candidate(duplicate_key).unwrap_err().code,
            IssueCode::BadInput
        );

        let unknown_field = br#"{"apiVersion":1,"extra":true,"scope":{"workspaceId":"ws-demo","deviceId":"dev-demo"},"configYaml":"version: 1","baseRevision":null}"#;
        assert_eq!(
            parse_candidate(unknown_field).unwrap_err().code,
            IssueCode::BadInput
        );

        let trailing = br#"{"apiVersion":1,"scope":{"workspaceId":"ws-demo","deviceId":"dev-demo"},"configYaml":"version: 1","baseRevision":null}{"apiVersion":1}"#;
        assert_eq!(
            parse_candidate(trailing).unwrap_err().code,
            IssueCode::BadInput
        );

        let wrong_version = br#"{"apiVersion":2,"scope":{"workspaceId":"ws-demo","deviceId":"dev-demo"},"configYaml":"version: 1","baseRevision":null}"#;
        assert_eq!(
            parse_candidate(wrong_version).unwrap_err().code,
            IssueCode::UnsupportedVersion
        );

        let float_version = br#"{"apiVersion":1.0,"scope":{"workspaceId":"ws-demo","deviceId":"dev-demo"},"configYaml":"version: 1","baseRevision":null}"#;
        assert_eq!(
            parse_candidate(float_version).unwrap_err().code,
            IssueCode::BadInput
        );

        let bad_scope = br#"{"apiVersion":1,"scope":{"workspaceId":"WS_BAD","deviceId":"dev-demo"},"configYaml":"version: 1","baseRevision":null}"#;
        assert_eq!(
            parse_candidate(bad_scope).unwrap_err().code,
            IssueCode::Scope
        );

        let mut bom_payload = vec![0xEF, 0xBB, 0xBF];
        bom_payload.extend_from_slice(valid_json.to_string().as_bytes());
        assert_eq!(
            parse_candidate(&bom_payload).unwrap_err().code,
            IssueCode::BadInput
        );

        let oversized = vec![b' '; MAX_STDIN_REQUEST_BYTES + 1];
        assert_eq!(
            parse_candidate(&oversized).unwrap_err().code,
            IssueCode::Limit
        );
    }

    #[test]
    fn apply_request_redacts_approval_token_and_validates_fields() {
        let digest = sample_digest();
        let raw = serde_json::json!({
            "apiVersion": 1,
            "scope": {"workspaceId": "ws-demo", "deviceId": "dev-demo"},
            "planId": "plan-demo-01",
            "configDigest": digest,
            "baseRevision": null,
            "approvalToken": "synthetic-approval-ticket-01",
            "operationId": "op-demo-01"
        });
        let req = parse_apply_request(raw.to_string().as_bytes()).unwrap();
        let debug_text = format!("{req:?}");
        assert!(!debug_text.contains("synthetic-approval-ticket-01"));
        assert!(debug_text.contains("[REDACTED]"));
        let idem = req.idempotency_payload().to_string();
        assert!(!idem.contains("synthetic-approval-ticket-01"));
        let mut changed = req.clone();
        changed.approval_token = "synthetic-different-ticket-02".to_owned();
        assert_ne!(req.idempotency_payload(), changed.idempotency_payload());

        let empty_token = serde_json::json!({
            "apiVersion": 1,
            "scope": {"workspaceId": "ws-demo", "deviceId": "dev-demo"},
            "planId": "plan-demo-01",
            "configDigest": digest,
            "baseRevision": null,
            "operationId": "op-demo-01"
        });
        let direct = parse_apply_request(empty_token.to_string().as_bytes()).unwrap();
        assert!(direct.approval_token.is_empty());

        let invalid_token = serde_json::json!({
            "apiVersion": 1,
            "scope": {"workspaceId": "ws-demo", "deviceId": "dev-demo"},
            "planId": "plan-demo-01",
            "configDigest": digest,
            "baseRevision": null,
            "approvalToken": "bad token with space",
            "operationId": "op-demo-01"
        });
        assert_eq!(
            parse_apply_request(invalid_token.to_string().as_bytes())
                .unwrap_err()
                .code,
            IssueCode::BadInput
        );
    }

    #[test]
    fn mcp_requests_reject_paths_and_wrap_envelope_errors() {
        let path_grant = br#"{"apiVersion":1,"rootGrant":"/Users/alice/projects/demo-app"}"#;
        assert_eq!(
            parse_inspect_agent_dir_request(path_grant)
                .unwrap_err()
                .code,
            IssueCode::Path
        );
        let ok_grant = br#"{"apiVersion":1,"rootGrant":"grant-demo-01"}"#;
        assert_eq!(
            parse_inspect_agent_dir_request(ok_grant)
                .unwrap()
                .root_grant,
            "grant-demo-01"
        );
        let ok_schema = br#"{"apiVersion":1}"#;
        assert_eq!(
            parse_get_adapter_schema_request(ok_schema)
                .unwrap()
                .api_version,
            1
        );

        let propose_json = serde_json::json!({
            "apiVersion": 1,
            "scope": {"workspaceId": "ws-demo", "deviceId": "dev-demo"},
            "planId": "plan-demo-01",
            "configDigest": sample_digest(),
            "baseRevision": null
        });
        assert!(parse_propose_request(propose_json.to_string().as_bytes()).is_ok());

        let env = Envelope::<ValidateResult>::error(
            Operation::Validate,
            Status::Blocked,
            vec![Issue::error(IssueCode::Denied, "denied")],
        );
        let mcp = McpToolResponse::from_envelope(env, "blocked");
        assert!(mcp.is_error);
        let value = serde_json::to_value(&mcp).unwrap();
        assert_eq!(value["isError"], true);
        assert_eq!(value["content"][0]["type"], "text");
        assert_eq!(value["structuredContent"]["status"], "blocked");
    }

    #[test]
    fn dry_run_and_utc_timestamps_roundtrip_strictly() {
        let expires = Utc.with_ymd_and_hms(2035, 6, 11, 10, 41, 0).unwrap();
        let ok_result = DryRunResult {
            adapter_id: "demo-cli".to_owned(),
            scope: Scope {
                workspace_id: "ws-demo".to_owned(),
                device_id: "dev-demo".to_owned(),
            },
            base_revision: None,
            config_digest: sample_digest(),
            plan_id: Some("plan-demo-01".to_owned()),
            expires_at: Some(expires),
            checks: vec![Check {
                source_id: "session-log".to_owned(),
                outcome: CheckOutcome::Pass,
                capabilities: vec![Capability::Inspect, Capability::Capture, Capability::Uhl],
                fingerprint: Some(sample_digest()),
                evidence_changed: false,
            }],
            changes: vec![Change {
                pointer: "/sources/session-log".to_owned(),
                action: ChangeAction::Add,
                risk: ChangeRisk::CaptureScope,
            }],
            provenance: vec![ProvenanceEntry {
                pointer: "/options/capture/maxRecordBytes".to_owned(),
                effective: OptionValue::U32(32768),
                winner: ConfigLayer::Adapter,
                chain: vec![ProvenanceStep {
                    layer: ConfigLayer::Adapter,
                    value: OptionValue::U32(32768),
                }],
                restriction: None,
            }],
            approval_required: true,
        };
        assert!(ok_result.validate(Status::Ok).is_ok());
        assert!(ok_result.validate(Status::Blocked).is_err());

        let json = serde_json::to_value(&ok_result).unwrap();
        assert_eq!(json["expiresAt"], "2035-06-11T10:41:00.000Z");
        assert!(json["baseRevision"].is_null());
        let decoded: DryRunResult = serde_json::from_value(json).unwrap();
        assert_eq!(decoded, ok_result);

        let blocked_result = DryRunResult {
            plan_id: None,
            expires_at: None,
            ..ok_result
        };
        assert!(blocked_result.validate(Status::Blocked).is_ok());
        assert!(blocked_result.validate(Status::Ok).is_err());
        let blocked_json = serde_json::to_value(&blocked_result).unwrap();
        assert!(blocked_json.get("planId").is_none());
        assert!(blocked_json.get("expiresAt").is_none());

        let non_utc = serde_json::json!({
            "draftId": "draft-01",
            "planId": "plan-01",
            "state": "pending_review",
            "expiresAt": "2035-06-11T10:41:00+08:00"
        });
        assert!(serde_json::from_value::<ProposeResult>(non_utc).is_err());

        let apply_result = ApplyResult {
            operation_id: "op-demo-01".to_owned(),
            adapter_id: "demo-cli".to_owned(),
            revision: sample_digest(),
            previous_revision: None,
            state: ApplyState::Active,
            replayed: false,
        };
        assert!(apply_result.validate().is_ok());
        let apply_json = serde_json::to_value(&apply_result).unwrap();
        assert_eq!(apply_json["state"], "active");
        assert!(apply_json["previousRevision"].is_null());
    }

    #[test]
    fn pointer_and_opaque_id_helpers_reject_unsafe_inputs() {
        assert!(is_opaque_id("req-demo-01"));
        assert!(is_opaque_id("550e8400e29b41d4a716446655440000"));
        assert!(!is_opaque_id(""));
        assert!(!is_opaque_id("."));
        assert!(!is_opaque_id(".."));
        assert!(!is_opaque_id("a/b"));
        assert!(!is_opaque_id("a\\b"));
        assert!(!is_opaque_id("a:b"));
        assert!(!is_opaque_id(&"a".repeat(MAX_OPAQUE_ID_LEN + 1)));

        assert!(is_safe_pointer("/options/capture/maxRecordBytes"));
        assert!(is_safe_pointer("/a~0b/c~1d"));
        assert!(!is_safe_pointer(""));
        assert!(!is_safe_pointer("options/capture"));
        assert!(!is_safe_pointer("/bad~2escape"));
        assert!(!is_safe_pointer("/trailing~"));
        assert!(!is_safe_pointer("/ctrl\x00char"));
    }
}
