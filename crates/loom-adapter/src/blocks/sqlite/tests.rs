use super::*;
use crate::FieldMap;

fn chat_table_spec() -> TableSpec {
    TableSpec {
        name: "chat_event".to_owned(),
        key: vec!["event_id".to_owned()],
        columns: FieldMap {
            id: Some("event_id".to_owned()),
            session_id: "thread_id".to_owned(),
            role: Some("role".to_owned()),
            text: "body_text".to_owned(),
            timestamp: Some("recorded_at".to_owned()),
            parent_session_id: Some("parent_thread_id".to_owned()),
            task_id: Some("task_ref".to_owned()),
            artifact_id: Some("artifact_ref".to_owned()),
        },
    }
}

fn create_mixed_demo_db(path: &Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE platform_credentials (
            account_id INTEGER PRIMARY KEY,
            auth_token TEXT NOT NULL,
            cookie_blob BLOB NOT NULL
        );
        INSERT INTO platform_credentials VALUES (1, 'SYNTHETIC_PLATFORM_TOKEN_DO_NOT_LEAK', X'DEADBEEF');
        CREATE TABLE chat_event (
            event_id INTEGER PRIMARY KEY,
            thread_id TEXT NOT NULL,
            role TEXT,
            body_text TEXT NOT NULL,
            recorded_at TEXT,
            parent_thread_id TEXT,
            task_ref TEXT,
            artifact_ref TEXT,
            internal_auth TEXT,
            opaque_payload BLOB
        );
        INSERT INTO chat_event VALUES (
            20, 'thread-alpha', 'assistant', 'synthetic reply text',
            '2026-01-02T03:04:05Z', 'thread-root', 'task-01', 'artifact-01',
            'SYNTHETIC_INTERNAL_AUTH_SECRET', X'CAFEBABE'
        );
        INSERT INTO chat_event VALUES (
            10, 'thread-alpha', 'user', 'synthetic prompt text',
            '2026-01-02T03:04:00Z', NULL, NULL, NULL,
            'SYNTHETIC_INTERNAL_AUTH_SECOND', X'01020304'
        );",
    )
    .unwrap();
}

#[test]
fn mixed_db_projects_allowlist_only_and_never_leaks_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("demo-chat.sqlite");
    create_mixed_demo_db(&db_path);

    let limits = ScanLimits::default();
    let result = SqliteSliceBlock::collect(
        &db_path,
        "transcript",
        &[chat_table_spec()],
        &limits,
        SqliteReadMode::Direct,
    )
    .unwrap();

    assert!(result.complete);
    assert!(result.issues.is_empty());
    assert_eq!(result.records.len(), 2);
    assert_eq!(result.records[0].text, "synthetic prompt text");
    assert_eq!(result.records[1].text, "synthetic reply text");
    assert_eq!(
        result.records[1].parent_session_id.as_deref(),
        Some("thread-root")
    );
    assert_eq!(result.records[1].task_id.as_deref(), Some("task-01"));
    assert_eq!(
        result.records[1].artifact_id.as_deref(),
        Some("artifact-01")
    );
    assert!(result.fingerprint.starts_with("sha256:"));

    let serialized = serde_json::to_string(&result.records).unwrap();
    for forbidden in [
        "platform_credentials",
        "SYNTHETIC_PLATFORM_TOKEN_DO_NOT_LEAK",
        "internal_auth",
        "SYNTHETIC_INTERNAL_AUTH_SECRET",
        "SYNTHETIC_INTERNAL_AUTH_SECOND",
        "opaque_payload",
        "DEADBEEF",
        "CAFEBABE",
    ] {
        assert!(!serialized.contains(forbidden));
    }

    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch("ALTER TABLE chat_event ADD COLUMN unprojected_note TEXT;")
        .unwrap();
    drop(conn);

    let after_extra_col = SqliteSliceBlock::collect(
        &db_path,
        "transcript",
        &[chat_table_spec()],
        &limits,
        SqliteReadMode::Direct,
    )
    .unwrap();
    assert_eq!(after_extra_col.fingerprint, result.fingerprint);
    assert_eq!(after_extra_col.records, result.records);
}

#[test]
fn denies_sensitive_tables_columns_blobs_generated_and_unknown_types() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("demo-chat.sqlite");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE platform_credentials (
            id INTEGER PRIMARY KEY,
            session_id TEXT NOT NULL,
            body TEXT NOT NULL
        );
        CREATE TABLE events (
            id INTEGER PRIMARY KEY,
            session_id TEXT NOT NULL,
            body TEXT NOT NULL,
            internal_auth TEXT,
            raw_blob BLOB,
            untyped_col,
            float_col REAL,
            virt_col TEXT GENERATED ALWAYS AS (body || 'x') VIRTUAL,
            stored_col TEXT GENERATED ALWAYS AS (body || 'y') STORED
        );
        INSERT INTO events(id, session_id, body, internal_auth, raw_blob, untyped_col, float_col)
        VALUES (1, 'sess-1', 'synthetic', 'SYNTHETIC_AUTH', X'0102', 'plain', 1.5);",
    )
    .unwrap();
    drop(conn);

    let limits = ScanLimits::default();
    let cred_table = TableSpec {
        name: "platform_credentials".to_owned(),
        key: vec!["id".to_owned()],
        columns: FieldMap {
            id: Some("id".to_owned()),
            session_id: "session_id".to_owned(),
            role: None,
            text: "body".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        },
    };
    let err = SqliteSliceBlock::collect(
        &db_path,
        "transcript",
        &[cred_table],
        &limits,
        SqliteReadMode::Direct,
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::Sensitive);
    assert!(!err.to_string().contains("platform_credentials"));

    for (col, expected_code) in [
        ("internal_auth", IssueCode::Sensitive),
        ("raw_blob", IssueCode::Denied),
        ("untyped_col", IssueCode::Denied),
        ("float_col", IssueCode::Denied),
        ("virt_col", IssueCode::Denied),
        ("stored_col", IssueCode::Denied),
    ] {
        let spec = TableSpec {
            name: "events".to_owned(),
            key: vec!["id".to_owned()],
            columns: FieldMap {
                id: Some("id".to_owned()),
                session_id: "session_id".to_owned(),
                role: None,
                text: col.to_owned(),
                timestamp: None,
                parent_session_id: None,
                task_id: None,
                artifact_id: None,
            },
        };
        let err = SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[spec],
            &limits,
            SqliteReadMode::Direct,
        )
        .unwrap_err();
        assert_eq!(err.code, expected_code, "column {col}");
        assert!(!err.to_string().contains(col));
    }
}

#[test]
fn rejects_views_virtual_tables_shadow_tables_and_case_aliases() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("objects.sqlite");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE base_events (
            event_id INTEGER PRIMARY KEY,
            thread_id TEXT NOT NULL,
            body_text TEXT NOT NULL
        );
        CREATE VIEW event_view AS SELECT event_id, thread_id, body_text FROM base_events;
        CREATE VIRTUAL TABLE search_vtab USING fts5(thread_id, body_text);",
    )
    .unwrap();
    drop(conn);

    let limits = ScanLimits::default();
    let view_spec = TableSpec {
        name: "event_view".to_owned(),
        key: vec!["event_id".to_owned()],
        columns: FieldMap {
            id: Some("event_id".to_owned()),
            session_id: "thread_id".to_owned(),
            role: None,
            text: "body_text".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        },
    };
    assert_eq!(
        SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[view_spec],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Denied
    );

    let vtab_spec = TableSpec {
        name: "search_vtab".to_owned(),
        key: vec!["thread_id".to_owned()],
        columns: FieldMap {
            id: None,
            session_id: "thread_id".to_owned(),
            role: None,
            text: "body_text".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        },
    };
    assert_eq!(
        SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[vtab_spec],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Denied
    );

    let shadow_spec = TableSpec {
        name: "search_vtab_config".to_owned(),
        key: vec!["k".to_owned()],
        columns: FieldMap {
            id: None,
            session_id: "k".to_owned(),
            role: None,
            text: "v".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        },
    };
    assert_eq!(
        SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[shadow_spec],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Denied
    );

    let t1 = TableSpec {
        name: "base_events".to_owned(),
        key: vec!["event_id".to_owned()],
        columns: FieldMap {
            id: Some("event_id".to_owned()),
            session_id: "thread_id".to_owned(),
            role: None,
            text: "body_text".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        },
    };
    let mut t2 = t1.clone();
    t2.name = "BASE_EVENTS".to_owned();
    assert_eq!(
        SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[t1, t2],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Schema
    );
}

#[test]
fn enforces_key_constraints_and_typed_derived_ids() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("constraints.sqlite");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE no_key (k TEXT NOT NULL, sid TEXT NOT NULL, body TEXT NOT NULL);
        CREATE TABLE nullable_unique (k TEXT UNIQUE, sid TEXT NOT NULL, body TEXT NOT NULL);
        CREATE TABLE partial_unique (k TEXT NOT NULL, sid TEXT NOT NULL, body TEXT NOT NULL);
        CREATE UNIQUE INDEX idx_partial ON partial_unique(k) WHERE body != '';
        CREATE TABLE expr_unique (k TEXT NOT NULL, sid TEXT NOT NULL, body TEXT NOT NULL);
        CREATE UNIQUE INDEX idx_expr ON expr_unique(lower(k));
        CREATE TABLE valid_unique (k TEXT NOT NULL UNIQUE, sid TEXT NOT NULL, body TEXT NOT NULL);
        INSERT INTO valid_unique VALUES ('key-1', 'sess-1', 'synthetic unique');
        CREATE TABLE comp_pk (
            sid TEXT NOT NULL,
            seq INTEGER NOT NULL,
            body TEXT NOT NULL,
            PRIMARY KEY (sid, seq)
        ) WITHOUT ROWID;
        INSERT INTO comp_pk VALUES ('sess-1', 1, 'first');
        CREATE TABLE text_pk (
            sid TEXT NOT NULL,
            seq TEXT NOT NULL,
            body TEXT NOT NULL,
            PRIMARY KEY (sid, seq)
        ) STRICT;
        INSERT INTO text_pk VALUES ('sess-1', '1', 'first');",
    )
    .unwrap();
    drop(conn);

    let limits = ScanLimits::default();
    for bad_table in ["no_key", "nullable_unique", "partial_unique", "expr_unique"] {
        let spec = TableSpec {
            name: bad_table.to_owned(),
            key: vec!["k".to_owned()],
            columns: FieldMap {
                id: Some("k".to_owned()),
                session_id: "sid".to_owned(),
                role: None,
                text: "body".to_owned(),
                timestamp: None,
                parent_session_id: None,
                task_id: None,
                artifact_id: None,
            },
        };
        assert_eq!(
            SqliteSliceBlock::collect(
                &db_path,
                "transcript",
                &[spec],
                &limits,
                SqliteReadMode::Direct
            )
            .unwrap_err()
            .code,
            IssueCode::Denied,
            "table {bad_table}"
        );
    }

    let subset_pk = TableSpec {
        name: "comp_pk".to_owned(),
        key: vec!["sid".to_owned()],
        columns: FieldMap {
            id: None,
            session_id: "sid".to_owned(),
            role: None,
            text: "body".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        },
    };
    assert_eq!(
        SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[subset_pk],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Denied
    );

    let unprojected_key = TableSpec {
        name: "valid_unique".to_owned(),
        key: vec!["k".to_owned()],
        columns: FieldMap {
            id: None,
            session_id: "sid".to_owned(),
            role: None,
            text: "body".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        },
    };
    assert_eq!(
        SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[unprojected_key],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Schema
    );

    let valid_u = TableSpec {
        name: "valid_unique".to_owned(),
        key: vec!["k".to_owned()],
        columns: FieldMap {
            id: None,
            session_id: "sid".to_owned(),
            role: None,
            text: "body".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: Some("k".to_owned()),
            artifact_id: None,
        },
    };
    let u_res = SqliteSliceBlock::collect(
        &db_path,
        "transcript",
        &[valid_u],
        &limits,
        SqliteReadMode::Direct,
    )
    .unwrap();
    assert_eq!(u_res.records.len(), 1);
    assert!(u_res.records[0].record_id.starts_with("sha256:"));

    let int_comp = TableSpec {
        name: "comp_pk".to_owned(),
        key: vec!["sid".to_owned(), "seq".to_owned()],
        columns: FieldMap {
            id: None,
            session_id: "sid".to_owned(),
            role: None,
            text: "body".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: Some("seq".to_owned()),
            artifact_id: None,
        },
    };
    let text_comp = TableSpec {
        name: "text_pk".to_owned(),
        key: vec!["sid".to_owned(), "seq".to_owned()],
        columns: FieldMap {
            id: None,
            session_id: "sid".to_owned(),
            role: None,
            text: "body".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: Some("seq".to_owned()),
            artifact_id: None,
        },
    };
    let r_int = SqliteSliceBlock::collect(
        &db_path,
        "transcript",
        &[int_comp],
        &limits,
        SqliteReadMode::Direct,
    )
    .unwrap();
    let r_text = SqliteSliceBlock::collect(
        &db_path,
        "transcript",
        &[text_comp],
        &limits,
        SqliteReadMode::Direct,
    )
    .unwrap();
    assert_eq!(r_int.records[0].task_id.as_deref(), Some("1"));
    assert_ne!(r_int.records[0].record_id, r_text.records[0].record_id);
}

#[test]
fn runtime_blob_smuggling_and_invalid_values_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("runtime.sqlite");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE smuggled_blob (id INTEGER PRIMARY KEY, sid TEXT NOT NULL, body TEXT NOT NULL);
        INSERT INTO smuggled_blob VALUES (1, 'sess-1', X'DEADBEEF');
        CREATE TABLE smuggled_text_in_int (id INT NOT NULL UNIQUE, sid TEXT NOT NULL, body TEXT NOT NULL);
        INSERT INTO smuggled_text_in_int VALUES ('non-numeric', 'sess-1', 'synthetic');
        CREATE TABLE int_body (id INTEGER PRIMARY KEY, sid TEXT NOT NULL, body INTEGER NOT NULL);
        INSERT INTO int_body VALUES (1, 'sess-1', 42);
        CREATE TABLE bad_role (id INTEGER PRIMARY KEY, sid TEXT NOT NULL, role TEXT, body TEXT NOT NULL);
        INSERT INTO bad_role VALUES (1, 'sess-1', 'superuser', 'synthetic');
        CREATE TABLE bad_time (id INTEGER PRIMARY KEY, sid TEXT NOT NULL, ts TEXT, body TEXT NOT NULL);
        INSERT INTO bad_time VALUES (1, 'sess-1', 'not-a-timestamp', 'synthetic');
        CREATE TABLE null_pk (id TEXT PRIMARY KEY, sid TEXT NOT NULL, body TEXT NOT NULL);
        INSERT INTO null_pk VALUES (NULL, 'sess-1', 'synthetic');",
    )
    .unwrap();
    drop(conn);

    let limits = ScanLimits::default();
    let make = |name: &str, role: Option<&str>, ts: Option<&str>| TableSpec {
        name: name.to_owned(),
        key: vec!["id".to_owned()],
        columns: FieldMap {
            id: Some("id".to_owned()),
            session_id: "sid".to_owned(),
            role: role.map(str::to_owned),
            text: "body".to_owned(),
            timestamp: ts.map(str::to_owned),
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        },
    };

    assert_eq!(
        SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[make("smuggled_blob", None, None)],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Denied
    );
    assert_eq!(
        SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[make("smuggled_text_in_int", None, None)],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Denied
    );
    assert_eq!(
        SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[make("int_body", None, None)],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Denied
    );
    assert_eq!(
        SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[make("bad_role", Some("role"), None)],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Schema
    );
    assert_eq!(
        SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[make("bad_time", None, Some("ts"))],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Schema
    );
    assert_eq!(
        SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            &[make("null_pk", None, None)],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Schema
    );
}

#[test]
fn online_backup_allows_only_fully_classified_sources_and_blocks_mixed() {
    let dir = tempfile::tempdir().unwrap();
    let clean_path = dir.path().join("clean.sqlite");
    let conn = Connection::open(&clean_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE chat_event (
            event_id INTEGER PRIMARY KEY AUTOINCREMENT,
            thread_id TEXT NOT NULL,
            body_text TEXT NOT NULL,
            recorded_at TEXT
        );
        INSERT INTO chat_event(thread_id, body_text, recorded_at)
        VALUES ('thread-1', 'synthetic clean entry', '2026-01-02T03:04:05Z');",
    )
    .unwrap();
    drop(conn);

    let spec = TableSpec {
        name: "chat_event".to_owned(),
        key: vec!["event_id".to_owned()],
        columns: FieldMap {
            id: Some("event_id".to_owned()),
            session_id: "thread_id".to_owned(),
            role: None,
            text: "body_text".to_owned(),
            timestamp: Some("recorded_at".to_owned()),
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        },
    };
    let limits = ScanLimits::default();
    let direct = SqliteSliceBlock::collect(
        &clean_path,
        "transcript",
        std::slice::from_ref(&spec),
        &limits,
        SqliteReadMode::Direct,
    )
    .unwrap();
    let backed_up = SqliteSliceBlock::collect(
        &clean_path,
        "transcript",
        std::slice::from_ref(&spec),
        &limits,
        SqliteReadMode::OnlineBackup,
    )
    .unwrap();
    assert_eq!(direct.records, backed_up.records);
    assert_eq!(direct.fingerprint, backed_up.fingerprint);

    let conn = Connection::open(&clean_path).unwrap();
    conn.execute_batch("ALTER TABLE chat_event ADD COLUMN extra_unclassified TEXT;")
        .unwrap();
    drop(conn);
    assert_eq!(
        SqliteSliceBlock::collect(
            &clean_path,
            "transcript",
            std::slice::from_ref(&spec),
            &limits,
            SqliteReadMode::OnlineBackup
        )
        .unwrap_err()
        .code,
        IssueCode::Denied
    );

    let mixed_path = dir.path().join("mixed.sqlite");
    create_mixed_demo_db(&mixed_path);
    assert_eq!(
        SqliteSliceBlock::collect(
            &mixed_path,
            "transcript",
            &[chat_table_spec()],
            &limits,
            SqliteReadMode::OnlineBackup
        )
        .unwrap_err()
        .code,
        IssueCode::Sensitive
    );
}

#[test]
fn wal_companions_prevent_side_effects_and_enforce_aggregate_limits() {
    let dir = tempfile::tempdir().unwrap();
    let wal_db = dir.path().join("live-wal.sqlite");
    let writer = Connection::open(&wal_db).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode = WAL;
            CREATE TABLE chat_event (
                event_id INTEGER PRIMARY KEY,
                thread_id TEXT NOT NULL,
                body_text TEXT NOT NULL
            );
            INSERT INTO chat_event VALUES (1, 'thread-wal', 'synthetic wal record');",
        )
        .unwrap();

    let spec = TableSpec {
        name: "chat_event".to_owned(),
        key: vec!["event_id".to_owned()],
        columns: FieldMap {
            id: Some("event_id".to_owned()),
            session_id: "thread_id".to_owned(),
            role: None,
            text: "body_text".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        },
    };
    let limits = ScanLimits::default();
    let live_direct = SqliteSliceBlock::collect(
        &wal_db,
        "transcript",
        std::slice::from_ref(&spec),
        &limits,
        SqliteReadMode::Direct,
    )
    .unwrap();
    let live_backup = SqliteSliceBlock::collect(
        &wal_db,
        "transcript",
        std::slice::from_ref(&spec),
        &limits,
        SqliteReadMode::OnlineBackup,
    )
    .unwrap();
    assert_eq!(live_direct.records.len(), 1);
    assert_eq!(live_direct.records, live_backup.records);
    assert_eq!(live_direct.fingerprint, live_backup.fingerprint);

    let main_len = fs::metadata(&wal_db).unwrap().len();
    let wal_path = PathBuf::from(format!("{}-wal", wal_db.display()));
    let shm_path = PathBuf::from(format!("{}-shm", wal_db.display()));
    let wal_len = fs::metadata(&wal_path).unwrap().len();
    let shm_len = fs::metadata(&shm_path).unwrap().len();
    let max_individual = main_len.max(wal_len).max(shm_len);
    let aggregate = main_len + wal_len + shm_len;
    if aggregate > max_individual {
        let tight_limits = ScanLimits {
            max_file_bytes: max_individual,
            max_total_bytes: aggregate.saturating_sub(1),
            ..ScanLimits::default()
        };
        assert_eq!(
            SqliteSliceBlock::collect(
                &wal_db,
                "transcript",
                std::slice::from_ref(&spec),
                &tight_limits,
                SqliteReadMode::Direct
            )
            .unwrap_err()
            .code,
            IssueCode::Limit
        );
    }

    drop(writer);
    assert!(!wal_path.exists());
    assert!(!shm_path.exists());
    assert_eq!(
        SqliteSliceBlock::collect(
            &wal_db,
            "transcript",
            &[spec],
            &limits,
            SqliteReadMode::Direct
        )
        .unwrap_err()
        .code,
        IssueCode::Unavailable
    );
    assert_eq!(
        inspect_sqlite(&wal_db, &limits).unwrap_err().code,
        IssueCode::Unavailable
    );
    assert!(!wal_path.exists());
    assert!(!shm_path.exists());
}

#[test]
fn large_integer_keys_do_not_collide_under_jcs() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("bigint-keys.sqlite");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE int_events (
            seq INTEGER PRIMARY KEY,
            sid TEXT NOT NULL,
            body TEXT NOT NULL
        );
        INSERT INTO int_events VALUES (9007199254740992, 'sess-big', 'same');
        INSERT INTO int_events VALUES (9007199254740993, 'sess-big', 'same');
        CREATE TABLE text_events (
            seq TEXT PRIMARY KEY NOT NULL,
            sid TEXT NOT NULL,
            body TEXT NOT NULL
        );
        INSERT INTO text_events VALUES ('9007199254740993', 'sess-big', 'same');",
    )
    .unwrap();
    drop(conn);

    let limits = ScanLimits::default();
    let int_spec = TableSpec {
        name: "int_events".to_owned(),
        key: vec!["seq".to_owned()],
        columns: FieldMap {
            id: None,
            session_id: "sid".to_owned(),
            role: None,
            text: "body".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: Some("seq".to_owned()),
            artifact_id: None,
        },
    };
    let res = SqliteSliceBlock::collect(
        &db_path,
        "transcript",
        &[int_spec],
        &limits,
        SqliteReadMode::Direct,
    )
    .unwrap();
    assert_eq!(res.records.len(), 2);
    assert_ne!(res.records[0].record_id, res.records[1].record_id);
    assert_eq!(res.records[0].task_id.as_deref(), Some("9007199254740992"));
    assert_eq!(res.records[1].task_id.as_deref(), Some("9007199254740993"));

    let text_spec = TableSpec {
        name: "text_events".to_owned(),
        key: vec!["seq".to_owned()],
        columns: FieldMap {
            id: None,
            session_id: "sid".to_owned(),
            role: None,
            text: "body".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: Some("seq".to_owned()),
            artifact_id: None,
        },
    };
    let text_res = SqliteSliceBlock::collect(
        &db_path,
        "transcript",
        &[text_spec],
        &limits,
        SqliteReadMode::Direct,
    )
    .unwrap();
    assert_ne!(res.records[1].record_id, text_res.records[0].record_id);
}

#[test]
fn busy_lock_returns_busy_and_bounds_mark_partial() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("busy.sqlite");
    let mut locker = Connection::open(&db_path).unwrap();
    locker
        .execute_batch(
            "CREATE TABLE chat_event (
                event_id INTEGER PRIMARY KEY,
                thread_id TEXT NOT NULL,
                body_text TEXT NOT NULL
            );
            INSERT INTO chat_event VALUES (1, 's1', 'short');
            INSERT INTO chat_event VALUES (2, 's1', 'xxxxxxxxxxxxxxxxxxxxxxxxxxxx');
            INSERT INTO chat_event VALUES (3, 's1', 'ok');",
        )
        .unwrap();

    let spec = TableSpec {
        name: "chat_event".to_owned(),
        key: vec!["event_id".to_owned()],
        columns: FieldMap {
            id: Some("event_id".to_owned()),
            session_id: "thread_id".to_owned(),
            role: None,
            text: "body_text".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        },
    };

    {
        let _tx = locker
            .transaction_with_behavior(TransactionBehavior::Exclusive)
            .unwrap();
        let fast_limits = ScanLimits {
            max_duration: Duration::from_millis(20),
            ..ScanLimits::default()
        };
        let err = SqliteSliceBlock::collect(
            &db_path,
            "transcript",
            std::slice::from_ref(&spec),
            &fast_limits,
            SqliteReadMode::Direct,
        )
        .unwrap_err();
        assert_eq!(err.code, IssueCode::Busy);
    }

    let small_record_limits = ScanLimits {
        max_record_bytes: 12,
        ..ScanLimits::default()
    };
    let partial = SqliteSliceBlock::collect(
        &db_path,
        "transcript",
        std::slice::from_ref(&spec),
        &small_record_limits,
        SqliteReadMode::Direct,
    )
    .unwrap();
    assert!(!partial.complete);
    assert_eq!(partial.records.len(), 2);
    assert_eq!(partial.issues[0].code, IssueCode::Limit);

    let one_record_limits = ScanLimits {
        max_records: 1,
        ..ScanLimits::default()
    };
    let truncated = SqliteSliceBlock::collect(
        &db_path,
        "transcript",
        &[spec],
        &one_record_limits,
        SqliteReadMode::Direct,
    )
    .unwrap();
    assert!(!truncated.complete);
    assert_eq!(truncated.records.len(), 1);
    assert_eq!(truncated.issues[0].code, IssueCode::Limit);
}

#[test]
fn inspects_sqlite_with_privacy_and_rejects_bad_files_and_sidecars() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("inspect.sqlite");
    create_mixed_demo_db(&db_path);
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE VIEW secret_view AS SELECT event_id FROM chat_event;
        CREATE TABLE extra_types (
            id INTEGER PRIMARY KEY,
            gen_col TEXT GENERATED ALWAYS AS ('a') VIRTUAL,
            raw_col
        );",
    )
    .unwrap();
    drop(conn);

    let inspection = inspect_sqlite(&db_path, &ScanLimits::default()).unwrap();
    assert_eq!(inspection.ordinary_tables, 2);
    assert_eq!(inspection.safe_columns, 9);
    assert!(inspection.denied_categories.contains("platform_login"));
    assert!(inspection.denied_categories.contains("unknown_blob"));
    assert!(inspection.denied_categories.contains("generated_column"));
    assert!(inspection.denied_categories.contains("unverified_type"));
    assert!(inspection.denied_categories.contains("unsafe_sql_object"));
    assert!(inspection.fingerprint.starts_with("sha256:"));
    for category in &inspection.denied_categories {
        assert!(!category.contains("platform_credentials"));
        assert!(!category.contains("internal_auth"));
        assert!(!category.contains("secret_view"));
    }

    let fake_path = dir.path().join("not-a-db.sqlite");
    fs::write(&fake_path, b"not a sqlite file").unwrap();
    assert_eq!(
        inspect_sqlite(&fake_path, &ScanLimits::default())
            .unwrap_err()
            .code,
        IssueCode::UnsupportedFormat
    );

    let cred_file = dir.path().join("cookies.sqlite");
    create_mixed_demo_db(&cred_file);
    assert_eq!(
        inspect_sqlite(&cred_file, &ScanLimits::default())
            .unwrap_err()
            .code,
        IssueCode::Sensitive
    );

    #[cfg(unix)]
    {
        let link_path = dir.path().join("link.sqlite");
        std::os::unix::fs::symlink(&db_path, &link_path).unwrap();
        assert_eq!(
            inspect_sqlite(&link_path, &ScanLimits::default())
                .unwrap_err()
                .code,
            IssueCode::Path
        );

        let target = dir.path().join("sidecar-target.bin");
        fs::write(&target, b"synthetic").unwrap();
        let wal_link = dir.path().join("inspect.sqlite-wal");
        std::os::unix::fs::symlink(&target, &wal_link).unwrap();
        assert_eq!(
            inspect_sqlite(&db_path, &ScanLimits::default())
                .unwrap_err()
                .code,
            IssueCode::Path
        );
        fs::remove_file(&wal_link).unwrap();

        let hard_path = dir.path().join("hardlink.sqlite");
        fs::hard_link(&db_path, &hard_path).unwrap();
        assert_eq!(
            inspect_sqlite(&hard_path, &ScanLimits::default())
                .unwrap_err()
                .code,
            IssueCode::Path
        );
        fs::remove_file(&hard_path).unwrap();
    }
}

#[test]
fn runtime_authorizer_and_progress_handler_enforce_controls() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("controls.sqlite");
    create_mixed_demo_db(&db_path);
    let limits = ScanLimits::default();
    let verified = verify_sqlite_file(&db_path, &limits).unwrap();
    let started = Instant::now();
    let mut conn = open_readonly_hardened(&verified.canonical, started, &limits).unwrap();

    for forbidden_sql in [
        "ATTACH DATABASE ':memory:' AS extra",
        "CREATE TABLE rogue (id INTEGER PRIMARY KEY)",
        "SELECT auth_token FROM main.platform_credentials",
        "SELECT internal_auth FROM main.chat_event",
        "PRAGMA writable_schema = ON",
    ] {
        let err = conn.prepare(forbidden_sql).unwrap_err();
        assert_eq!(
            map_sqlite_error(err).code,
            IssueCode::Denied,
            "{forbidden_sql}"
        );
    }

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .unwrap();
    let planned = plan_tables(&tx, &[chat_table_spec()], started, &limits).unwrap();
    install_projection_authorizer(&tx, &planned);

    assert_eq!(
        map_sqlite_error(
            tx.prepare("SELECT internal_auth FROM main.chat_event")
                .unwrap_err()
        )
        .code,
        IssueCode::Denied
    );
    assert_eq!(
        map_sqlite_error(
            tx.prepare("SELECT auth_token FROM main.platform_credentials")
                .unwrap_err()
        )
        .code,
        IssueCode::Denied
    );
    assert!(
        tx.prepare("SELECT \"event_id\", \"thread_id\", \"body_text\" FROM main.\"chat_event\" ORDER BY \"event_id\" ASC")
            .is_ok()
    );
    drop(tx);
    drop(conn);

    let bulk_path = dir.path().join("bulk.sqlite");
    let bulk_conn = Connection::open(&bulk_path).unwrap();
    bulk_conn
        .execute_batch(
            "CREATE TABLE bulk_event (
                event_id INTEGER PRIMARY KEY,
                thread_id TEXT NOT NULL,
                body_text TEXT NOT NULL
            );",
        )
        .unwrap();
    {
        let mut stmt = bulk_conn
            .prepare("INSERT INTO bulk_event VALUES (?1, 'sess-bulk', 'synthetic payload')")
            .unwrap();
        for index in 1..=600_i64 {
            stmt.execute([index]).unwrap();
        }
    }
    drop(bulk_conn);
    let bulk_verified = verify_sqlite_file(&bulk_path, &limits).unwrap();
    let expired_started = Instant::now() - Duration::from_secs(1);
    let expired_limits = ScanLimits {
        max_duration: Duration::from_millis(1),
        ..ScanLimits::default()
    };
    let mut expired_conn =
        open_readonly_hardened(&bulk_verified.canonical, expired_started, &expired_limits).unwrap();
    let bulk_spec = TableSpec {
        name: "bulk_event".to_owned(),
        key: vec!["event_id".to_owned()],
        columns: FieldMap {
            id: Some("event_id".to_owned()),
            session_id: "thread_id".to_owned(),
            role: None,
            text: "body_text".to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        },
    };
    let tx = expired_conn
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .unwrap();
    let planned_bulk = plan_tables(&tx, &[bulk_spec], Instant::now(), &limits).unwrap();
    install_projection_authorizer(&tx, &planned_bulk);
    let sql = build_select_sql(&planned_bulk[0]).unwrap();
    let mut stmt = tx.prepare(&sql).unwrap();
    let mut rows = stmt.query([]).unwrap();
    let mut interrupted = false;
    loop {
        match rows.next() {
            Ok(Some(_)) => continue,
            Ok(None) => break,
            Err(err) => {
                assert!(is_interrupted_error(&err));
                assert_eq!(map_sqlite_error(err).code, IssueCode::Limit);
                interrupted = true;
                break;
            }
        }
    }
    assert!(interrupted);
}
