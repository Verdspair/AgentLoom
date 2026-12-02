use std::fs;
use std::path::PathBuf;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::apply::{ApplyOutcome, ApplyPlan, WriteBarrierStatus};
use crate::engine::LoomEngine;
use crate::error::{CoreError, Result};
use crate::event_bus::LoomEventKind;
use crate::uhl::format_utc_millis;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathRewriteRule {
    pub from_prefix: String,
    pub to_prefix: String,
}

#[derive(Debug, Clone)]
pub struct MaterializeRequest {
    pub session_id: String,
    pub target_dir: PathBuf,
    pub filename: Option<String>,
    pub path_rewrites: Vec<PathRewriteRule>,
    pub barrier: WriteBarrierStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterializeResult {
    pub outcome: ApplyOutcome,
    pub snapshot_id: Option<String>,
    pub written_path: Option<String>,
    pub record_count: usize,
    pub rewritten_paths: usize,
}

pub fn rewrite_workspace_paths(input: &str, rules: &[PathRewriteRule]) -> (String, usize) {
    let mut current = input.to_string();
    let mut replacements = 0usize;

    for rule in rules {
        let from_trimmed = rule.from_prefix.trim_end_matches(['/', '\\']);
        let to_trimmed = rule.to_prefix.trim_end_matches(['/', '\\']);
        if from_trimmed.is_empty() || to_trimmed.is_empty() || from_trimmed == to_trimmed {
            continue;
        }
        let target_sep = if to_trimmed.contains('\\') { '\\' } else { '/' };
        let mut variants = vec![from_trimmed.to_string()];
        let alt_slash = if from_trimmed.contains('\\') {
            from_trimmed.replace('\\', "/")
        } else {
            from_trimmed.replace('/', "\\")
        };
        if alt_slash != from_trimmed {
            variants.push(alt_slash);
        }

        for needle in variants {
            let mut out = String::with_capacity(current.len());
            let mut rest = current.as_str();
            while let Some(pos) = rest.find(&needle) {
                out.push_str(&rest[..pos]);
                let after = &rest[pos + needle.len()..];
                let boundary_ok = after.is_empty()
                    || after.starts_with('/')
                    || after.starts_with('\\')
                    || after.chars().next().is_some_and(|c| {
                        c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | ',' | ';' | '`')
                    });
                if !boundary_ok {
                    out.push_str(&needle);
                    rest = after;
                    continue;
                }
                out.push_str(to_trimmed);
                replacements += 1;

                let tail_len = after
                    .find(|c: char| {
                        c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | ',' | ';' | '`')
                    })
                    .unwrap_or(after.len());
                let path_tail = &after[..tail_len];
                if target_sep == '\\' {
                    out.push_str(&path_tail.replace('/', "\\"));
                } else {
                    out.push_str(&path_tail.replace('\\', "/"));
                }
                rest = &after[tail_len..];
            }
            out.push_str(rest);
            current = out;
        }
    }

    (current, replacements)
}

fn rewrite_json_value(value: &Value, rules: &[PathRewriteRule], count: &mut usize) -> Value {
    match value {
        Value::String(s) => {
            let (rewritten, n) = rewrite_workspace_paths(s, rules);
            *count += n;
            Value::String(rewritten)
        }
        Value::Array(arr) => Value::Array(
            arr.iter()
                .map(|item| rewrite_json_value(item, rules, count))
                .collect(),
        ),
        Value::Object(map) => {
            let mut next = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                next.insert(k.clone(), rewrite_json_value(v, rules, count));
            }
            Value::Object(next)
        }
        other => other.clone(),
    }
}

fn sanitize_filename(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
    {
        return Err(CoreError::InvalidInput(
            "materialize filename must be a plain file name without path separators".into(),
        ));
    }
    let clean: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(120)
        .collect();
    if clean.is_empty() {
        return Err(CoreError::InvalidInput("empty materialize filename".into()));
    }
    if clean.ends_with(".jsonl") {
        Ok(clean)
    } else {
        Ok(format!("{clean}.jsonl"))
    }
}

pub fn materialize_session_jsonl(
    engine: &mut LoomEngine,
    req: MaterializeRequest,
) -> Result<MaterializeResult> {
    let mut records = Vec::new();
    let hits = engine.catalog.search("", None, None, 100)?;
    for hit in hits {
        if let Some(rec) = engine.catalog.get_uhl_record(
            &hit.workspace_id,
            &hit.checkpoint_ref,
            &hit.kind,
            &hit.record_id,
        )? {
            let matches_id =
                hit.record_id == req.session_id || hit.checkpoint_ref == req.session_id;
            let matches_session = rec
                .get("sessionRef")
                .and_then(|s| s.get("nativeSessionId"))
                .and_then(Value::as_str)
                .is_some_and(|sid| sid == req.session_id);
            if matches_id || matches_session {
                records.push(rec);
            }
        }
    }

    if records.is_empty() {
        return Err(CoreError::NotFound(format!(
            "session or UHL record '{}' not found in catalog",
            req.session_id
        )));
    }

    let workspace_id = records[0]
        .get("workspaceId")
        .and_then(Value::as_str)
        .unwrap_or("default-workspace")
        .to_string();
    let origin_device = records[0]
        .get("originDevice")
        .and_then(Value::as_str)
        .unwrap_or("unknown-device")
        .to_string();
    let default_name = format!("agentloom-handoff-{}.jsonl", req.session_id);
    let file_name = sanitize_filename(req.filename.as_deref().unwrap_or(&default_name))?;

    let mut rewritten_paths = 0usize;
    let mut lines = Vec::with_capacity(records.len() + 1);
    let header = json!({
        "type": "agentloom_session_header",
        "version": 1,
        "sessionId": req.session_id,
        "workspaceId": workspace_id,
        "originDevice": origin_device,
        "materializedAt": format_utc_millis(Utc::now()),
        "recordCount": records.len()
    });
    lines.push(serde_json::to_string(&header)?);

    for rec in &records {
        let rewritten = rewrite_json_value(rec, &req.path_rewrites, &mut rewritten_paths);
        let entry = json!({
            "type": "agentloom_uhl_record",
            "id": rewritten.get("id").cloned().unwrap_or(Value::Null),
            "kind": rewritten.get("kind").cloned().unwrap_or(Value::Null),
            "summary": rewritten.get("summary").cloned().unwrap_or(Value::Null),
            "decisions": rewritten.get("decisions").cloned().unwrap_or(Value::Array(vec![])),
            "unresolved": rewritten.get("unresolved").cloned().unwrap_or(Value::Array(vec![])),
            "record": rewritten
        });
        lines.push(serde_json::to_string(&entry)?);
    }
    let payload = format!("{}\n", lines.join("\n"));

    fs::create_dir_all(&req.target_dir)?;
    let target_file = req.target_dir.join(&file_name);
    let plan = ApplyPlan {
        operation_id: format!("mat-{}", Uuid::new_v4()),
        target_id: format!("materialize:{}", req.session_id),
        workspace_id: workspace_id.clone(),
        base_revision: "local-base".into(),
        local_revision: "local-base".into(),
        remote_revision: format!("remote-{}", Uuid::new_v4()),
        target_dir: req.target_dir.clone(),
        relative_files: vec![file_name.clone()],
    };

    let outcome = engine
        .apply
        .evaluate_and_apply(plan, req.barrier, &engine.rollback, |dir| {
            let tmp_path = dir.join(format!(".{file_name}.tmp.{}", Uuid::new_v4()));
            fs::write(&tmp_path, payload.as_bytes())?;
            fs::rename(&tmp_path, dir.join(&file_name))?;
            Ok(())
        })?;

    match &outcome {
        ApplyOutcome::Applied { snapshot_id, .. } => {
            engine.event_bus.publish(
                LoomEventKind::ApplyCompleted,
                Some(workspace_id),
                None,
                format!(
                    "materialized {} records to {} (snapshot {})",
                    records.len(),
                    target_file.display(),
                    snapshot_id
                ),
                false,
            );
            Ok(MaterializeResult {
                outcome: outcome.clone(),
                snapshot_id: Some(snapshot_id.clone()),
                written_path: Some(target_file.to_string_lossy().to_string()),
                record_count: records.len(),
                rewritten_paths,
            })
        }
        ApplyOutcome::QueuedWaitingExit { .. } => {
            engine.event_bus.publish(
                LoomEventKind::ApplyQueued,
                Some(workspace_id),
                None,
                format!(
                    "deferred materialize for {} while target agent is running",
                    req.session_id
                ),
                false,
            );
            Ok(MaterializeResult {
                outcome,
                snapshot_id: None,
                written_path: None,
                record_count: records.len(),
                rewritten_paths,
            })
        }
        _ => Ok(MaterializeResult {
            outcome,
            snapshot_id: None,
            written_path: None,
            record_count: records.len(),
            rewritten_paths,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env_coord::WorkspaceSyncMode;
    use crate::pipeline::SyncPipeline;
    use loom_adapter::{RootBinding, RootKind};

    #[test]
    fn rewrites_workspace_paths_bidirectionally_across_macos_and_windows() {
        let mac_to_win = vec![PathRewriteRule {
            from_prefix: "/Users/alice/projects/demo".into(),
            to_prefix: r"E:\projects\demo".into(),
        }];
        let (win_text, count1) = rewrite_workspace_paths(
            "Edited /Users/alice/projects/demo/src/main.rs and /Users/alice/projects/demo/Cargo.toml",
            &mac_to_win,
        );
        assert_eq!(count1, 2);
        assert_eq!(
            win_text,
            r"Edited E:\projects\demo\src\main.rs and E:\projects\demo\Cargo.toml"
        );

        let win_to_mac = vec![PathRewriteRule {
            from_prefix: r"E:\projects\demo".into(),
            to_prefix: "/Users/alice/projects/demo".into(),
        }];
        let (mac_text, count2) = rewrite_workspace_paths(&win_text, &win_to_mac);
        assert_eq!(count2, 2);
        assert_eq!(
            mac_text,
            "Edited /Users/alice/projects/demo/src/main.rs and /Users/alice/projects/demo/Cargo.toml"
        );
    }

    #[test]
    fn materializes_with_rollback_snapshot_and_defers_when_target_running() {
        let tmp = tempfile::tempdir().unwrap();
        let agent_dir = tmp.path().join("agent-src");
        fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        fs::write(
            agent_dir.join("sessions/chat.jsonl"),
            "{\"record_id\":\"r-mat-1\",\"session_id\":\"sess-mat\",\"role\":\"user\",\"message\":{\"text\":\"Check /Users/alice/work/src/lib.rs\"}}\n",
        )
        .unwrap();

        let mut engine = LoomEngine::open(&tmp.path().join("loom-data")).unwrap();
        engine.bind_root(
            "agentdata",
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: agent_dir,
            },
        );
        let yaml = "version: 1\nkind: Adapter\nid: mat-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        engine.activate_adapter_yaml(yaml).unwrap();
        SyncPipeline::capture_adapter(
            &mut engine,
            "ws-demo",
            "mat-cli",
            "alice-mac",
            WorkspaceSyncMode::HistoryOnly,
            None,
        )
        .unwrap();

        let hits = engine.catalog.search("", None, None, 10).unwrap();
        let rec_id = hits[0].record_id.clone();
        let out_dir = tmp.path().join("win-agent-sessions");
        fs::create_dir_all(&out_dir).unwrap();
        let existing_file = out_dir.join("custom.jsonl");
        fs::write(&existing_file, "{\"old\":true}\n").unwrap();

        let deferred = materialize_session_jsonl(
            &mut engine,
            MaterializeRequest {
                session_id: rec_id.clone(),
                target_dir: out_dir.clone(),
                filename: Some("custom.jsonl".into()),
                path_rewrites: vec![],
                barrier: WriteBarrierStatus::TargetRunning { pids: vec![4242] },
            },
        )
        .unwrap();
        assert!(matches!(
            deferred.outcome,
            ApplyOutcome::QueuedWaitingExit { .. }
        ));
        assert_eq!(
            fs::read_to_string(&existing_file).unwrap(),
            "{\"old\":true}\n"
        );

        let applied = materialize_session_jsonl(
            &mut engine,
            MaterializeRequest {
                session_id: rec_id,
                target_dir: out_dir.clone(),
                filename: Some("custom.jsonl".into()),
                path_rewrites: vec![PathRewriteRule {
                    from_prefix: "/Users/alice/work".into(),
                    to_prefix: r"E:\work".into(),
                }],
                barrier: WriteBarrierStatus::VerifiedStopped,
            },
        )
        .unwrap();
        let snap_id = applied.snapshot_id.clone().unwrap();
        assert!(applied.rewritten_paths >= 1);
        let written = fs::read_to_string(&existing_file).unwrap();
        assert!(written.contains(r"E:\\work\\src\\lib.rs"));

        let restored = engine
            .rollback
            .restore_snapshot(&snap_id, &out_dir)
            .unwrap();
        assert_eq!(restored.restored_files, 1);
        assert_eq!(
            fs::read_to_string(&existing_file).unwrap(),
            "{\"old\":true}\n"
        );
    }
}
