use super::{CaptureResult, LogicalFields, LogicalRecord, build_record};
use crate::scan::{file_identity, is_sensitive_name, open_regular, ordinary_file};
use crate::{
    AdapterError, Issue, IssueCode, ScanLimits, Severity, TableSpec, digest_json, is_slug,
};
use rusqlite::backup::{Backup, StepResult};
use rusqlite::config::DbConfig;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, DatabaseName, ErrorCode, OpenFlags, Transaction, TransactionBehavior};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
const MAX_TABLES: usize = 32;
const MAX_KEY_COLUMNS: usize = 4;
const MAX_SCHEMA_OBJECTS: usize = 4096;
const MAX_ISSUES: usize = 256;
const BACKUP_PAGES_PER_STEP: i32 = 64;
const PROGRESS_HANDLER_OPS: i32 = 1000;
const SIDECAR_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SqliteReadMode {
    Direct,
    OnlineBackup,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SqliteSliceBlock;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SqliteInspection {
    pub(crate) ordinary_tables: u32,
    pub(crate) safe_columns: u32,
    pub(crate) denied_categories: BTreeSet<String>,
    pub(crate) fingerprint: String,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum DeclaredType {
    Text,
    Integer,
    Blob,
    Unknown,
}

impl DeclaredType {
    const fn as_tag(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Integer => "integer",
            Self::Blob => "blob",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KeyConstraint {
    PrimaryKey,
    UniqueNotNull,
}

impl KeyConstraint {
    const fn as_tag(self) -> &'static str {
        match self {
            Self::PrimaryKey => "primary_key",
            Self::UniqueNotNull => "unique_not_null",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FieldSlot {
    Id,
    SessionId,
    Role,
    Text,
    Timestamp,
    ParentSessionId,
    TaskId,
    ArtifactId,
}

impl FieldSlot {
    const fn as_tag(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::SessionId => "sessionId",
            Self::Role => "role",
            Self::Text => "text",
            Self::Timestamp => "timestamp",
            Self::ParentSessionId => "parentSessionId",
            Self::TaskId => "taskId",
            Self::ArtifactId => "artifactId",
        }
    }

    const fn is_required(self) -> bool {
        matches!(self, Self::SessionId | Self::Text)
    }

    const fn is_identifier(self) -> bool {
        matches!(
            self,
            Self::Id | Self::SessionId | Self::ParentSessionId | Self::TaskId | Self::ArtifactId
        )
    }

    const fn allows_integer_key(self) -> bool {
        self.is_identifier()
    }
}

#[derive(Clone, Debug)]
struct TableListEntry {
    name: String,
    kind: String,
    without_rowid: bool,
    strict: bool,
}

#[derive(Clone, Debug)]
struct SchemaObject {
    kind: String,
    name: String,
    tbl_name: String,
    rootpage: i64,
    sql: Option<String>,
}

#[derive(Clone, Debug)]
struct ColumnMeta {
    cid: i64,
    name: String,
    raw_type: String,
    declared: DeclaredType,
    notnull: bool,
    pk: i64,
    hidden: i64,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum TypedKeyValue {
    Integer(i64),
    Text(String),
}

#[derive(Serialize)]
#[serde(tag = "type", content = "value")]
enum EncodedKeyValue<'a> {
    #[serde(rename = "integer")]
    Integer(String),
    #[serde(rename = "text")]
    Text(&'a str),
}

#[derive(Clone, Debug)]
struct ProjectedBinding {
    slot: FieldSlot,
    select_index: usize,
    canonical_name: String,
    declared: DeclaredType,
    notnull: bool,
}

#[derive(Clone, Debug)]
struct PlannedTable {
    db_name: String,
    canonical_name: String,
    without_rowid: bool,
    strict: bool,
    key_constraint: KeyConstraint,
    select_columns: Vec<String>,
    key_columns: Vec<(usize, String, DeclaredType)>,
    bindings: Vec<ProjectedBinding>,
}

#[derive(Serialize)]
struct SqliteSliceFingerprint {
    kind: &'static str,
    tables: Vec<TableFingerprint>,
}

#[derive(Serialize)]
struct TableFingerprint {
    name: String,
    without_rowid: bool,
    strict: bool,
    key_constraint: &'static str,
    key: Vec<(String, &'static str)>,
    columns: Vec<(&'static str, String, &'static str, bool)>,
}

#[derive(Eq, Ord, PartialEq, PartialOrd, Serialize)]
struct InspectColumnShape {
    declared: &'static str,
    pk: bool,
    notnull: bool,
}

#[derive(Eq, Ord, PartialEq, PartialOrd, Serialize)]
struct InspectTableShape {
    without_rowid: bool,
    strict: bool,
    has_explicit_pk: bool,
    columns: Vec<InspectColumnShape>,
}

struct VerifiedFile {
    canonical: PathBuf,
    identity: String,
}

#[derive(Clone, Copy, Debug)]
struct SidecarStatus {
    total_bytes: u64,
    has_wal: bool,
    has_shm: bool,
}

impl SqliteSliceBlock {
    pub fn collect(
        path: &Path,
        source_id: &str,
        tables: &[TableSpec],
        limits: &ScanLimits,
        mode: SqliteReadMode,
    ) -> Result<CaptureResult, AdapterError> {
        let started = Instant::now();
        if !is_slug(source_id) {
            return Err(AdapterError::bad_input("Source identifier is invalid"));
        }
        validate_table_specs(tables)?;
        check_deadline(started, limits.max_duration)?;
        let verified = verify_sqlite_file(path, limits)?;
        let mut conn = open_readonly_hardened(&verified.canonical, started, limits)?;
        recheck_sqlite_file(path, &verified, limits)?;
        verify_opened_main_path(&conn, &verified.canonical)?;

        let result = match mode {
            SqliteReadMode::Direct => {
                collect_in_connection(&mut conn, source_id, tables, limits, started, false)?
            }
            SqliteReadMode::OnlineBackup => {
                {
                    let tx = conn
                        .transaction_with_behavior(TransactionBehavior::Deferred)
                        .map_err(map_sqlite_error)?;
                    verify_single_main_database(&tx)?;
                    verify_fully_classified(&tx, tables, started, limits)?;
                }
                let mut mirror = backup_to_memory(&conn, started, limits)?;
                drop(conn);
                harden_connection(&mirror, started, limits)?;
                collect_in_connection(&mut mirror, source_id, tables, limits, started, true)?
            }
        };

        recheck_sqlite_file(path, &verified, limits)?;
        Ok(result)
    }
}

pub(crate) fn inspect_sqlite(
    path: &Path,
    limits: &ScanLimits,
) -> Result<SqliteInspection, AdapterError> {
    let started = Instant::now();
    check_deadline(started, limits.max_duration)?;
    let verified = verify_sqlite_file(path, limits)?;
    let mut conn = open_readonly_hardened(&verified.canonical, started, limits)?;
    recheck_sqlite_file(path, &verified, limits)?;
    verify_opened_main_path(&conn, &verified.canonical)?;

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(map_sqlite_error)?;
    verify_single_main_database(&tx)?;
    let (table_list, schema_objects) = load_schema(&tx, started, limits)?;

    let mut ordinary_tables = 0_u32;
    let mut safe_columns = 0_u32;
    let mut denied_categories = BTreeSet::new();
    let mut shapes = Vec::new();
    let mut inspected_names = BTreeSet::new();

    for object in &schema_objects {
        check_deadline(started, limits.max_duration)?;
        if is_internal_sqlite_name(&object.name) {
            continue;
        }
        match object.kind.as_str() {
            "view" | "trigger" => {
                denied_categories.insert("unsafe_sql_object".to_owned());
            }
            "table" => {
                let canonical = object.name.to_ascii_lowercase();
                if !inspected_names.insert(canonical.clone()) {
                    continue;
                }
                let Some(entry) = table_list.get(&canonical) else {
                    denied_categories.insert("unsafe_sql_object".to_owned());
                    continue;
                };
                let is_ordinary = entry.kind == "table"
                    && object.rootpage > 0
                    && object.tbl_name == object.name
                    && object
                        .sql
                        .as_deref()
                        .is_some_and(|sql| !is_virtual_table_ddl(sql));
                if !is_ordinary {
                    denied_categories.insert("unsafe_sql_object".to_owned());
                    continue;
                }
                if is_denied_sqlite_name(&object.name) {
                    denied_categories.insert("platform_login".to_owned());
                    continue;
                }
                if !is_sql_name(&object.name) {
                    denied_categories.insert("unsafe_sql_object".to_owned());
                    continue;
                }
                let columns = load_table_columns(&tx, &object.name)?;
                let mut col_shapes = Vec::new();
                let mut has_explicit_pk = false;
                for column in &columns {
                    if is_denied_sqlite_name(&column.name) {
                        denied_categories.insert("platform_login".to_owned());
                        continue;
                    }
                    if column.hidden != 0 {
                        denied_categories.insert("generated_column".to_owned());
                        continue;
                    }
                    match column.declared {
                        DeclaredType::Blob => {
                            denied_categories.insert("unknown_blob".to_owned());
                        }
                        DeclaredType::Unknown => {
                            denied_categories.insert("unverified_type".to_owned());
                        }
                        DeclaredType::Text | DeclaredType::Integer => {
                            safe_columns = safe_columns.saturating_add(1);
                            if column.pk > 0 {
                                has_explicit_pk = true;
                            }
                            col_shapes.push(InspectColumnShape {
                                declared: column.declared.as_tag(),
                                pk: column.pk > 0,
                                notnull: column.notnull,
                            });
                        }
                    }
                }
                ordinary_tables = ordinary_tables.saturating_add(1);
                col_shapes.sort();
                shapes.push(InspectTableShape {
                    without_rowid: entry.without_rowid,
                    strict: entry.strict,
                    has_explicit_pk,
                    columns: col_shapes,
                });
            }
            "index" => {}
            _ => {
                denied_categories.insert("unsafe_sql_object".to_owned());
            }
        }
    }

    for entry in table_list.values() {
        if !is_internal_sqlite_name(&entry.name) && entry.kind != "table" {
            denied_categories.insert("unsafe_sql_object".to_owned());
        }
    }

    drop(tx);
    drop(conn);
    recheck_sqlite_file(path, &verified, limits)?;

    shapes.sort();
    let fingerprint = digest_json(&("sqlite-inspect:v1", shapes))?;
    Ok(SqliteInspection {
        ordinary_tables,
        safe_columns,
        denied_categories,
        fingerprint,
    })
}

fn collect_in_connection(
    conn: &mut Connection,
    source_id: &str,
    tables: &[TableSpec],
    limits: &ScanLimits,
    started: Instant,
    require_fully_classified: bool,
) -> Result<CaptureResult, AdapterError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(map_sqlite_error)?;
    verify_single_main_database(&tx)?;
    if require_fully_classified {
        verify_fully_classified(&tx, tables, started, limits)?;
    }

    let planned = plan_tables(&tx, tables, started, limits)?;
    let fingerprint = compute_slice_fingerprint(&planned)?;
    install_projection_authorizer(&tx, &planned);

    let mut records = Vec::new();
    let mut issues = Vec::new();
    let mut complete = true;
    let mut total_projected_bytes = 0_u64;

    'table_loop: for table in &planned {
        let mut seen_keys: BTreeSet<Vec<TypedKeyValue>> = BTreeSet::new();
        let sql = build_select_sql(table)?;
        let mut stmt = tx.prepare(&sql).map_err(map_sqlite_error)?;
        let mut rows = stmt.query([]).map_err(map_sqlite_error)?;

        loop {
            let next_row = match rows.next() {
                Ok(Some(row)) => row,
                Ok(None) => break,
                Err(error) if is_interrupted_error(&error) => {
                    complete = false;
                    push_bounded_issue(
                        &mut issues,
                        IssueCode::Limit,
                        Severity::Warning,
                        "SQLite capture reached its time limit",
                        source_id,
                    );
                    break 'table_loop;
                }
                Err(error) => return Err(map_sqlite_error(error)),
            };
            let row = next_row;
            if started.elapsed() >= limits.max_duration {
                complete = false;
                push_bounded_issue(
                    &mut issues,
                    IssueCode::Limit,
                    Severity::Warning,
                    "SQLite capture reached its time limit",
                    source_id,
                );
                break 'table_loop;
            }
            if records.len() >= limits.max_records {
                complete = false;
                push_bounded_issue(
                    &mut issues,
                    IssueCode::Limit,
                    Severity::Warning,
                    "SQLite capture reached its record limit",
                    source_id,
                );
                break 'table_loop;
            }

            let mut row_oversized = false;
            for idx in 0..table.select_columns.len() {
                let value = row.get_ref(idx).map_err(map_sqlite_error)?;
                match value {
                    ValueRef::Blob(_) => {
                        return Err(AdapterError::denied(
                            "SQLite projected value is an opaque blob",
                        ));
                    }
                    ValueRef::Real(_) => {
                        return Err(AdapterError::denied(
                            "SQLite projected value has unsupported numeric type",
                        ));
                    }
                    ValueRef::Text(bytes) if bytes.len() > limits.max_record_bytes => {
                        row_oversized = true;
                    }
                    _ => {}
                }
            }

            if row_oversized {
                complete = false;
                push_bounded_issue(
                    &mut issues,
                    IssueCode::Limit,
                    Severity::Warning,
                    "SQLite record exceeded its byte limit",
                    source_id,
                );
                continue;
            }

            let mut fields = LogicalFields::default();
            let mut row_bytes = 0_usize;

            for binding in &table.bindings {
                let value = row
                    .get_ref(binding.select_index)
                    .map_err(map_sqlite_error)?;
                let parsed = decode_field_value(value, binding.declared, binding.slot)?;
                if let Some(ref text) = parsed {
                    row_bytes = row_bytes.saturating_add(text.len());
                }
                assign_field_slot(&mut fields, binding.slot, parsed)?;
            }

            if row_bytes > limits.max_record_bytes {
                complete = false;
                push_bounded_issue(
                    &mut issues,
                    IssueCode::Limit,
                    Severity::Warning,
                    "SQLite record exceeded its byte limit",
                    source_id,
                );
                continue;
            }

            if total_projected_bytes.saturating_add(row_bytes as u64) > limits.max_total_bytes {
                complete = false;
                push_bounded_issue(
                    &mut issues,
                    IssueCode::Limit,
                    Severity::Warning,
                    "SQLite capture reached its total byte limit",
                    source_id,
                );
                break 'table_loop;
            }

            let mut typed_key = Vec::with_capacity(table.key_columns.len());
            for &(select_index, _, declared) in &table.key_columns {
                let value = row.get_ref(select_index).map_err(map_sqlite_error)?;
                typed_key.push(decode_key_value(value, declared)?);
            }

            if !seen_keys.insert(typed_key.clone()) {
                return Err(AdapterError::new(
                    IssueCode::Conflict,
                    "Duplicate SQLite record key encountered",
                ));
            }

            let encoded_key: Vec<EncodedKeyValue<'_>> = typed_key
                .iter()
                .map(|value| match value {
                    TypedKeyValue::Integer(number) => EncodedKeyValue::Integer(number.to_string()),
                    TypedKeyValue::Text(text) => EncodedKeyValue::Text(text.as_str()),
                })
                .collect();
            let identity = ("sqlite", table.canonical_name.as_str(), &encoded_key);
            let record: LogicalRecord = build_record(source_id, fields, &identity)?;
            total_projected_bytes = total_projected_bytes.saturating_add(row_bytes as u64);
            records.push(record);
        }
    }

    Ok(CaptureResult {
        records,
        fingerprint,
        issues,
        complete,
    })
}

fn validate_table_specs(tables: &[TableSpec]) -> Result<(), AdapterError> {
    if tables.is_empty() || tables.len() > MAX_TABLES {
        return Err(AdapterError::schema("SQLite table list is out of bounds"));
    }
    let mut table_names = BTreeSet::new();
    for table in tables {
        if !is_sql_name(&table.name) || is_internal_sqlite_name(&table.name) {
            return Err(AdapterError::schema("SQLite table name is invalid"));
        }
        if is_denied_sqlite_name(&table.name) {
            return Err(AdapterError::new(
                IssueCode::Sensitive,
                "SQLite table is denied by credential policy",
            ));
        }
        if !table_names.insert(table.name.to_ascii_lowercase()) {
            return Err(AdapterError::schema(
                "SQLite table selections must be case-insensitively unique",
            ));
        }
        if table.key.is_empty() || table.key.len() > MAX_KEY_COLUMNS {
            return Err(AdapterError::schema(
                "SQLite key column list is out of bounds",
            ));
        }
        let projected = collect_field_specs(table);
        let mut projected_names = BTreeSet::new();
        for (_, column) in &projected {
            if !is_sql_name(column) {
                return Err(AdapterError::schema("SQLite column name is invalid"));
            }
            if is_denied_sqlite_name(column) {
                return Err(AdapterError::new(
                    IssueCode::Sensitive,
                    "SQLite column is denied by credential policy",
                ));
            }
            projected_names.insert(column.to_ascii_lowercase());
        }
        let mut unique_keys = BTreeSet::new();
        for key in &table.key {
            if !is_sql_name(key) {
                return Err(AdapterError::schema("SQLite key column name is invalid"));
            }
            if is_denied_sqlite_name(key) {
                return Err(AdapterError::new(
                    IssueCode::Sensitive,
                    "SQLite key column is denied by credential policy",
                ));
            }
            let lower = key.to_ascii_lowercase();
            if !unique_keys.insert(lower.clone()) || !projected_names.contains(&lower) {
                return Err(AdapterError::schema(
                    "Each SQLite key column must be a unique member of the explicit projection",
                ));
            }
        }
    }
    Ok(())
}

fn collect_field_specs(table: &TableSpec) -> Vec<(FieldSlot, &str)> {
    let mut fields = Vec::with_capacity(8);
    if let Some(col) = table.columns.id.as_deref() {
        fields.push((FieldSlot::Id, col));
    }
    fields.push((FieldSlot::SessionId, table.columns.session_id.as_str()));
    if let Some(col) = table.columns.role.as_deref() {
        fields.push((FieldSlot::Role, col));
    }
    fields.push((FieldSlot::Text, table.columns.text.as_str()));
    if let Some(col) = table.columns.timestamp.as_deref() {
        fields.push((FieldSlot::Timestamp, col));
    }
    if let Some(col) = table.columns.parent_session_id.as_deref() {
        fields.push((FieldSlot::ParentSessionId, col));
    }
    if let Some(col) = table.columns.task_id.as_deref() {
        fields.push((FieldSlot::TaskId, col));
    }
    if let Some(col) = table.columns.artifact_id.as_deref() {
        fields.push((FieldSlot::ArtifactId, col));
    }
    fields
}

fn verify_sqlite_file(path: &Path, limits: &ScanLimits) -> Result<VerifiedFile, AdapterError> {
    if path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_denied_sqlite_name)
    {
        return Err(AdapterError::new(
            IssueCode::Sensitive,
            "SQLite database file is denied by credential policy",
        ));
    }
    let mut file = open_regular(path)?;
    let metadata = file
        .metadata()
        .map_err(|_| AdapterError::unavailable("SQLite file metadata is unavailable"))?;
    if !ordinary_file(&metadata) {
        return Err(AdapterError::path("SQLite source is not an ordinary file"));
    }
    if metadata.len() > limits.max_file_bytes || metadata.len() > limits.max_total_bytes {
        return Err(AdapterError::limit(
            "SQLite database exceeds its byte limit",
        ));
    }
    let mut header = [0_u8; 100];
    let mut offset = 0;
    while offset < header.len() {
        let count = file
            .read(&mut header[offset..])
            .map_err(|_| AdapterError::unavailable("SQLite database header is unreadable"))?;
        if count == 0 {
            return Err(AdapterError::new(
                IssueCode::UnsupportedFormat,
                "File is not a standard SQLite database",
            ));
        }
        offset += count;
    }
    if &header[..16] != SQLITE_MAGIC {
        return Err(AdapterError::new(
            IssueCode::UnsupportedFormat,
            "File is not a standard SQLite database",
        ));
    }
    let write_version = header[18];
    let read_version = header[19];
    if !matches!(write_version, 1 | 2) || !matches!(read_version, 1 | 2) {
        return Err(AdapterError::new(
            IssueCode::UnsupportedFormat,
            "SQLite database header version is unsupported",
        ));
    }
    let is_wal = write_version == 2 || read_version == 2;
    let canonical = fs::canonicalize(path)
        .map_err(|_| AdapterError::path("SQLite source path is not accessible"))?;
    let identity = file_identity(&metadata);
    verify_aggregate_with_sidecars(path, &canonical, metadata.len(), limits, is_wal)?;
    Ok(VerifiedFile {
        canonical,
        identity,
    })
}

fn recheck_sqlite_file(
    path: &Path,
    expected: &VerifiedFile,
    limits: &ScanLimits,
) -> Result<(), AdapterError> {
    let file = open_regular(path)?;
    let metadata = file
        .metadata()
        .map_err(|_| AdapterError::unavailable("SQLite file metadata is unavailable"))?;
    if !ordinary_file(&metadata) {
        return Err(AdapterError::path("SQLite source is not an ordinary file"));
    }
    if file_identity(&metadata) != expected.identity {
        return Err(AdapterError::path(
            "SQLite source identity changed during read",
        ));
    }
    let canonical = fs::canonicalize(path)
        .map_err(|_| AdapterError::path("SQLite source path is not accessible"))?;
    if canonical != expected.canonical {
        return Err(AdapterError::path("SQLite source path changed during read"));
    }
    verify_aggregate_with_sidecars(path, &canonical, metadata.len(), limits, false)?;
    Ok(())
}

fn verify_aggregate_with_sidecars(
    path: &Path,
    canonical: &Path,
    main_bytes: u64,
    limits: &ScanLimits,
    require_wal_companions: bool,
) -> Result<(), AdapterError> {
    let status = verify_sidecars(path, limits)?;
    let worst = if canonical != path {
        let canonical_status = verify_sidecars(canonical, limits)?;
        if require_wal_companions
            && !(status.has_wal
                && status.has_shm
                && canonical_status.has_wal
                && canonical_status.has_shm)
        {
            return Err(AdapterError::unavailable(
                "SQLite WAL database requires existing companion files",
            ));
        }
        status.total_bytes.max(canonical_status.total_bytes)
    } else {
        if require_wal_companions && !(status.has_wal && status.has_shm) {
            return Err(AdapterError::unavailable(
                "SQLite WAL database requires existing companion files",
            ));
        }
        status.total_bytes
    };
    let aggregate = main_bytes.saturating_add(worst);
    if aggregate > limits.max_file_bytes || aggregate > limits.max_total_bytes {
        return Err(AdapterError::limit(
            "SQLite database and companion files exceed byte limit",
        ));
    }
    Ok(())
}

fn verify_sidecars(base: &Path, limits: &ScanLimits) -> Result<SidecarStatus, AdapterError> {
    let mut total_bytes = 0_u64;
    let mut has_wal = false;
    let mut has_shm = false;
    for suffix in SIDECAR_SUFFIXES {
        let mut raw = OsString::from(base.as_os_str());
        raw.push(suffix);
        let sidecar = PathBuf::from(raw);
        let metadata = match fs::symlink_metadata(&sidecar) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                return Err(AdapterError::path(
                    "SQLite companion file is not accessible",
                ));
            }
        };
        if !ordinary_file(&metadata) {
            return Err(AdapterError::path(
                "SQLite companion file is not an ordinary file",
            ));
        }
        let file = open_regular(&sidecar)
            .map_err(|_| AdapterError::path("SQLite companion file is not an ordinary file"))?;
        let opened_meta = file
            .metadata()
            .map_err(|_| AdapterError::unavailable("SQLite companion metadata is unavailable"))?;
        if !ordinary_file(&opened_meta) {
            return Err(AdapterError::path(
                "SQLite companion file is not an ordinary file",
            ));
        }
        if opened_meta.len() > limits.max_file_bytes {
            return Err(AdapterError::limit(
                "SQLite companion file exceeds its byte limit",
            ));
        }
        if suffix == "-wal" {
            has_wal = true;
        }
        if suffix == "-shm" {
            has_shm = true;
        }
        total_bytes = total_bytes.saturating_add(opened_meta.len());
    }
    Ok(SidecarStatus {
        total_bytes,
        has_wal,
        has_shm,
    })
}

fn open_readonly_hardened(
    path: &Path,
    started: Instant,
    limits: &ScanLimits,
) -> Result<Connection, AdapterError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW
        | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE;
    let conn = Connection::open_with_flags(path, flags).map_err(map_sqlite_error)?;
    harden_connection(&conn, started, limits)?;
    Ok(conn)
}

fn harden_connection(
    conn: &Connection,
    started: Instant,
    limits: &ScanLimits,
) -> Result<(), AdapterError> {
    let max_duration = limits.max_duration;
    conn.progress_handler(
        PROGRESS_HANDLER_OPS,
        Some(move || started.elapsed() >= max_duration),
    );
    conn.busy_timeout(limits.max_duration.min(Duration::from_millis(50)))
        .map_err(map_sqlite_error)?;
    for (config, value) in [
        (DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false),
        (DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true),
        (DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false),
        (DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false),
        (DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, false),
        (DbConfig::SQLITE_DBCONFIG_ENABLE_FTS3_TOKENIZER, false),
        (DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true),
        (DbConfig::SQLITE_DBCONFIG_DQS_DML, false),
        (DbConfig::SQLITE_DBCONFIG_DQS_DDL, false),
        (DbConfig::SQLITE_DBCONFIG_ENABLE_ATTACH_CREATE, false),
        (DbConfig::SQLITE_DBCONFIG_ENABLE_ATTACH_WRITE, false),
    ] {
        let actual = conn
            .set_db_config(config, value)
            .map_err(map_sqlite_error)?;
        if actual != value {
            return Err(AdapterError::denied(
                "SQLite defensive configuration could not be enforced",
            ));
        }
    }
    conn.pragma_update(None, "trusted_schema", "OFF")
        .map_err(map_sqlite_error)?;
    conn.pragma_update(None, "query_only", "ON")
        .map_err(map_sqlite_error)?;
    conn.pragma_update(None, "cell_size_check", "ON")
        .map_err(map_sqlite_error)?;

    let trusted: i64 = conn
        .pragma_query_value(None, "trusted_schema", |row| row.get(0))
        .map_err(map_sqlite_error)?;
    if trusted != 0 {
        return Err(AdapterError::denied(
            "SQLite trusted_schema could not be disabled",
        ));
    }
    let query_only: i64 = conn
        .pragma_query_value(None, "query_only", |row| row.get(0))
        .map_err(map_sqlite_error)?;
    if query_only != 1 {
        return Err(AdapterError::denied(
            "SQLite query_only mode could not be enforced",
        ));
    }
    install_schema_authorizer(conn);
    Ok(())
}

fn install_schema_authorizer(conn: &Connection) {
    conn.authorizer(Some(|ctx: AuthContext<'_>| {
        if ctx.accessor.is_some() {
            return Authorization::Deny;
        }
        if ctx.database_name.is_some_and(|db| db != "main") {
            return Authorization::Deny;
        }
        match ctx.action {
            AuthAction::Select => Authorization::Allow,
            AuthAction::Transaction {
                operation: TransactionOperation::Begin | TransactionOperation::Rollback,
            } => Authorization::Allow,
            AuthAction::Pragma {
                pragma_name,
                pragma_value,
            } => {
                let lower = pragma_name.to_ascii_lowercase();
                let allowed = match lower.as_str() {
                    "database_list" | "table_list" | "trusted_schema" | "query_only" => {
                        pragma_value.is_none()
                    }
                    "table_xinfo" | "index_list" | "index_xinfo" => pragma_value.is_some(),
                    _ => false,
                };
                if allowed {
                    Authorization::Allow
                } else {
                    Authorization::Deny
                }
            }
            AuthAction::Read { table_name, .. } => {
                if table_name.eq_ignore_ascii_case("sqlite_schema")
                    || table_name.eq_ignore_ascii_case("sqlite_master")
                {
                    Authorization::Allow
                } else {
                    Authorization::Deny
                }
            }
            _ => Authorization::Deny,
        }
    }));
}

fn install_projection_authorizer(conn: &Connection, planned: &[PlannedTable]) {
    let mut allowed_columns = BTreeSet::new();
    for table in planned {
        for column in &table.select_columns {
            allowed_columns.insert((table.canonical_name.clone(), column.to_ascii_lowercase()));
        }
    }
    conn.authorizer(Some(move |ctx: AuthContext<'_>| {
        if ctx.accessor.is_some() {
            return Authorization::Deny;
        }
        if ctx.database_name.is_some_and(|db| db != "main") {
            return Authorization::Deny;
        }
        match ctx.action {
            AuthAction::Select => Authorization::Allow,
            AuthAction::Transaction {
                operation: TransactionOperation::Rollback,
            } => Authorization::Allow,
            AuthAction::Read {
                table_name,
                column_name,
            } => {
                if table_name.eq_ignore_ascii_case("sqlite_schema")
                    || table_name.eq_ignore_ascii_case("sqlite_master")
                    || allowed_columns.contains(&(
                        table_name.to_ascii_lowercase(),
                        column_name.to_ascii_lowercase(),
                    ))
                {
                    Authorization::Allow
                } else {
                    Authorization::Deny
                }
            }
            _ => Authorization::Deny,
        }
    }));
}

fn is_interrupted_error(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(err, _)
            if matches!(
                err.code,
                ErrorCode::OperationInterrupted | ErrorCode::OperationAborted
            )
    )
}

fn verify_opened_main_path(
    conn: &Connection,
    expected_canonical: &Path,
) -> Result<(), AdapterError> {
    let mut main_file: Option<String> = None;
    let mut count = 0_usize;
    conn.pragma_query(None, "database_list", |row| {
        let name: String = row.get(1)?;
        let file: String = row.get(2)?;
        count += 1;
        if name == "main" {
            main_file = Some(file);
        }
        Ok(())
    })
    .map_err(map_sqlite_error)?;
    if count != 1 {
        return Err(AdapterError::denied(
            "Attached SQLite databases are not allowed",
        ));
    }
    let Some(opened_path) = main_file else {
        return Err(AdapterError::denied("SQLite main database is unavailable"));
    };
    let opened_canonical = fs::canonicalize(Path::new(&opened_path))
        .map_err(|_| AdapterError::path("SQLite opened database path is not accessible"))?;
    if opened_canonical != expected_canonical {
        return Err(AdapterError::path(
            "SQLite opened database path does not match target",
        ));
    }
    Ok(())
}

fn verify_single_main_database(tx: &Transaction<'_>) -> Result<(), AdapterError> {
    let mut names = Vec::new();
    tx.pragma_query(None, "database_list", |row| {
        let name: String = row.get(1)?;
        names.push(name);
        Ok(())
    })
    .map_err(map_sqlite_error)?;
    if names.len() != 1 || names[0] != "main" {
        return Err(AdapterError::denied(
            "Attached SQLite databases are not allowed",
        ));
    }
    Ok(())
}

fn load_schema(
    tx: &Transaction<'_>,
    started: Instant,
    limits: &ScanLimits,
) -> Result<(BTreeMap<String, TableListEntry>, Vec<SchemaObject>), AdapterError> {
    let mut table_list = BTreeMap::new();
    let mut list_count = 0_usize;
    tx.pragma_query(Some(DatabaseName::Main), "table_list", |row| {
        list_count += 1;
        if list_count > MAX_SCHEMA_OBJECTS {
            return Ok(());
        }
        let schema: String = row.get(0)?;
        if schema != "main" {
            return Ok(());
        }
        let name: String = row.get(1)?;
        let kind: String = row.get(2)?;
        let wr: i64 = row.get(4)?;
        let strict: i64 = row.get(5)?;
        table_list.insert(
            name.to_ascii_lowercase(),
            TableListEntry {
                name,
                kind,
                without_rowid: wr != 0,
                strict: strict != 0,
            },
        );
        Ok(())
    })
    .map_err(map_sqlite_error)?;
    if list_count > MAX_SCHEMA_OBJECTS {
        return Err(AdapterError::limit("SQLite schema exceeds object limit"));
    }

    let mut stmt = tx
        .prepare("SELECT type, name, tbl_name, rootpage, sql FROM main.sqlite_schema")
        .map_err(map_sqlite_error)?;
    let mut rows = stmt.query([]).map_err(map_sqlite_error)?;
    let mut objects = Vec::new();
    while let Some(row) = rows.next().map_err(map_sqlite_error)? {
        check_deadline(started, limits.max_duration)?;
        if objects.len() >= MAX_SCHEMA_OBJECTS {
            return Err(AdapterError::limit("SQLite schema exceeds object limit"));
        }
        let kind: String = row.get(0).map_err(map_sqlite_error)?;
        let name: String = row.get(1).map_err(map_sqlite_error)?;
        let tbl_name: String = row.get(2).map_err(map_sqlite_error)?;
        let rootpage: i64 = row.get(3).map_err(map_sqlite_error)?;
        let sql: Option<String> = row.get(4).map_err(map_sqlite_error)?;
        objects.push(SchemaObject {
            kind,
            name,
            tbl_name,
            rootpage,
            sql,
        });
    }
    Ok((table_list, objects))
}

fn load_table_columns(
    tx: &Transaction<'_>,
    table_name: &str,
) -> Result<Vec<ColumnMeta>, AdapterError> {
    if table_name.contains('\0') {
        return Err(AdapterError::schema("SQLite table name is invalid"));
    }
    let mut columns = Vec::new();
    tx.pragma(Some(DatabaseName::Main), "table_xinfo", table_name, |row| {
        let cid: i64 = row.get(0)?;
        let name: String = row.get(1)?;
        let raw_type: String = row.get(2)?;
        let notnull: i64 = row.get(3)?;
        let pk: i64 = row.get(5)?;
        let hidden: i64 = row.get(6)?;
        let declared = classify_declared_type(&raw_type);
        columns.push(ColumnMeta {
            cid,
            name,
            raw_type,
            declared,
            notnull: notnull != 0,
            pk,
            hidden,
        });
        Ok(())
    })
    .map_err(map_sqlite_error)?;
    Ok(columns)
}

fn verify_fully_classified(
    tx: &Transaction<'_>,
    tables: &[TableSpec],
    started: Instant,
    limits: &ScanLimits,
) -> Result<(), AdapterError> {
    let (table_list, schema_objects) = load_schema(tx, started, limits)?;

    let mut declared_tables: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for table in tables {
        let projected = collect_field_specs(table)
            .into_iter()
            .map(|(_, column)| column.to_ascii_lowercase())
            .collect::<BTreeSet<_>>();
        declared_tables.insert(table.name.to_ascii_lowercase(), projected);
    }

    for entry in table_list.values() {
        if !is_internal_sqlite_name(&entry.name) && entry.kind != "table" {
            return Err(AdapterError::denied(
                "SQLite online backup requires ordinary tables only",
            ));
        }
    }

    for object in &schema_objects {
        check_deadline(started, limits.max_duration)?;
        if is_internal_sqlite_name(&object.name) {
            continue;
        }
        match object.kind.as_str() {
            "view" | "trigger" => {
                return Err(AdapterError::denied(
                    "SQLite online backup is denied for views and triggers",
                ));
            }
            "table" => {
                if is_denied_sqlite_name(&object.name) {
                    return Err(AdapterError::new(
                        IssueCode::Sensitive,
                        "SQLite online backup is denied for databases with credential tables",
                    ));
                }
                let canonical = object.name.to_ascii_lowercase();
                let is_ordinary = table_list
                    .get(&canonical)
                    .is_some_and(|entry| entry.kind == "table")
                    && object.rootpage > 0
                    && object.tbl_name == object.name
                    && object
                        .sql
                        .as_deref()
                        .is_some_and(|sql| !is_virtual_table_ddl(sql));
                if !is_ordinary {
                    return Err(AdapterError::denied(
                        "SQLite online backup is denied for non-ordinary tables",
                    ));
                }
                let Some(projected_cols) = declared_tables.get(&canonical) else {
                    return Err(AdapterError::denied(
                        "SQLite online backup requires all tables to be explicitly classified",
                    ));
                };
                let columns = load_table_columns(tx, &object.name)?;
                for column in &columns {
                    if is_denied_sqlite_name(&column.name) {
                        return Err(AdapterError::new(
                            IssueCode::Sensitive,
                            "SQLite online backup is denied for databases with sensitive columns",
                        ));
                    }
                    if column.hidden != 0 {
                        return Err(AdapterError::denied(
                            "SQLite online backup is denied for generated or virtual columns",
                        ));
                    }
                    if matches!(column.declared, DeclaredType::Blob | DeclaredType::Unknown) {
                        return Err(AdapterError::denied(
                            "SQLite online backup is denied for binary or unverified columns",
                        ));
                    }
                    if !projected_cols.contains(&column.name.to_ascii_lowercase()) {
                        return Err(AdapterError::denied(
                            "SQLite online backup requires all columns to be explicitly classified",
                        ));
                    }
                }
            }
            "index" => {
                if !is_internal_sqlite_name(&object.tbl_name)
                    && !declared_tables.contains_key(&object.tbl_name.to_ascii_lowercase())
                {
                    return Err(AdapterError::denied(
                        "SQLite online backup requires all indexed tables to be classified",
                    ));
                }
            }
            _ => {
                return Err(AdapterError::denied(
                    "SQLite online backup is denied for unknown schema objects",
                ));
            }
        }
    }
    Ok(())
}

fn backup_to_memory(
    src: &Connection,
    started: Instant,
    limits: &ScanLimits,
) -> Result<Connection, AdapterError> {
    let mut dst = Connection::open_in_memory().map_err(map_sqlite_error)?;
    {
        let backup = Backup::new(src, &mut dst).map_err(map_sqlite_error)?;
        loop {
            check_deadline(started, limits.max_duration)?;
            match backup
                .step(BACKUP_PAGES_PER_STEP)
                .map_err(map_sqlite_error)?
            {
                StepResult::Done => break,
                StepResult::More => continue,
                StepResult::Busy | StepResult::Locked => {
                    return Err(AdapterError::new(
                        IssueCode::Busy,
                        "SQLite database is busy during backup",
                    ));
                }
                _ => {
                    return Err(AdapterError::unavailable("SQLite online backup failed"));
                }
            }
        }
    }
    Ok(dst)
}

fn plan_tables(
    tx: &Transaction<'_>,
    tables: &[TableSpec],
    started: Instant,
    limits: &ScanLimits,
) -> Result<Vec<PlannedTable>, AdapterError> {
    let (table_list, schema_objects) = load_schema(tx, started, limits)?;

    let mut schema_by_name: BTreeMap<String, Vec<&SchemaObject>> = BTreeMap::new();
    for object in &schema_objects {
        if matches!(object.kind.as_str(), "table" | "view") {
            schema_by_name
                .entry(object.name.to_ascii_lowercase())
                .or_default()
                .push(object);
        }
    }

    let mut planned = Vec::with_capacity(tables.len());
    for spec in tables {
        check_deadline(started, limits.max_duration)?;
        let canonical = spec.name.to_ascii_lowercase();
        let Some(matches) = schema_by_name.get(&canonical) else {
            return Err(AdapterError::schema("SQLite table does not exist"));
        };
        if matches.len() != 1 {
            return Err(AdapterError::denied("SQLite table identity is ambiguous"));
        }
        let object = matches[0];
        if object.kind != "table" {
            return Err(AdapterError::denied("SQLite views are not ordinary tables"));
        }
        let Some(list_entry) = table_list.get(&canonical) else {
            return Err(AdapterError::denied(
                "SQLite table could not be verified as an ordinary table",
            ));
        };
        if list_entry.kind != "table"
            || object.rootpage <= 0
            || object.tbl_name != object.name
            || object.sql.as_deref().is_none_or(is_virtual_table_ddl)
        {
            return Err(AdapterError::denied(
                "SQLite virtual or shadow tables are not allowed",
            ));
        }
        if !is_sql_name(&object.name) || is_internal_sqlite_name(&object.name) {
            return Err(AdapterError::schema("SQLite table name is invalid"));
        }
        if is_denied_sqlite_name(&object.name) {
            return Err(AdapterError::new(
                IssueCode::Sensitive,
                "SQLite table is denied by credential policy",
            ));
        }

        let columns = load_table_columns(tx, &object.name)?;
        let mut col_by_canonical: BTreeMap<String, &ColumnMeta> = BTreeMap::new();
        for column in &columns {
            if col_by_canonical
                .insert(column.name.to_ascii_lowercase(), column)
                .is_some()
            {
                return Err(AdapterError::denied("SQLite column identity is ambiguous"));
            }
        }

        let key_canonical: Vec<String> = spec
            .key
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect();
        let key_set: BTreeSet<String> = key_canonical.iter().cloned().collect();

        for key_name in &key_canonical {
            let Some(col) = col_by_canonical.get(key_name) else {
                return Err(AdapterError::schema("SQLite key column does not exist"));
            };
            validate_projected_column(col)?;
        }

        let key_constraint = verify_key_constraint(tx, list_entry, &columns, &key_canonical)?;

        let mut select_columns = Vec::new();
        let mut select_index_by_canonical: BTreeMap<String, usize> = BTreeMap::new();
        let mut bindings = Vec::new();

        for (slot, raw_col) in collect_field_specs(spec) {
            let col_canonical = raw_col.to_ascii_lowercase();
            let Some(col) = col_by_canonical.get(&col_canonical) else {
                return Err(AdapterError::schema(
                    "SQLite projected column does not exist",
                ));
            };
            validate_projected_column(col)?;
            match col.declared {
                DeclaredType::Text => {}
                DeclaredType::Integer => {
                    if !slot.allows_integer_key() || !key_set.contains(&col_canonical) {
                        return Err(AdapterError::denied(
                            "SQLite integer column is only permitted for verified key identifiers",
                        ));
                    }
                }
                DeclaredType::Blob | DeclaredType::Unknown => {
                    return Err(AdapterError::denied("SQLite column type is not permitted"));
                }
            }
            let select_index = match select_index_by_canonical.get(&col_canonical) {
                Some(&idx) => idx,
                None => {
                    let idx = select_columns.len();
                    select_columns.push(col.name.clone());
                    select_index_by_canonical.insert(col_canonical.clone(), idx);
                    idx
                }
            };
            bindings.push(ProjectedBinding {
                slot,
                select_index,
                canonical_name: col_canonical,
                declared: col.declared,
                notnull: col.notnull,
            });
        }

        let mut key_columns = Vec::with_capacity(key_canonical.len());
        for key_name in &key_canonical {
            let col = col_by_canonical[key_name];
            let select_index = select_index_by_canonical[key_name];
            key_columns.push((select_index, key_name.clone(), col.declared));
        }

        planned.push(PlannedTable {
            db_name: object.name.clone(),
            canonical_name: canonical,
            without_rowid: list_entry.without_rowid,
            strict: list_entry.strict,
            key_constraint,
            select_columns,
            key_columns,
            bindings,
        });
    }

    Ok(planned)
}

fn validate_projected_column(column: &ColumnMeta) -> Result<(), AdapterError> {
    if !is_sql_name(&column.name) {
        return Err(AdapterError::schema("SQLite column name is invalid"));
    }
    if is_denied_sqlite_name(&column.name) {
        return Err(AdapterError::new(
            IssueCode::Sensitive,
            "SQLite column is denied by credential policy",
        ));
    }
    if column.hidden != 0 {
        return Err(AdapterError::denied(
            "Generated or virtual SQLite column is not allowed",
        ));
    }
    match column.declared {
        DeclaredType::Text | DeclaredType::Integer => Ok(()),
        DeclaredType::Blob => Err(AdapterError::denied("SQLite BLOB column is not allowed")),
        DeclaredType::Unknown => Err(AdapterError::denied(
            "SQLite column has an unverified declared type",
        )),
    }
}

fn verify_key_constraint(
    tx: &Transaction<'_>,
    table: &TableListEntry,
    columns: &[ColumnMeta],
    key_canonical: &[String],
) -> Result<KeyConstraint, AdapterError> {
    let col_by_canonical: BTreeMap<String, &ColumnMeta> = columns
        .iter()
        .map(|col| (col.name.to_ascii_lowercase(), col))
        .collect();
    let key_set: BTreeSet<String> = key_canonical.iter().cloned().collect();

    let pk_columns: Vec<&ColumnMeta> = columns.iter().filter(|col| col.pk > 0).collect();
    let pk_set: BTreeSet<String> = pk_columns
        .iter()
        .map(|col| col.name.to_ascii_lowercase())
        .collect();

    let is_rowid_alias_pk = !table.without_rowid
        && pk_columns.len() == 1
        && pk_columns[0].hidden == 0
        && pk_columns[0]
            .raw_type
            .trim()
            .eq_ignore_ascii_case("INTEGER");

    if !pk_set.is_empty()
        && pk_columns.iter().all(|col| col.hidden == 0)
        && pk_set.is_subset(&key_set)
        && key_set
            .difference(&pk_set)
            .all(|extra| col_by_canonical.get(extra).is_some_and(|col| col.notnull))
    {
        return Ok(KeyConstraint::PrimaryKey);
    }

    let all_key_non_null = key_set.iter().all(|name| {
        col_by_canonical
            .get(name)
            .is_some_and(|col| col.notnull || (is_rowid_alias_pk && pk_set.contains(name)))
    });
    if !all_key_non_null {
        return Err(AdapterError::denied(
            "SQLite key does not satisfy primary key or non-null unique constraint",
        ));
    }

    let mut candidate_indexes = Vec::new();
    tx.pragma(
        Some(DatabaseName::Main),
        "index_list",
        table.name.as_str(),
        |row| {
            let name: String = row.get(1)?;
            let unique: i64 = row.get(2)?;
            let partial: i64 = row.get(4)?;
            if unique != 0 && partial == 0 {
                candidate_indexes.push(name);
            }
            Ok(())
        },
    )
    .map_err(map_sqlite_error)?;

    let col_by_cid: BTreeMap<i64, &ColumnMeta> = columns.iter().map(|col| (col.cid, col)).collect();

    for index_name in candidate_indexes {
        if index_name.contains('\0') {
            continue;
        }
        let mut index_cols = BTreeSet::new();
        let mut valid_index = true;
        tx.pragma(
            Some(DatabaseName::Main),
            "index_xinfo",
            index_name.as_str(),
            |row| {
                let cid: i64 = row.get(1)?;
                let name: Option<String> = row.get(2)?;
                let coll: String = row.get(4)?;
                let is_key: i64 = row.get(5)?;
                if is_key == 0 {
                    return Ok(());
                }
                if cid < 0
                    || !(coll.eq_ignore_ascii_case("BINARY") || coll.eq_ignore_ascii_case("NOCASE"))
                {
                    valid_index = false;
                    return Ok(());
                }
                let Some(col_name) = name else {
                    valid_index = false;
                    return Ok(());
                };
                let Some(meta) = col_by_cid.get(&cid) else {
                    valid_index = false;
                    return Ok(());
                };
                if meta.hidden != 0 || !meta.name.eq_ignore_ascii_case(&col_name) {
                    valid_index = false;
                    return Ok(());
                }
                index_cols.insert(meta.name.to_ascii_lowercase());
                Ok(())
            },
        )
        .map_err(map_sqlite_error)?;

        if valid_index && !index_cols.is_empty() && index_cols.is_subset(&key_set) {
            return Ok(KeyConstraint::UniqueNotNull);
        }
    }

    Err(AdapterError::denied(
        "SQLite key does not satisfy primary key or non-null unique constraint",
    ))
}

fn compute_slice_fingerprint(planned: &[PlannedTable]) -> Result<String, AdapterError> {
    let mut tables = Vec::with_capacity(planned.len());
    for table in planned {
        let key = table
            .key_columns
            .iter()
            .map(|(_, name, declared)| (name.clone(), declared.as_tag()))
            .collect();
        let columns = table
            .bindings
            .iter()
            .map(|binding| {
                (
                    binding.slot.as_tag(),
                    binding.canonical_name.clone(),
                    binding.declared.as_tag(),
                    binding.notnull,
                )
            })
            .collect();
        tables.push(TableFingerprint {
            name: table.canonical_name.clone(),
            without_rowid: table.without_rowid,
            strict: table.strict,
            key_constraint: table.key_constraint.as_tag(),
            key,
            columns,
        });
    }
    tables.sort_by(|left, right| left.name.cmp(&right.name));
    digest_json(&SqliteSliceFingerprint {
        kind: "sqliteSlice:v1",
        tables,
    })
}

fn build_select_sql(table: &PlannedTable) -> Result<String, AdapterError> {
    if !is_sql_name(&table.db_name)
        || table.select_columns.is_empty()
        || table.key_columns.is_empty()
    {
        return Err(AdapterError::schema("SQLite projection plan is invalid"));
    }
    let mut columns = Vec::with_capacity(table.select_columns.len());
    for column in &table.select_columns {
        if !is_sql_name(column) {
            return Err(AdapterError::schema(
                "SQLite projected column name is invalid",
            ));
        }
        columns.push(format!("\"{column}\""));
    }
    let mut order_by = Vec::with_capacity(table.key_columns.len());
    for &(select_index, _, _) in &table.key_columns {
        let col_name = &table.select_columns[select_index];
        order_by.push(format!("\"{col_name}\" ASC"));
    }
    Ok(format!(
        "SELECT {} FROM main.\"{}\" ORDER BY {}",
        columns.join(", "),
        table.db_name,
        order_by.join(", ")
    ))
}

fn decode_field_value(
    value: ValueRef<'_>,
    declared: DeclaredType,
    slot: FieldSlot,
) -> Result<Option<String>, AdapterError> {
    match (declared, value) {
        (_, ValueRef::Blob(_)) => Err(AdapterError::denied(
            "SQLite projected value is an opaque blob",
        )),
        (_, ValueRef::Real(_)) => Err(AdapterError::denied(
            "SQLite projected value has unsupported numeric type",
        )),
        (DeclaredType::Text, ValueRef::Null) => {
            if slot.is_required() {
                Err(AdapterError::schema("Required SQLite field is null"))
            } else {
                Ok(None)
            }
        }
        (DeclaredType::Text, ValueRef::Text(bytes)) => {
            let text = std::str::from_utf8(bytes).map_err(|_| {
                AdapterError::new(
                    IssueCode::UnsupportedFormat,
                    "SQLite text value is not valid UTF-8",
                )
            })?;
            if slot.is_identifier() && text.contains('\0') {
                return Err(AdapterError::schema(
                    "SQLite identifier value contains a NUL byte",
                ));
            }
            Ok(Some(text.to_owned()))
        }
        (DeclaredType::Text, ValueRef::Integer(_)) => Err(AdapterError::denied(
            "SQLite text column contained an integer value",
        )),
        (DeclaredType::Integer, ValueRef::Integer(number)) => Ok(Some(number.to_string())),
        (DeclaredType::Integer, ValueRef::Null) => {
            Err(AdapterError::schema("SQLite integer key value is null"))
        }
        (DeclaredType::Integer, ValueRef::Text(_)) => Err(AdapterError::denied(
            "SQLite integer column contained a text value",
        )),
        (DeclaredType::Blob | DeclaredType::Unknown, _) => {
            Err(AdapterError::denied("SQLite column type is not permitted"))
        }
    }
}

fn decode_key_value(
    value: ValueRef<'_>,
    declared: DeclaredType,
) -> Result<TypedKeyValue, AdapterError> {
    match (declared, value) {
        (DeclaredType::Integer, ValueRef::Integer(number)) => Ok(TypedKeyValue::Integer(number)),
        (DeclaredType::Text, ValueRef::Text(bytes)) => {
            let text = std::str::from_utf8(bytes).map_err(|_| {
                AdapterError::new(
                    IssueCode::UnsupportedFormat,
                    "SQLite key value is not valid UTF-8",
                )
            })?;
            if text.is_empty() || text.contains('\0') {
                return Err(AdapterError::schema("SQLite text key value is invalid"));
            }
            Ok(TypedKeyValue::Text(text.to_owned()))
        }
        (_, ValueRef::Null) => Err(AdapterError::schema("SQLite key value is null")),
        (_, ValueRef::Blob(_)) => Err(AdapterError::denied("SQLite key value is an opaque blob")),
        _ => Err(AdapterError::denied("SQLite key value type mismatch")),
    }
}

fn assign_field_slot(
    fields: &mut LogicalFields,
    slot: FieldSlot,
    value: Option<String>,
) -> Result<(), AdapterError> {
    match slot {
        FieldSlot::Id => fields.id = value,
        FieldSlot::SessionId => {
            fields.session_id =
                value.ok_or_else(|| AdapterError::schema("Required SQLite sessionId is null"))?;
        }
        FieldSlot::Role => fields.role = value,
        FieldSlot::Text => {
            fields.text =
                value.ok_or_else(|| AdapterError::schema("Required SQLite text is null"))?;
        }
        FieldSlot::Timestamp => fields.timestamp = value,
        FieldSlot::ParentSessionId => fields.parent_session_id = value,
        FieldSlot::TaskId => fields.task_id = value,
        FieldSlot::ArtifactId => fields.artifact_id = value,
    }
    Ok(())
}

fn classify_declared_type(raw: &str) -> DeclaredType {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return DeclaredType::Unknown;
    }
    let normalized = trimmed
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase();
    let base = strip_numeric_type_params(&normalized);
    if ["BLOB", "BINARY", "BYTEA", "BYTES", "RAW", "IMAGE"]
        .iter()
        .any(|marker| base.contains(marker))
    {
        return DeclaredType::Blob;
    }
    match base {
        "TEXT" | "CLOB" | "VARCHAR" | "NVARCHAR" | "CHAR" | "NCHAR" | "CHARACTER"
        | "VARYING CHARACTER" | "CHARACTER VARYING" | "NATIVE CHARACTER" => DeclaredType::Text,
        "INTEGER" | "INT" | "TINYINT" | "SMALLINT" | "MEDIUMINT" | "BIGINT"
        | "UNSIGNED BIG INT" | "INT2" | "INT8" => DeclaredType::Integer,
        _ => DeclaredType::Unknown,
    }
}

fn strip_numeric_type_params(value: &str) -> &str {
    let Some(open) = value.find('(') else {
        return value;
    };
    if !value.ends_with(')') {
        return value;
    }
    let inner = &value[open + 1..value.len() - 1];
    let valid_params = !inner.is_empty()
        && inner
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b',' | b' '));
    if valid_params {
        value[..open].trim_end()
    } else {
        value
    }
}

fn is_sql_name(value: &str) -> bool {
    let mut bytes = value.bytes();
    value.len() <= 128
        && bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn is_internal_sqlite_name(value: &str) -> bool {
    value.to_ascii_lowercase().starts_with("sqlite_")
}

fn is_denied_sqlite_name(value: &str) -> bool {
    if is_sensitive_name(value) {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    [
        "oauth",
        "passwd",
        "passphrase",
        "login",
        "keychain",
        "bearer",
        "jwt",
        "privatekey",
        "session_key",
        "access_key",
        "refresh_key",
        "signing_key",
        "master_key",
        "encryption_key",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn is_virtual_table_ddl(sql: &str) -> bool {
    let mut tokens = sql.split_whitespace();
    matches!(
        (
            tokens.next().map(str::to_ascii_uppercase).as_deref(),
            tokens.next().map(str::to_ascii_uppercase).as_deref(),
        ),
        (Some("CREATE"), Some("VIRTUAL"))
    )
}

fn check_deadline(started: Instant, max_duration: Duration) -> Result<(), AdapterError> {
    if started.elapsed() >= max_duration {
        return Err(AdapterError::limit(
            "SQLite operation reached its time limit",
        ));
    }
    Ok(())
}

fn push_bounded_issue(
    issues: &mut Vec<Issue>,
    code: IssueCode,
    severity: Severity,
    message: &'static str,
    source_id: &str,
) {
    if issues.len() >= MAX_ISSUES {
        if let Some(last) = issues.last_mut() {
            last.code = IssueCode::Limit;
            last.severity = Severity::Warning;
            last.message = "Diagnostic list reached its maximum size".to_owned();
        }
        return;
    }
    issues.push(Issue {
        code,
        severity,
        message: message.to_owned(),
        pointer: None,
        source_id: is_slug(source_id).then(|| source_id.to_owned()),
    });
}

fn map_sqlite_error(error: rusqlite::Error) -> AdapterError {
    match error {
        rusqlite::Error::SqliteFailure(err, _) => match err.code {
            ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked => {
                AdapterError::new(IssueCode::Busy, "SQLite database is busy")
            }
            ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt => AdapterError::new(
                IssueCode::UnsupportedFormat,
                "SQLite database format is unsupported or corrupted",
            ),
            ErrorCode::CannotOpen | ErrorCode::PermissionDenied => {
                AdapterError::path("SQLite database cannot be opened read-only")
            }
            ErrorCode::AuthorizationForStatementDenied => {
                AdapterError::denied("SQLite statement is not permitted")
            }
            ErrorCode::SchemaChanged => AdapterError::new(
                IssueCode::FingerprintChanged,
                "SQLite schema changed during read",
            ),
            ErrorCode::TooBig => AdapterError::limit("SQLite value exceeds size limit"),
            ErrorCode::OperationInterrupted | ErrorCode::OperationAborted => {
                AdapterError::limit("SQLite read reached its time limit")
            }
            ErrorCode::ReadOnly
            | ErrorCode::SystemIoFailure
            | ErrorCode::FileLockingProtocolFailed => {
                AdapterError::unavailable("SQLite database is temporarily unavailable")
            }
            _ => AdapterError::unavailable("SQLite read failed"),
        },
        rusqlite::Error::Utf8Error(_) => AdapterError::new(
            IssueCode::UnsupportedFormat,
            "SQLite text value is not valid UTF-8",
        ),
        rusqlite::Error::NulError(_) | rusqlite::Error::InvalidPath(_) => {
            AdapterError::path("SQLite path is invalid")
        }
        _ => AdapterError::unavailable("SQLite read failed"),
    }
}

#[cfg(test)]
mod tests;
