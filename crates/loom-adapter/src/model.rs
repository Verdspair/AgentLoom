use crate::{FilePathRef, GlobPattern, PathRef};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RootKind {
    AgentData,
    Workspace,
    GlobalAssets,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum TextEncoding {
    #[serde(rename = "jsonl")]
    Jsonl,
    #[serde(rename = "utf8-lines")]
    Utf8Lines,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FieldMap {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_id: Option<String>,
}

impl FieldMap {
    pub fn mapped_values(&self) -> Vec<&str> {
        let mut values = Vec::with_capacity(8);
        if let Some(id) = self.id.as_deref() {
            values.push(id);
        }
        values.push(self.session_id.as_str());
        if let Some(role) = self.role.as_deref() {
            values.push(role);
        }
        values.push(self.text.as_str());
        if let Some(timestamp) = self.timestamp.as_deref() {
            values.push(timestamp);
        }
        if let Some(parent_session_id) = self.parent_session_id.as_deref() {
            values.push(parent_session_id);
        }
        if let Some(task_id) = self.task_id.as_deref() {
            values.push(task_id);
        }
        if let Some(artifact_id) = self.artifact_id.as_deref() {
            values.push(artifact_id);
        }
        values
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TableSpec {
    pub name: String,
    pub key: Vec<String>,
    pub columns: FieldMap,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextLogSpec {
    pub encoding: TextEncoding,
    pub root_id: String,
    pub glob: GlobPattern,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<FieldMap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_fingerprint: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SqliteSliceSpec {
    pub path: FilePathRef,
    pub tables: Vec<TableSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_fingerprint: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceAssetSpec {
    pub base: PathRef,
    pub include: Vec<GlobPattern>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<GlobPattern>,
    #[serde(default)]
    pub git_wip: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SourceSpec {
    TextLog(TextLogSpec),
    SqliteSlice(SqliteSliceSpec),
    WorkspaceAssets(WorkspaceAssetSpec),
}

impl SourceSpec {
    pub fn root_id(&self) -> &str {
        match self {
            Self::TextLog(spec) => spec.root_id.as_str(),
            Self::SqliteSlice(spec) => spec.path.root_id(),
            Self::WorkspaceAssets(spec) => spec.base.root_id(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_record_bytes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_scan_files: Option<u32>,
}

impl CaptureOptions {
    pub fn is_empty(&self) -> bool {
        self.max_record_bytes.is_none() && self.max_scan_files.is_none()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetainOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_snapshots: Option<u32>,
}

impl RetainOptions {
    pub fn is_empty(&self) -> bool {
        self.rollback_snapshots.is_none()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OptionsSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<CaptureOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retain: Option<RetainOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_enabled: Option<bool>,
}

impl OptionsSpec {
    pub fn is_empty(&self) -> bool {
        self.capture.is_none()
            && self.retain.is_none()
            && self.graph_enabled.is_none()
            && self.handoff_enabled.is_none()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterDoc {
    pub version: u32,
    pub id: String,
    pub roots: BTreeMap<String, RootKind>,
    pub sources: BTreeMap<String, SourceSpec>,
    #[serde(default)]
    pub options: OptionsSpec,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedAdapter {
    pub document: AdapterDoc,
    pub config_digest: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "scope", rename_all = "camelCase")]
pub enum SettingsScope {
    Global,
    Device {
        #[serde(rename = "deviceId")]
        device_id: String,
    },
    Workspace {
        #[serde(rename = "workspaceId")]
        workspace_id: String,
        #[serde(rename = "adapterId")]
        adapter_id: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDoc {
    pub version: u32,
    pub scope: SettingsScope,
    pub options: OptionsSpec,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedSettings {
    pub document: SettingsDoc,
    pub config_digest: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_adapter_and_settings_models_with_camel_case_fields() {
        let adapter = AdapterDoc {
            version: 1,
            id: "demo-cli".into(),
            roots: BTreeMap::from([
                ("agentdata".into(), RootKind::AgentData),
                ("ws".into(), RootKind::Workspace),
            ]),
            sources: BTreeMap::from([
                (
                    "session-log".into(),
                    SourceSpec::TextLog(TextLogSpec {
                        encoding: TextEncoding::Jsonl,
                        root_id: "agentdata".into(),
                        glob: GlobPattern::new(vec!["sessions".into(), "*.jsonl".into()]).unwrap(),
                        fields: Some(FieldMap {
                            id: Some("/record_id".into()),
                            session_id: "/session_id".into(),
                            role: Some("/role".into()),
                            text: "/message/text".into(),
                            timestamp: Some("/observed_at".into()),
                            parent_session_id: None,
                            task_id: None,
                            artifact_id: None,
                        }),
                        expected_fingerprint: None,
                    }),
                ),
                (
                    "assets".into(),
                    SourceSpec::WorkspaceAssets(WorkspaceAssetSpec {
                        base: PathRef::new("ws", vec![]).unwrap(),
                        include: vec![
                            GlobPattern::new(vec!["docs".into(), "**".into(), "*.md".into()])
                                .unwrap(),
                        ],
                        exclude: vec![],
                        git_wip: false,
                    }),
                ),
            ]),
            options: OptionsSpec {
                capture: Some(CaptureOptions {
                    max_record_bytes: Some(32_768),
                    max_scan_files: None,
                }),
                retain: None,
                graph_enabled: Some(true),
                handoff_enabled: None,
            },
        };

        let value = serde_json::to_value(&adapter).unwrap();
        assert_eq!(value["roots"]["agentdata"], "agentData");
        assert_eq!(value["sources"]["session-log"]["kind"], "textLog");
        assert_eq!(value["sources"]["session-log"]["encoding"], "jsonl");
        assert_eq!(value["sources"]["session-log"]["rootId"], "agentdata");
        assert_eq!(
            value["sources"]["session-log"]["fields"]["sessionId"],
            "/session_id"
        );
        assert_eq!(value["sources"]["assets"]["kind"], "workspaceAssets");
        assert_eq!(value["sources"]["assets"]["gitWip"], false);
        assert!(value["sources"]["assets"].get("exclude").is_none());
        assert_eq!(value["options"]["capture"]["maxRecordBytes"], 32_768);
        assert_eq!(value["options"]["graphEnabled"], true);
        assert_eq!(adapter.sources["session-log"].root_id(), "agentdata");
        assert_eq!(adapter.sources["assets"].root_id(), "ws");

        let roundtrip: AdapterDoc = serde_json::from_value(value).unwrap();
        assert_eq!(roundtrip, adapter);

        let settings = SettingsDoc {
            version: 1,
            scope: SettingsScope::Workspace {
                workspace_id: "ws-demo".into(),
                adapter_id: "demo-cli".into(),
            },
            options: OptionsSpec {
                capture: None,
                retain: Some(RetainOptions {
                    rollback_snapshots: Some(12),
                }),
                graph_enabled: None,
                handoff_enabled: Some(false),
            },
        };
        let settings_val = serde_json::to_value(&settings).unwrap();
        assert_eq!(settings_val["scope"]["scope"], "workspace");
        assert_eq!(settings_val["scope"]["workspaceId"], "ws-demo");
        assert_eq!(settings_val["scope"]["adapterId"], "demo-cli");
        assert_eq!(settings_val["options"]["retain"]["rollbackSnapshots"], 12);
        assert_eq!(settings_val["options"]["handoffEnabled"], false);
        let settings_roundtrip: SettingsDoc = serde_json::from_value(settings_val).unwrap();
        assert_eq!(settings_roundtrip, settings);
    }
}
