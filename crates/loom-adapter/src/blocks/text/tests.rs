use super::*;
use crate::GlobPattern;
use std::fs::OpenOptions;
use std::io::Write;
use std::time::Duration;

fn jsonl_spec(fields: FieldMap) -> TextLogSpec {
    TextLogSpec {
        encoding: TextEncoding::Jsonl,
        root_id: "agentdata".to_owned(),
        glob: GlobPattern::new(vec!["sessions".to_owned(), "*.jsonl".to_owned()]).unwrap(),
        fields: Some(fields),
        expected_fingerprint: None,
    }
}

fn utf8_spec() -> TextLogSpec {
    TextLogSpec {
        encoding: TextEncoding::Utf8Lines,
        root_id: "agentdata".to_owned(),
        glob: GlobPattern::new(vec!["logs".to_owned(), "*.log".to_owned()]).unwrap(),
        fields: None,
        expected_fingerprint: None,
    }
}

fn sample_fields() -> FieldMap {
    FieldMap {
        id: Some("/record_id".to_owned()),
        session_id: "/session_id".to_owned(),
        role: Some("/role".to_owned()),
        text: "/message/text".to_owned(),
        timestamp: Some("/observed_at".to_owned()),
        parent_session_id: Some("/links/parent".to_owned()),
        task_id: Some("/links/task".to_owned()),
        artifact_id: Some("/links/artifact".to_owned()),
    }
}

fn path_ref(dir: &str, name: &str) -> PathRef {
    PathRef::new("agentdata", vec![dir.to_owned(), name.to_owned()]).unwrap()
}

#[test]
fn projects_jsonl_strictly_with_rfc6901_escapes_and_stable_evidence() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("sessions")).unwrap();
    let file_path = temp.path().join("sessions/events.jsonl");
    let line1 = "{\"record_id\":\"rec-1\",\"session_id\":\"sess-1\",\"role\":\"user\",\"msg/body\":{\"text~0\":\"hello\",\"secret_cookie\":\"SYNTHETIC_UNSELECTED\"},\"observed_at\":\"2026-01-01T00:00:00Z\",\"unselected_field\":42}\n";
    let line2 = "{\"session_id\":\"sess-1\",\"role\":\"assistant\",\"msg/body\":{\"text~0\":\"reply\"},\"observed_at\":\"2026-01-01T00:00:01Z\"}\r\n";
    fs::write(&file_path, format!("{line1}{line2}")).unwrap();

    let fields = FieldMap {
        id: Some("/record_id".to_owned()),
        session_id: "/session_id".to_owned(),
        role: Some("/role".to_owned()),
        text: "/msg~1body/text~00".to_owned(),
        timestamp: Some("/observed_at".to_owned()),
        parent_session_id: None,
        task_id: None,
        artifact_id: None,
    };
    let spec = jsonl_spec(fields);
    let logical = path_ref("sessions", "events.jsonl");

    let (result, cursor) = TextLogBlock::collect(
        &file_path,
        &logical,
        "session-log",
        &spec,
        &ScanLimits::default(),
        None,
    )
    .unwrap();

    assert!(result.complete);
    assert!(result.issues.is_empty());
    assert_eq!(result.records.len(), 2);
    assert_eq!(result.records[0].text, "hello");
    assert_eq!(result.records[0].role.as_deref(), Some("user"));
    assert_eq!(result.records[1].text, "reply");
    assert_eq!(cursor.generation, 1);
    assert_eq!(cursor.record_index, 2);
    assert!(is_digest(&result.fingerprint));

    let serialized_records = serde_json::to_string(&result.records).unwrap();
    assert!(!serialized_records.contains("SYNTHETIC_UNSELECTED"));
    assert!(!serialized_records.contains("secret_cookie"));
    assert!(!serialized_records.contains(&*temp.path().to_string_lossy()));

    let line3 = "{\"session_id\":\"sess-1\",\"role\":\"tool\",\"msg/body\":{\"text~0\":\"next\"},\"observed_at\":\"2026-01-01T00:00:02Z\",\"new_unselected_object\":{\"token\":\"SYNTHETIC_EXTRA\",\"password\":\"SYNTHETIC_PWD\"}}\n";
    let mut handle = OpenOptions::new().append(true).open(&file_path).unwrap();
    handle.write_all(line3.as_bytes()).unwrap();
    drop(handle);

    let (incremental, cursor2) = TextLogBlock::collect(
        &file_path,
        &logical,
        "session-log",
        &spec,
        &ScanLimits::default(),
        Some(&cursor),
    )
    .unwrap();
    assert!(incremental.complete);
    assert_eq!(incremental.records.len(), 1);
    assert_eq!(incremental.records[0].text, "next");
    assert_eq!(incremental.fingerprint, result.fingerprint);
    assert_eq!(cursor2.generation, 1);
    assert_eq!(cursor2.record_index, 3);

    let (full, _) = TextLogBlock::collect(
        &file_path,
        &logical,
        "session-log",
        &spec,
        &ScanLimits::default(),
        None,
    )
    .unwrap();
    assert_eq!(full.records[2].record_id, incremental.records[0].record_id);
    assert_eq!(
        full.records[2].content_digest,
        incremental.records[0].content_digest
    );
}

#[test]
fn hard_denies_sensitive_pointer_tokens_while_ignoring_unselected_credentials() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("sessions")).unwrap();
    let file_path = temp.path().join("sessions/events.jsonl");
    fs::write(
        &file_path,
        "{\"session_id\":\"s1\",\"text\":\"safe\",\"auth_token\":\"SYNTHETIC_IGNORED\",\"nested\":{\"api/key\":\"SYNTHETIC_IGNORED\",\"cookie\":\"SYNTHETIC_IGNORED\"}}\n",
    )
    .unwrap();
    let logical = path_ref("sessions", "events.jsonl");

    for sensitive_pointer in [
        "/auth_token",
        "/nested/api~1key",
        "/nested/cookie",
        "/credential_store/text",
        "/nested/private_key",
        "/nested/.env",
        "/nested/id_ed25519",
        "/nested/cert.pem",
    ] {
        let spec = jsonl_spec(FieldMap {
            id: None,
            session_id: "/session_id".to_owned(),
            role: None,
            text: sensitive_pointer.to_owned(),
            timestamp: None,
            parent_session_id: None,
            task_id: None,
            artifact_id: None,
        });
        let err = TextLogBlock::collect(
            &file_path,
            &logical,
            "session-log",
            &spec,
            &ScanLimits::default(),
            None,
        )
        .unwrap_err();
        assert_eq!(err.code, IssueCode::Sensitive);
        assert!(!err.to_string().contains(sensitive_pointer));
    }

    let safe_spec = jsonl_spec(FieldMap {
        id: None,
        session_id: "/session_id".to_owned(),
        role: None,
        text: "/text".to_owned(),
        timestamp: None,
        parent_session_id: None,
        task_id: None,
        artifact_id: None,
    });
    let (result, _) = TextLogBlock::collect(
        &file_path,
        &logical,
        "session-log",
        &safe_spec,
        &ScanLimits::default(),
        None,
    )
    .unwrap();
    assert!(result.complete);
    assert_eq!(result.records.len(), 1);
    assert_eq!(result.records[0].text, "safe");
    let serialized = serde_json::to_string(&result.records).unwrap();
    assert!(!serialized.contains("SYNTHETIC_IGNORED"));
}

#[test]
fn rejects_duplicate_keys_at_all_nesting_levels_and_unicode_escapes() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("sessions")).unwrap();
    let file_path = temp.path().join("sessions/dup.jsonl");
    let spec = jsonl_spec(sample_fields());
    let logical = path_ref("sessions", "dup.jsonl");

    let cases = [
        "{\"session_id\":\"s1\",\"session_id\":\"s2\",\"message\":{\"text\":\"hi\"}}\n",
        "{\"session_id\":\"s1\",\"message\":{\"text\":\"a\",\"text\":\"b\"}}\n",
        "{\"session_id\":\"s1\",\"message\":{\"text\":\"a\"},\"extra\":[{\"k\":1,\"k\":2}]}\n",
        "{\"session_id\":\"s1\",\"message\":{\"t\\u0065xt\":\"a\",\"text\":\"b\"}}\n",
        "{\"session_id\":\"s1\",\"message\":{\"text\":\"a\"}}{\"session_id\":\"s2\",\"message\":{\"text\":\"b\"}}\n",
        "\u{feff}{\"session_id\":\"s1\",\"message\":{\"text\":\"a\"}}\n",
    ];

    for payload in cases {
        fs::write(&file_path, payload).unwrap();
        let err = TextLogBlock::collect(
            &file_path,
            &logical,
            "session-log",
            &spec,
            &ScanLimits::default(),
            None,
        )
        .unwrap_err();
        assert_eq!(err.code, IssueCode::BadInput);
    }
}

#[test]
fn rejects_non_object_array_traversal_implicit_conversion_and_bad_semantics() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("sessions")).unwrap();
    let file_path = temp.path().join("sessions/bad.jsonl");
    let logical = path_ref("sessions", "bad.jsonl");

    let array_fields = FieldMap {
        id: None,
        session_id: "/session_id".to_owned(),
        role: None,
        text: "/messages/0/text".to_owned(),
        timestamp: None,
        parent_session_id: None,
        task_id: None,
        artifact_id: None,
    };
    fs::write(
        &file_path,
        "{\"session_id\":\"s1\",\"messages\":[{\"text\":\"nope\"}]}\n",
    )
    .unwrap();
    let err = TextLogBlock::collect(
        &file_path,
        &logical,
        "session-log",
        &jsonl_spec(array_fields),
        &ScanLimits::default(),
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::Schema);

    let spec = jsonl_spec(sample_fields());
    let schema_cases = [
        "[\"not-an-object\"]\n",
        "{\"session_id\":123,\"message\":{\"text\":\"hi\"}}\n",
        "{\"session_id\":\"s1\",\"message\":{\"text\":true}}\n",
        "{\"session_id\":\"s1\",\"message\":{\"text\":\"hi\"},\"role\":\"admin\"}\n",
        "{\"session_id\":\"s1\",\"message\":{\"text\":\"hi\"},\"observed_at\":\"2026-02-30T00:00:00Z\"}\n",
        "{\"session_id\":\"\",\"message\":{\"text\":\"hi\"}}\n",
        "{\"session_id\":\"s1\",\"message\":{\"text\":\"hi\"},\"record_id\":\"\"}\n",
        "{\"session_id\":\"s1\",\"message\":{\"text\":\"hi\"},\"links\":{\"task\":null}}\n",
        "{\"session_id\":\"s1\",\"message\":{\"text\":\"hi\"},\"links\":[\"bad\"]}\n",
    ];

    for payload in schema_cases {
        fs::write(&file_path, payload).unwrap();
        let err = TextLogBlock::collect(
            &file_path,
            &logical,
            "session-log",
            &spec,
            &ScanLimits::default(),
            None,
        )
        .unwrap_err();
        assert_eq!(err.code, IssueCode::Schema);
    }

    let bad_pointer_fields = FieldMap {
        id: None,
        session_id: "/session~2id".to_owned(),
        role: None,
        text: "/text".to_owned(),
        timestamp: None,
        parent_session_id: None,
        task_id: None,
        artifact_id: None,
    };
    fs::write(&file_path, "{\"session_id\":\"s1\",\"text\":\"hi\"}\n").unwrap();
    let err = TextLogBlock::collect(
        &file_path,
        &logical,
        "session-log",
        &jsonl_spec(bad_pointer_fields),
        &ScanLimits::default(),
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::Schema);

    let missing_fields_jsonl = TextLogSpec {
        encoding: TextEncoding::Jsonl,
        root_id: "agentdata".to_owned(),
        glob: GlobPattern::new(vec!["sessions".to_owned(), "*.jsonl".to_owned()]).unwrap(),
        fields: None,
        expected_fingerprint: None,
    };
    assert_eq!(
        TextLogBlock::collect(
            &file_path,
            &logical,
            "session-log",
            &missing_fields_jsonl,
            &ScanLimits::default(),
            None,
        )
        .unwrap_err()
        .code,
        IssueCode::Schema
    );

    let utf8_with_fields = TextLogSpec {
        encoding: TextEncoding::Utf8Lines,
        root_id: "agentdata".to_owned(),
        glob: GlobPattern::new(vec!["sessions".to_owned(), "*.jsonl".to_owned()]).unwrap(),
        fields: Some(sample_fields()),
        expected_fingerprint: None,
    };
    assert_eq!(
        TextLogBlock::collect(
            &file_path,
            &logical,
            "session-log",
            &utf8_with_fields,
            &ScanLimits::default(),
            None,
        )
        .unwrap_err()
        .code,
        IssueCode::Schema
    );
}

#[test]
fn defers_incomplete_trailing_line_and_collects_when_finished() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("sessions")).unwrap();
    let file_path = temp.path().join("sessions/live.jsonl");
    let spec = jsonl_spec(FieldMap {
        id: None,
        session_id: "/session_id".to_owned(),
        role: None,
        text: "/text".to_owned(),
        timestamp: None,
        parent_session_id: None,
        task_id: None,
        artifact_id: None,
    });
    let logical = path_ref("sessions", "live.jsonl");

    fs::write(
        &file_path,
        "{\"session_id\":\"s1\",\"text\":\"first\"}\n{\"session_id\":\"s1\",\"text\":\"half",
    )
    .unwrap();

    let (first, cursor) = TextLogBlock::collect(
        &file_path,
        &logical,
        "session-log",
        &spec,
        &ScanLimits::default(),
        None,
    )
    .unwrap();
    assert!(!first.complete);
    assert_eq!(first.records.len(), 1);
    assert_eq!(first.records[0].text, "first");
    assert_eq!(
        cursor.offset,
        "{\"session_id\":\"s1\",\"text\":\"first\"}\n".len() as u64
    );

    let mut handle = OpenOptions::new().append(true).open(&file_path).unwrap();
    handle.write_all(b" complete\"}\n").unwrap();
    drop(handle);

    let (second, cursor2) = TextLogBlock::collect(
        &file_path,
        &logical,
        "session-log",
        &spec,
        &ScanLimits::default(),
        Some(&cursor),
    )
    .unwrap();
    assert!(second.complete);
    assert_eq!(second.records.len(), 1);
    assert_eq!(second.records[0].text, "half complete");
    assert_eq!(cursor2.generation, 1);
    assert_eq!(cursor2.record_index, 2);
    assert_ne!(first.records[0].record_id, second.records[0].record_id);
}

#[test]
fn handles_utf8_lines_duplicate_events_truncation_rotation_and_replacement() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("logs")).unwrap();
    let file_path = temp.path().join("logs/transcript.log");
    let rotated_path = temp.path().join("logs/transcript.log.1");
    let spec = utf8_spec();
    let logical = path_ref("logs", "transcript.log");

    fs::write(&file_path, "same line\nsame line\n").unwrap();
    let (pass1, cursor1) = TextLogBlock::collect(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        None,
    )
    .unwrap();
    assert!(pass1.complete);
    assert_eq!(pass1.records.len(), 2);
    assert_eq!(pass1.records[0].session_id, pass1.records[1].session_id);
    assert_eq!(
        pass1.records[0].content_digest,
        pass1.records[1].content_digest
    );
    assert_ne!(pass1.records[0].record_id, pass1.records[1].record_id);
    assert_eq!(cursor1.generation, 1);

    let (empty_poll, cursor_idle) = TextLogBlock::collect(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        Some(&cursor1),
    )
    .unwrap();
    assert!(empty_poll.complete);
    assert!(empty_poll.records.is_empty());
    assert_eq!(cursor_idle, cursor1);

    fs::write(&file_path, "short\n").unwrap();
    let (truncated, cursor2) = TextLogBlock::collect(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        Some(&cursor1),
    )
    .unwrap();
    assert_eq!(cursor2.generation, 2);
    assert_eq!(truncated.records.len(), 1);
    assert_eq!(truncated.records[0].text, "short");
    assert_ne!(truncated.records[0].session_id, pass1.records[0].session_id);

    let mut large_body = String::new();
    for index in 0..40 {
        large_body.push_str(&format!("entry-{index:04}-payload\n"));
    }
    fs::write(&file_path, &large_body).unwrap();
    let (_, cursor3) = TextLogBlock::collect(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        Some(&cursor2),
    )
    .unwrap();
    assert_eq!(cursor3.generation, 3);
    assert_eq!(cursor3.prefix_len, CONTEXT_WINDOW_BYTES);
    assert_eq!(cursor3.context_len, CONTEXT_WINDOW_BYTES);

    let replaced_prefix = large_body.replacen("entry-0000", "XXXXX-0000", 1);
    fs::write(&file_path, &replaced_prefix).unwrap();
    let (prefix_reset, cursor4) = TextLogBlock::collect(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        Some(&cursor3),
    )
    .unwrap();
    assert_eq!(cursor4.generation, 4);
    assert_eq!(prefix_reset.records.len(), 40);
    assert_eq!(prefix_reset.records[0].text, "XXXXX-0000-payload");

    let replaced_tail = replaced_prefix.replacen("entry-0039", "YYYYY-0039", 1);
    fs::write(&file_path, &replaced_tail).unwrap();
    let (tail_reset, cursor5) = TextLogBlock::collect(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        Some(&cursor4),
    )
    .unwrap();
    assert_eq!(cursor5.generation, 5);
    assert_eq!(tail_reset.records.len(), 40);
    assert_eq!(tail_reset.records[39].text, "YYYYY-0039-payload");

    fs::rename(&file_path, &rotated_path).unwrap();
    fs::write(&file_path, &replaced_tail).unwrap();
    let (rotated, cursor6) = TextLogBlock::collect(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        Some(&cursor5),
    )
    .unwrap();
    assert_eq!(cursor6.generation, 6);
    assert_eq!(rotated.records.len(), 40);
    assert_ne!(
        rotated.records[0].session_id,
        tail_reset.records[0].session_id
    );
    assert_ne!(
        rotated.records[0].record_id,
        tail_reset.records[0].record_id
    );
}

#[test]
fn enforces_bounds_utf8_nul_and_cursor_binding() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("logs")).unwrap();
    let file_path = temp.path().join("logs/bounded.log");
    let spec = utf8_spec();
    let logical = path_ref("logs", "bounded.log");

    fs::write(&file_path, "alpha\nbeta\ngamma\n").unwrap();
    let limits = ScanLimits {
        max_records: 2,
        ..ScanLimits::default()
    };
    let (batch1, cursor1) =
        TextLogBlock::collect(&file_path, &logical, "plain-log", &spec, &limits, None).unwrap();
    assert!(!batch1.complete);
    assert_eq!(batch1.records.len(), 2);
    assert_eq!(batch1.issues[0].code, IssueCode::Limit);

    let (batch2, cursor2) = TextLogBlock::collect(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &limits,
        Some(&cursor1),
    )
    .unwrap();
    assert!(batch2.complete);
    assert_eq!(batch2.records.len(), 1);
    assert_eq!(batch2.records[0].text, "gamma");
    assert_eq!(cursor2.record_index, 3);

    let err = TextLogBlock::collect(
        &file_path,
        &logical,
        "other-source",
        &spec,
        &ScanLimits::default(),
        Some(&cursor1),
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::BadInput);

    let tight_record = ScanLimits {
        max_record_bytes: 4,
        ..ScanLimits::default()
    };
    let err = TextLogBlock::collect(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &tight_record,
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::Limit);

    let zero_time = ScanLimits {
        max_duration: Duration::ZERO,
        ..ScanLimits::default()
    };
    let err = TextLogBlock::collect(&file_path, &logical, "plain-log", &spec, &zero_time, None)
        .unwrap_err();
    assert_eq!(err.code, IssueCode::Limit);

    fs::write(&file_path, b"bad\xffutf8\n").unwrap();
    let err = TextLogBlock::collect(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::BadInput);

    fs::write(&file_path, b"bad\0nul\n").unwrap();
    let err = TextLogBlock::collect(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::BadInput);
}

#[test]
fn detects_mid_read_truncation_overwrite_rotation_and_live_append() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("logs")).unwrap();
    let file_path = temp.path().join("logs/race.log");
    let rotated = temp.path().join("logs/race.log.old");
    let spec = utf8_spec();
    let logical = path_ref("logs", "race.log");

    fs::write(&file_path, "line-one\nline-two\n").unwrap();
    let err = collect_inner(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        None,
        || {
            fs::write(&file_path, "short\n").unwrap();
        },
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::Busy);

    fs::write(&file_path, "line-one\nline-two\n").unwrap();
    let err = collect_inner(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        None,
        || {
            let mut handle = OpenOptions::new().write(true).open(&file_path).unwrap();
            handle.seek(SeekFrom::Start(0)).unwrap();
            handle.write_all(b"XXXX-one\nYYYY-two\n").unwrap();
        },
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::Busy);

    fs::write(&file_path, "line-one\nline-two\n").unwrap();
    let err = collect_inner(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        None,
        || {
            fs::rename(&file_path, &rotated).unwrap();
            fs::write(&file_path, "line-one\nline-two\n").unwrap();
        },
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::Busy);

    fs::write(&file_path, "line-one\n").unwrap();
    let (during_append, cursor) = collect_inner(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        None,
        || {
            let mut handle = OpenOptions::new().append(true).open(&file_path).unwrap();
            handle.write_all(b"line-two\n").unwrap();
        },
    )
    .unwrap();
    assert!(!during_append.complete);
    assert_eq!(during_append.records.len(), 1);
    assert_eq!(during_append.records[0].text, "line-one");

    let (after_append, _) = TextLogBlock::collect(
        &file_path,
        &logical,
        "plain-log",
        &spec,
        &ScanLimits::default(),
        Some(&cursor),
    )
    .unwrap();
    assert!(after_append.complete);
    assert_eq!(after_append.records.len(), 1);
    assert_eq!(after_append.records[0].text, "line-two");
}

#[test]
fn denies_sensitive_paths_and_changes_fingerprint_only_on_selected_shape_changes() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("sessions")).unwrap();
    let secret_path = temp.path().join("sessions/api_token.jsonl");
    fs::write(&secret_path, "{\"session_id\":\"s1\",\"text\":\"x\"}\n").unwrap();

    let spec = jsonl_spec(FieldMap {
        id: None,
        session_id: "/session_id".to_owned(),
        role: Some("/role".to_owned()),
        text: "/text".to_owned(),
        timestamp: None,
        parent_session_id: None,
        task_id: None,
        artifact_id: None,
    });
    let err = TextLogBlock::collect(
        &secret_path,
        &path_ref("sessions", "api_token.jsonl"),
        "session-log",
        &spec,
        &ScanLimits::default(),
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::Sensitive);
    assert!(!err.to_string().contains("api_token"));

    let safe_path = temp.path().join("sessions/shape.jsonl");
    let logical = path_ref("sessions", "shape.jsonl");
    fs::write(
        &safe_path,
        "{\"session_id\":\"s1\",\"role\":\"user\",\"text\":\"one\"}\n",
    )
    .unwrap();
    let (base, _) = TextLogBlock::collect(
        &safe_path,
        &logical,
        "session-log",
        &spec,
        &ScanLimits::default(),
        None,
    )
    .unwrap();

    fs::write(
        &safe_path,
        "{\"session_id\":\"s1\",\"role\":\"user\",\"text\":\"different value\",\"unselected_new\":true,\"secret_value\":\"SYNTHETIC\"}\n",
    )
    .unwrap();
    let (same_shape, _) = TextLogBlock::collect(
        &safe_path,
        &logical,
        "session-log",
        &spec,
        &ScanLimits::default(),
        None,
    )
    .unwrap();
    assert_eq!(base.fingerprint, same_shape.fingerprint);

    fs::write(&safe_path, "{\"session_id\":\"s1\",\"text\":\"no role\"}\n").unwrap();
    let (changed_shape, _) = TextLogBlock::collect(
        &safe_path,
        &logical,
        "session-log",
        &spec,
        &ScanLimits::default(),
        None,
    )
    .unwrap();
    assert_ne!(base.fingerprint, changed_shape.fingerprint);
}

#[cfg(unix)]
#[test]
fn refuses_symlink_and_hardlink_text_logs() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("logs")).unwrap();
    let real = temp.path().join("logs/real.log");
    let symlink = temp.path().join("logs/link.log");
    let hardlink = temp.path().join("logs/hard.log");
    fs::write(&real, "synthetic\n").unwrap();
    std::os::unix::fs::symlink(&real, &symlink).unwrap();

    let err = TextLogBlock::collect(
        &symlink,
        &path_ref("logs", "link.log"),
        "plain-log",
        &utf8_spec(),
        &ScanLimits::default(),
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::Path);

    fs::hard_link(&real, &hardlink).unwrap();
    let err = TextLogBlock::collect(
        &hardlink,
        &path_ref("logs", "hard.log"),
        "plain-log",
        &utf8_spec(),
        &ScanLimits::default(),
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::Path);
}

#[test]
fn enforces_exact_record_byte_bounds_byte_budget_depth_and_cursor_roundtrip() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("logs")).unwrap();
    fs::create_dir(temp.path().join("sessions")).unwrap();

    let empty_path = temp.path().join("logs/empty.log");
    fs::write(&empty_path, b"").unwrap();
    let (empty_res, empty_cursor) = TextLogBlock::collect(
        &empty_path,
        &path_ref("logs", "empty.log"),
        "plain-log",
        &utf8_spec(),
        &ScanLimits::default(),
        None,
    )
    .unwrap();
    assert!(empty_res.complete);
    assert!(empty_res.records.is_empty());
    assert_eq!(empty_cursor.offset, 0);
    assert_eq!(empty_cursor.generation, 1);

    let exact_path = temp.path().join("logs/exact.log");
    fs::write(&exact_path, "abcd\r\ne\u{0301}\n\n").unwrap();
    let exact_limits = ScanLimits {
        max_record_bytes: 4,
        ..ScanLimits::default()
    };
    let (exact_res, exact_cursor) = TextLogBlock::collect(
        &exact_path,
        &path_ref("logs", "exact.log"),
        "plain-log",
        &utf8_spec(),
        &exact_limits,
        None,
    )
    .unwrap();
    assert!(exact_res.complete);
    assert_eq!(exact_res.records.len(), 3);
    assert_eq!(exact_res.records[0].text, "abcd");
    assert_eq!(exact_res.records[1].text, "e\u{0301}");
    assert_eq!(exact_res.records[2].text, "");

    let cursor_json = serde_json::to_string(&exact_cursor).unwrap();
    let restored_cursor: TextCursor = serde_json::from_str(&cursor_json).unwrap();
    assert_eq!(restored_cursor, exact_cursor);

    let giant_partial = temp.path().join("logs/giant.log");
    fs::write(&giant_partial, "abcdefghij").unwrap();
    let err = TextLogBlock::collect(
        &giant_partial,
        &path_ref("logs", "giant.log"),
        "plain-log",
        &utf8_spec(),
        &exact_limits,
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::Limit);

    let paged_path = temp.path().join("logs/paged.log");
    fs::write(&paged_path, "1234\n5678\n9012\n").unwrap();
    let byte_limits = ScanLimits {
        max_file_bytes: 11,
        ..ScanLimits::default()
    };
    let (page1, page_cursor) = TextLogBlock::collect(
        &paged_path,
        &path_ref("logs", "paged.log"),
        "plain-log",
        &utf8_spec(),
        &byte_limits,
        None,
    )
    .unwrap();
    assert!(!page1.complete);
    assert_eq!(page1.records.len(), 2);
    assert_eq!(page1.issues[0].code, IssueCode::Limit);
    let (page2, _) = TextLogBlock::collect(
        &paged_path,
        &path_ref("logs", "paged.log"),
        "plain-log",
        &utf8_spec(),
        &byte_limits,
        Some(&page_cursor),
    )
    .unwrap();
    assert!(page2.complete);
    assert_eq!(page2.records.len(), 1);
    assert_eq!(page2.records[0].text, "9012");

    let deep_path = temp.path().join("sessions/deep.jsonl");
    let mut deep_json = String::from("{\"session_id\":\"s1\",\"text\":\"ok\",\"nest\":");
    for _ in 0..70 {
        deep_json.push('[');
    }
    for _ in 0..70 {
        deep_json.push(']');
    }
    deep_json.push_str("}\n");
    fs::write(&deep_path, deep_json).unwrap();
    let jsonl = jsonl_spec(FieldMap {
        id: None,
        session_id: "/session_id".to_owned(),
        role: None,
        text: "/text".to_owned(),
        timestamp: None,
        parent_session_id: None,
        task_id: None,
        artifact_id: None,
    });
    let err = TextLogBlock::collect(
        &deep_path,
        &path_ref("sessions", "deep.jsonl"),
        "session-log",
        &jsonl,
        &ScanLimits::default(),
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::Limit);

    fs::write(&deep_path, "\n").unwrap();
    let err = TextLogBlock::collect(
        &deep_path,
        &path_ref("sessions", "deep.jsonl"),
        "session-log",
        &jsonl,
        &ScanLimits::default(),
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, IssueCode::BadInput);

    let mut bad_fp_spec = jsonl.clone();
    bad_fp_spec.expected_fingerprint = Some("not-a-digest".to_owned());
    assert_eq!(
        TextLogBlock::collect(
            &deep_path,
            &path_ref("sessions", "deep.jsonl"),
            "session-log",
            &bad_fp_spec,
            &ScanLimits::default(),
            None,
        )
        .unwrap_err()
        .code,
        IssueCode::Schema
    );
}
