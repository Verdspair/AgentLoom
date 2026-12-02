use crate::{
    AdapterDoc, AdapterError, IssueCode, OptionsSpec, ParsedAdapter, ParsedSettings, RootKind,
    SettingsDoc, SettingsScope, SourceSpec, digest_json, validate_adapter_semantics,
};
use jsonschema::{Retrieve, Uri, Validator};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::mem::MaybeUninit;
use std::sync::OnceLock;
use unsafe_libyaml::{
    YAML_ALIAS_EVENT, YAML_DOCUMENT_END_EVENT, YAML_DOCUMENT_START_EVENT, YAML_MAPPING_END_EVENT,
    YAML_MAPPING_START_EVENT, YAML_PLAIN_SCALAR_STYLE, YAML_SCALAR_EVENT, YAML_SEQUENCE_END_EVENT,
    YAML_SEQUENCE_START_EVENT, YAML_STREAM_END_EVENT, YAML_STREAM_START_EVENT, YAML_UTF8_ENCODING,
    yaml_event_delete, yaml_event_t, yaml_event_type_t, yaml_parser_delete, yaml_parser_initialize,
    yaml_parser_parse, yaml_parser_set_input_string, yaml_parser_t,
};

pub const SCHEMA_VERSION: u32 = 1;
pub const SCHEMA_DIALECT: &str = concat!("https:", "/", "/json-schema.org/draft/2020-12/schema");
pub const SCHEMA_ID: &str = concat!("https:", "/", "/agentloom.example/schemas/adapter-v1.json");
pub const MAX_YAML_BYTES: usize = 256 * 1024;
pub const MAX_YAML_DEPTH: usize = 32;

const EMBEDDED_SCHEMA_JSON: &str = include_str!("schema.json");

struct OfflineRetriever;

impl Retrieve for OfflineRetriever {
    fn retrieve(
        &self,
        _uri: &Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        Err("External schema retrieval is disabled".into())
    }
}

pub fn adapter_schema_json() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(EMBEDDED_SCHEMA_JSON)
            .expect("Embedded adapter schema must be valid JSON")
    })
}

pub fn adapter_schema_digest() -> &'static str {
    static DIGEST: OnceLock<String> = OnceLock::new();
    DIGEST.get_or_init(|| {
        digest_json(adapter_schema_json()).expect("Embedded adapter schema must canonicalize")
    })
}

fn adapter_validator() -> &'static Validator {
    static VALIDATOR: OnceLock<Validator> = OnceLock::new();
    VALIDATOR.get_or_init(|| {
        jsonschema::draft202012::options()
            .with_retriever(OfflineRetriever)
            .build(adapter_schema_json())
            .expect("Embedded Draft 2020-12 adapter schema must compile offline")
    })
}

pub fn parse_adapter_yaml(yaml: &str) -> Result<ParsedAdapter, AdapterError> {
    let value = parse_strict_yaml_document(yaml)?;
    precheck_root_document(&value, "Adapter")?;
    validate_with_schema(&value)?;
    let config_digest = digest_json(&value)?;
    let raw: RawAdapterDoc = serde_json::from_value(value)
        .map_err(|_| AdapterError::schema("Adapter document structure is invalid"))?;
    let document = raw.into_adapter_doc()?;
    validate_adapter_semantics(&document)?;
    Ok(ParsedAdapter {
        document,
        config_digest,
    })
}

pub fn parse_settings_yaml(yaml: &str) -> Result<ParsedSettings, AdapterError> {
    let value = parse_strict_yaml_document(yaml)?;
    precheck_root_document(&value, "Settings")?;
    validate_with_schema(&value)?;
    let config_digest = digest_json(&value)?;
    let raw: RawSettingsDoc = serde_json::from_value(value)
        .map_err(|_| AdapterError::schema("Settings document structure is invalid"))?;
    let document = raw.into_settings_doc()?;
    Ok(ParsedSettings {
        document,
        config_digest,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawAdapterDoc {
    version: u32,
    kind: String,
    id: String,
    roots: BTreeMap<String, RootKind>,
    sources: BTreeMap<String, SourceSpec>,
    #[serde(default)]
    options: OptionsSpec,
}

impl RawAdapterDoc {
    fn into_adapter_doc(self) -> Result<AdapterDoc, AdapterError> {
        if self.version != SCHEMA_VERSION {
            return Err(AdapterError::new(
                IssueCode::UnsupportedVersion,
                "Unsupported document version",
            ));
        }
        if self.kind != "Adapter" {
            return Err(AdapterError::schema("Expected an Adapter document"));
        }
        Ok(AdapterDoc {
            version: self.version,
            id: self.id,
            roots: self.roots,
            sources: self.sources,
            options: self.options,
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawSettingsDoc {
    version: u32,
    kind: String,
    scope: String,
    #[serde(default)]
    device_id: Option<String>,
    #[serde(default)]
    workspace_id: Option<String>,
    #[serde(default)]
    adapter_id: Option<String>,
    options: OptionsSpec,
}

impl RawSettingsDoc {
    fn into_settings_doc(self) -> Result<SettingsDoc, AdapterError> {
        if self.version != SCHEMA_VERSION {
            return Err(AdapterError::new(
                IssueCode::UnsupportedVersion,
                "Unsupported document version",
            ));
        }
        if self.kind != "Settings" {
            return Err(AdapterError::schema("Expected a Settings document"));
        }
        let scope = match self.scope.as_str() {
            "global" => {
                if self.device_id.is_some()
                    || self.workspace_id.is_some()
                    || self.adapter_id.is_some()
                {
                    return Err(AdapterError::schema(
                        "Global settings must not declare device or workspace identifiers",
                    ));
                }
                SettingsScope::Global
            }
            "device" => {
                if self.workspace_id.is_some() || self.adapter_id.is_some() {
                    return Err(AdapterError::schema(
                        "Device settings must not declare workspace identifiers",
                    ));
                }
                let device_id = self
                    .device_id
                    .ok_or_else(|| AdapterError::schema("Device settings require deviceId"))?;
                SettingsScope::Device { device_id }
            }
            "workspace" => {
                if self.device_id.is_some() {
                    return Err(AdapterError::schema(
                        "Workspace settings must not declare deviceId",
                    ));
                }
                let workspace_id = self.workspace_id.ok_or_else(|| {
                    AdapterError::schema("Workspace settings require workspaceId")
                })?;
                let adapter_id = self
                    .adapter_id
                    .ok_or_else(|| AdapterError::schema("Workspace settings require adapterId"))?;
                SettingsScope::Workspace {
                    workspace_id,
                    adapter_id,
                }
            }
            _ => return Err(AdapterError::schema("Unsupported settings scope")),
        };
        Ok(SettingsDoc {
            version: self.version,
            scope,
            options: self.options,
        })
    }
}

fn precheck_root_document(value: &Value, expected_kind: &str) -> Result<(), AdapterError> {
    let Some(map) = value.as_object() else {
        return Err(AdapterError::schema("Document root must be a mapping"));
    };
    if let Some(version_value) = map.get("version")
        && let Some(number) = version_value.as_number()
        && number.as_u64() != Some(u64::from(SCHEMA_VERSION))
    {
        return Err(AdapterError::new(
            IssueCode::UnsupportedVersion,
            "Unsupported document version",
        ));
    }
    if let Some(kind_value) = map.get("kind")
        && let Some(kind) = kind_value.as_str()
        && kind != expected_kind
    {
        return Err(AdapterError::schema(
            "Document kind does not match the requested type",
        ));
    }
    Ok(())
}

fn validate_with_schema(value: &Value) -> Result<(), AdapterError> {
    if adapter_validator().is_valid(value) {
        Ok(())
    } else {
        Err(AdapterError::schema(
            "Document does not conform to Adapter YAML v1 schema",
        ))
    }
}

fn parse_strict_yaml_document(input: &str) -> Result<Value, AdapterError> {
    if input.len() > MAX_YAML_BYTES {
        return Err(AdapterError::limit("YAML exceeds its byte limit"));
    }
    if input.starts_with('\u{feff}') {
        return Err(AdapterError::bad_input("A UTF-8 BOM is not allowed"));
    }
    if input
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\t' | '\n' | '\r'))
    {
        return Err(AdapterError::bad_input(
            "YAML contains an unsupported control character",
        ));
    }
    let mut parser = YamlEvents::new(input.as_bytes())?;
    let stream = parser.require(YAML_STREAM_START_EVENT)?;
    if unsafe { stream.0.data.stream_start.encoding } != YAML_UTF8_ENCODING {
        return Err(AdapterError::bad_input("Only UTF-8 YAML is allowed"));
    }
    let document = parser.require(YAML_DOCUMENT_START_EVENT)?;
    let header = unsafe { document.0.data.document_start };
    if !header.version_directive.is_null() {
        let version = unsafe { &*header.version_directive };
        if (version.major, version.minor) != (1, 2) {
            return Err(AdapterError::new(
                IssueCode::UnsupportedVersion,
                "Only YAML 1.2 is supported",
            ));
        }
    }
    if header.tag_directives.start != header.tag_directives.end {
        return Err(AdapterError::bad_input(
            "YAML tag directives are not allowed",
        ));
    }
    let node = parser.next()?;
    let value = parser.read_node(node, 1)?;
    parser.require(YAML_DOCUMENT_END_EVENT)?;
    parser.require(YAML_STREAM_END_EVENT)?;
    Ok(value)
}

struct YamlEvents<'input> {
    parser: Box<yaml_parser_t>,
    _input: &'input [u8],
}

impl<'input> YamlEvents<'input> {
    fn new(input: &'input [u8]) -> Result<Self, AdapterError> {
        let mut storage = Box::<yaml_parser_t>::new_uninit();
        if unsafe { yaml_parser_initialize(storage.as_mut_ptr()) }.fail {
            return Err(AdapterError::unavailable(
                "YAML parser could not be initialized",
            ));
        }
        let mut parser = unsafe { storage.assume_init() };
        unsafe { yaml_parser_set_input_string(&mut *parser, input.as_ptr(), input.len() as _) };
        Ok(Self {
            parser,
            _input: input,
        })
    }

    fn next(&mut self) -> Result<YamlEvent, AdapterError> {
        let mut event = MaybeUninit::uninit();
        if unsafe { yaml_parser_parse(&mut *self.parser, event.as_mut_ptr()) }.fail {
            return Err(AdapterError::bad_input("Invalid JSON-compatible YAML"));
        }
        Ok(YamlEvent(unsafe { event.assume_init() }))
    }

    fn require(&mut self, kind: yaml_event_type_t) -> Result<YamlEvent, AdapterError> {
        let event = self.next()?;
        if event.kind() != kind {
            return Err(AdapterError::bad_input(
                "Expected exactly one YAML document",
            ));
        }
        Ok(event)
    }

    fn read_node(&mut self, event: YamlEvent, depth: usize) -> Result<Value, AdapterError> {
        if depth > MAX_YAML_DEPTH {
            return Err(AdapterError::limit("YAML exceeds its node depth limit"));
        }
        match event.kind() {
            YAML_SCALAR_EVENT => parse_scalar(&event),
            YAML_SEQUENCE_START_EVENT => {
                let collection = unsafe { event.0.data.sequence_start };
                require_unadorned(collection.anchor, collection.tag)?;
                let mut values = Vec::new();
                loop {
                    let node = self.next()?;
                    if node.kind() == YAML_SEQUENCE_END_EVENT {
                        break;
                    }
                    values.push(self.read_node(node, depth + 1)?);
                }
                Ok(Value::Array(values))
            }
            YAML_MAPPING_START_EVENT => {
                let collection = unsafe { event.0.data.mapping_start };
                require_unadorned(collection.anchor, collection.tag)?;
                let mut values = Map::new();
                loop {
                    let key = self.next()?;
                    if key.kind() == YAML_MAPPING_END_EVENT {
                        break;
                    }
                    if key.kind() != YAML_SCALAR_EVENT {
                        return Err(AdapterError::bad_input("YAML mapping keys must be strings"));
                    }
                    let Some(key) = self.read_node(key, depth + 1)?.as_str().map(str::to_owned)
                    else {
                        return Err(AdapterError::bad_input("YAML mapping keys must be strings"));
                    };
                    if key == "<<" || values.contains_key(&key) {
                        return Err(AdapterError::bad_input(
                            "Merge keys and duplicate YAML keys are not allowed",
                        ));
                    }
                    let node = self.next()?;
                    values.insert(key, self.read_node(node, depth + 1)?);
                }
                Ok(Value::Object(values))
            }
            YAML_ALIAS_EVENT => Err(AdapterError::bad_input("YAML aliases are not allowed")),
            _ => Err(AdapterError::bad_input("Invalid YAML document node")),
        }
    }
}

impl Drop for YamlEvents<'_> {
    fn drop(&mut self) {
        unsafe { yaml_parser_delete(&mut *self.parser) };
    }
}

struct YamlEvent(yaml_event_t);

impl YamlEvent {
    fn kind(&self) -> yaml_event_type_t {
        self.0.type_
    }
}

impl Drop for YamlEvent {
    fn drop(&mut self) {
        unsafe { yaml_event_delete(&mut self.0) };
    }
}

fn require_unadorned(anchor: *mut u8, tag: *mut u8) -> Result<(), AdapterError> {
    if !anchor.is_null() || !tag.is_null() {
        return Err(AdapterError::bad_input(
            "YAML tags and anchors are not allowed",
        ));
    }
    Ok(())
}

fn parse_scalar(event: &YamlEvent) -> Result<Value, AdapterError> {
    let scalar = unsafe { event.0.data.scalar };
    require_unadorned(scalar.anchor, scalar.tag)?;
    let bytes = unsafe { std::slice::from_raw_parts(scalar.value, scalar.length as usize) };
    let value = std::str::from_utf8(bytes)
        .map_err(|_| AdapterError::bad_input("YAML scalar is not UTF-8"))?;
    if scalar.style != YAML_PLAIN_SCALAR_STYLE {
        return Ok(Value::String(value.to_owned()));
    }
    match value {
        "true" => Ok(Value::Bool(true)),
        "false" => Ok(Value::Bool(false)),
        "null" | "" => Ok(Value::Null),
        _ => parse_plain_non_keyword(value),
    }
}

fn parse_plain_non_keyword(value: &str) -> Result<Value, AdapterError> {
    static DECIMAL: OnceLock<Regex> = OnceLock::new();
    static OTHER_NUMBER: OnceLock<Regex> = OnceLock::new();
    static DATE_OR_TIME: OnceLock<Regex> = OnceLock::new();
    let decimal =
        DECIMAL.get_or_init(|| Regex::new(r"\A-?(?:0|[1-9][0-9]*)\z").expect("decimal pattern"));
    if decimal.is_match(value) {
        let parsed = if value.starts_with('-') {
            value.parse::<i64>().map(Value::from)
        } else {
            value.parse::<u64>().map(Value::from)
        };
        return parsed
            .map_err(|_| AdapterError::bad_input("YAML integer is outside the supported range"));
    }
    let other_number = OTHER_NUMBER.get_or_init(|| Regex::new(
        r"(?i)\A[+-]?(?:0[xob][0-9a-f_]+|(?:[0-9_]+(?:\.[0-9_]*)?|\.[0-9_]+)(?:e[+-]?[0-9_]+)?|\.(?:inf|nan))\z"
    ).expect("unsupported number pattern"));
    let datetime = DATE_OR_TIME.get_or_init(|| {
        Regex::new(r"\A[0-9]{4}-[0-9]{1,2}-[0-9]{1,2}(?:\z|[Tt \t]+[0-9]{1,2}:[0-9]{2}:[0-9]{2})")
            .expect("implicit time pattern")
    });
    if value == "~"
        || ["true", "false", "null"]
            .iter()
            .any(|keyword| value.eq_ignore_ascii_case(keyword))
        || (value.as_bytes().iter().any(u8::is_ascii_digit) || value.contains('.'))
            && other_number.is_match(value)
        || datetime.is_match(value)
    {
        return Err(AdapterError::bad_input(
            "YAML plain scalar is not JSON-compatible",
        ));
    }
    Ok(Value::String(value.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TextEncoding, is_digest};

    const EXAMPLE_A: &str = r#"version: 1
kind: Adapter
id: demo-cli
roots:
  agentdata: agentData
sources:
  session-log:
    kind: textLog
    encoding: jsonl
    rootId: agentdata
    glob: [sessions, '*.jsonl']
    fields:
      id: /record_id
      sessionId: /session_id
      role: /role
      text: /message/text
      timestamp: /observed_at
options:
  capture:
    maxRecordBytes: 32768
"#;

    const EXAMPLE_B: &str = r#"version: 1
kind: Adapter
id: demo-ide
roots:
  agentdata: agentData
sources:
  transcript:
    kind: sqliteSlice
    path:
      rootId: agentdata
      segments: [storage, demo-chat.sqlite]
    tables:
      - name: chat_event
        key: [event_id]
        columns:
          id: event_id
          sessionId: thread_id
          text: body_text
          timestamp: recorded_at
options:
  retain:
    rollbackSnapshots: 10
"#;

    const WORKSPACE_ADAPTER: &str = r#"version: 1
kind: Adapter
id: demo-ws
roots:
  ws: workspace
  globals: globalAssets
sources:
  project-docs:
    kind: workspaceAssets
    base:
      rootId: ws
      segments: [docs]
    include:
      - ['**', '*.md']
    exclude:
      - [drafts, '*.md']
    gitWip: true
  shared-rules:
    kind: workspaceAssets
    base:
      rootId: globals
      segments: []
    include:
      - [rules, '*.md']
"#;

    #[test]
    fn embedded_schema_compiles_offline_with_valid_digest() {
        let schema = adapter_schema_json();
        assert_eq!(schema["$schema"], SCHEMA_DIALECT);
        assert_eq!(schema["$id"], SCHEMA_ID);
        assert!(is_digest(adapter_schema_digest()));
        let validator = adapter_validator();
        let parsed = parse_adapter_yaml(EXAMPLE_A).unwrap();
        assert!(is_digest(&parsed.config_digest));
        assert!(validator.is_valid(&parse_strict_yaml_document(EXAMPLE_A).unwrap()));
    }

    #[test]
    fn parses_examples_and_workspace_assets_and_utf8_lines() {
        let parsed_a = parse_adapter_yaml(EXAMPLE_A).unwrap();
        assert_eq!(parsed_a.document.version, 1);
        assert_eq!(parsed_a.document.id, "demo-cli");
        assert_eq!(
            parsed_a.document.roots.get("agentdata"),
            Some(&RootKind::AgentData)
        );
        assert_eq!(
            parsed_a
                .document
                .options
                .capture
                .as_ref()
                .and_then(|c| c.max_record_bytes),
            Some(32_768)
        );
        match &parsed_a.document.sources["session-log"] {
            SourceSpec::TextLog(spec) => {
                assert_eq!(spec.encoding, TextEncoding::Jsonl);
                assert_eq!(spec.glob.segments(), &["sessions", "*.jsonl"]);
                assert_eq!(
                    spec.fields.as_ref().map(|f| f.text.as_str()),
                    Some("/message/text")
                );
            }
            other => panic!("unexpected source: {other:?}"),
        }

        let parsed_b = parse_adapter_yaml(EXAMPLE_B).unwrap();
        assert_eq!(parsed_b.document.id, "demo-ide");
        match &parsed_b.document.sources["transcript"] {
            SourceSpec::SqliteSlice(spec) => {
                assert_eq!(spec.path.segments(), &["storage", "demo-chat.sqlite"]);
                assert_eq!(spec.tables.len(), 1);
                assert_eq!(spec.tables[0].name, "chat_event");
                assert_eq!(spec.tables[0].key, vec!["event_id"]);
            }
            other => panic!("unexpected source: {other:?}"),
        }

        let parsed_ws = parse_adapter_yaml(WORKSPACE_ADAPTER).unwrap();
        assert_eq!(parsed_ws.document.options, OptionsSpec::default());
        match &parsed_ws.document.sources["project-docs"] {
            SourceSpec::WorkspaceAssets(spec) => {
                assert!(spec.git_wip);
                assert_eq!(spec.exclude.len(), 1);
            }
            other => panic!("unexpected source: {other:?}"),
        }
        match &parsed_ws.document.sources["shared-rules"] {
            SourceSpec::WorkspaceAssets(spec) => {
                assert!(!spec.git_wip);
                assert!(spec.base.segments().is_empty());
            }
            other => panic!("unexpected source: {other:?}"),
        }

        let utf8_lines = r#"version: 1
kind: Adapter
id: demo-lines
roots:
  logs: agentData
sources:
  plain:
    kind: textLog
    encoding: utf8-lines
    rootId: logs
    glob: [transcripts, '?.log']
    expectedFingerprint: sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
"#;
        let parsed_lines = parse_adapter_yaml(utf8_lines).unwrap();
        match &parsed_lines.document.sources["plain"] {
            SourceSpec::TextLog(spec) => {
                assert_eq!(spec.encoding, TextEncoding::Utf8Lines);
                assert!(spec.fields.is_none());
                assert!(spec.expected_fingerprint.is_some());
            }
            other => panic!("unexpected source: {other:?}"),
        }
    }

    #[test]
    fn parses_all_three_settings_scopes_and_rejects_cross_kind() {
        let global_yaml = r#"version: 1
kind: Settings
scope: global
options:
  graphEnabled: false
  capture:
    maxScanFiles: 5000
"#;
        let device_yaml = r#"version: 1
kind: Settings
scope: device
deviceId: dev-01
options:
  retain:
    rollbackSnapshots: 20
"#;
        let workspace_yaml = r#"version: 1
kind: Settings
scope: workspace
workspaceId: ws-01
adapterId: demo-cli
options:
  handoffEnabled: true
"#;

        let g = parse_settings_yaml(global_yaml).unwrap();
        assert_eq!(g.document.scope, SettingsScope::Global);
        assert_eq!(g.document.options.graph_enabled, Some(false));
        assert!(is_digest(&g.config_digest));

        let d = parse_settings_yaml(device_yaml).unwrap();
        assert_eq!(
            d.document.scope,
            SettingsScope::Device {
                device_id: "dev-01".into()
            }
        );

        let w = parse_settings_yaml(workspace_yaml).unwrap();
        assert_eq!(
            w.document.scope,
            SettingsScope::Workspace {
                workspace_id: "ws-01".into(),
                adapter_id: "demo-cli".into()
            }
        );

        assert_eq!(
            parse_adapter_yaml(global_yaml).unwrap_err().code,
            IssueCode::Schema
        );
        assert_eq!(
            parse_settings_yaml(EXAMPLE_A).unwrap_err().code,
            IssueCode::Schema
        );
    }

    #[test]
    fn jcs_digest_is_independent_of_comments_layout_quotes_and_key_order() {
        let reordered_and_commented = r#"%YAML 1.2
---
# header comment with &anchor *alias !tag True 2025-01-01 <<
options:
  capture:
    maxRecordBytes: 32768 # trailing comment
sources:
  "session-log":
    fields:
      timestamp: '/observed_at'
      text: "/message/text"
      role: /role
      sessionId: /session_id
      id: /record_id
    glob:
      - sessions
      - "*.jsonl"
    rootId: agentdata
    encoding: jsonl
    kind: textLog
roots: { agentdata: agentData }
id: 'demo-cli'
kind: Adapter
version: 1
...
# footer comment
"#;
        let json_compact = r#"{"version":1,"kind":"Adapter","id":"demo-cli","roots":{"agentdata":"agentData"},"sources":{"session-log":{"kind":"textLog","encoding":"jsonl","rootId":"agentdata","glob":["sessions","*.jsonl"],"fields":{"id":"/record_id","sessionId":"/session_id","role":"/role","text":"/message/text","timestamp":"/observed_at"}}},"options":{"capture":{"maxRecordBytes":32768}}}"#;

        let a = parse_adapter_yaml(EXAMPLE_A).unwrap();
        let b = parse_adapter_yaml(reordered_and_commented).unwrap();
        let c = parse_adapter_yaml(json_compact).unwrap();
        assert_eq!(a.config_digest, b.config_digest);
        assert_eq!(a.config_digest, c.config_digest);
        assert_eq!(a.document, b.document);
        assert_eq!(a.document, c.document);
    }

    #[test]
    fn preserves_utf8_strings_without_unicode_normalization() {
        let nfd_yaml = "version: 1\nkind: Adapter\nid: demo-utf8\nroots:\n  logs: agentData\nsources:\n  s:\n    kind: textLog\n    encoding: utf8-lines\n    rootId: logs\n    glob: ['e\u{0301}.log', '2025-01-01', '&literal', '*literal', '!literal', '<<', 'True']\n";
        let parsed = parse_adapter_yaml(nfd_yaml).unwrap();
        match &parsed.document.sources["s"] {
            SourceSpec::TextLog(spec) => {
                assert_eq!(spec.glob.segments()[0], "e\u{0301}.log");
                assert_ne!(spec.glob.segments()[0], "\u{00e9}.log");
                assert_eq!(spec.glob.segments()[1], "2025-01-01");
                assert_eq!(spec.glob.segments()[2], "&literal");
                assert_eq!(spec.glob.segments()[3], "*literal");
                assert_eq!(spec.glob.segments()[4], "!literal");
                assert_eq!(spec.glob.segments()[5], "<<");
                assert_eq!(spec.glob.segments()[6], "True");
            }
            other => panic!("unexpected source: {other:?}"),
        }
    }

    #[test]
    fn allows_block_scalars_containing_yaml_indicator_characters() {
        let block_scalar_yaml = r#"version: 1
kind: Adapter
id: >-
  demo-block
roots:
  logs: agentData
sources:
  s:
    kind: textLog
    encoding: utf8-lines
    rootId: logs
    glob:
      - |-
        not &anchor *alias !tag True 2025-01-01
"#;
        let parsed = parse_adapter_yaml(block_scalar_yaml).unwrap();
        assert_eq!(parsed.document.id, "demo-block");
        match &parsed.document.sources["s"] {
            SourceSpec::TextLog(spec) => {
                assert_eq!(
                    spec.glob.segments()[0],
                    "not &anchor *alias !tag True 2025-01-01"
                );
            }
            other => panic!("unexpected source: {other:?}"),
        }
    }

    #[test]
    fn rejects_strict_yaml_forbidden_features() {
        let bom = format!("\u{FEFF}{EXAMPLE_A}");
        assert_eq!(
            parse_adapter_yaml(&bom).unwrap_err().code,
            IssueCode::BadInput
        );

        let oversized = format!("{EXAMPLE_A}# {}", "a".repeat(MAX_YAML_BYTES));
        assert_eq!(
            parse_adapter_yaml(&oversized).unwrap_err().code,
            IssueCode::Limit
        );

        let deep_flow = format!(
            "{}{}",
            "[".repeat(MAX_YAML_DEPTH + 1),
            "]".repeat(MAX_YAML_DEPTH + 1)
        );
        assert_eq!(
            parse_adapter_yaml(&deep_flow).unwrap_err().code,
            IssueCode::Limit
        );

        let mut deep_block = String::new();
        for level in 0..=MAX_YAML_DEPTH {
            deep_block.push_str(&" ".repeat(level * 2));
            deep_block.push_str(&format!("k{level}:\n"));
        }
        deep_block.push_str(&" ".repeat((MAX_YAML_DEPTH + 1) * 2));
        deep_block.push_str("leaf\n");
        assert_eq!(
            parse_adapter_yaml(&deep_block).unwrap_err().code,
            IssueCode::Limit
        );

        let duplicate_key = format!("{EXAMPLE_A}id: other-cli\n");
        assert_eq!(
            parse_adapter_yaml(&duplicate_key).unwrap_err().code,
            IssueCode::BadInput
        );

        let nested_duplicate = EXAMPLE_A.replace(
            "text: /message/text",
            "text: /message/text\n      text: /message/other",
        );
        assert_eq!(
            parse_adapter_yaml(&nested_duplicate).unwrap_err().code,
            IssueCode::BadInput
        );

        let unused_anchor = EXAMPLE_A.replace("id: demo-cli", "id: &a demo-cli");
        assert_eq!(
            parse_adapter_yaml(&unused_anchor).unwrap_err().code,
            IssueCode::BadInput
        );

        let alias_bomb = "a: &a [1, 1]\nb: [*a, *a]\n";
        assert_eq!(
            parse_adapter_yaml(alias_bomb).unwrap_err().code,
            IssueCode::BadInput
        );

        for tagged in [
            EXAMPLE_A.replace("id: demo-cli", "id: !!str demo-cli"),
            EXAMPLE_A.replace("version: 1", "version: !!int 1"),
            EXAMPLE_A.replace("id: demo-cli", "id: !custom demo-cli"),
            EXAMPLE_A.replace("roots:", "roots: !!map"),
            format!("%TAG !e! tag:example.com,2000:\n---\n{EXAMPLE_A}"),
        ] {
            assert_eq!(
                parse_adapter_yaml(&tagged).unwrap_err().code,
                IssueCode::BadInput,
                "{tagged}"
            );
        }

        let merge_key = "version: 1\nkind: Adapter\nid: demo\n<<: { version: 1 }\n";
        assert_eq!(
            parse_adapter_yaml(merge_key).unwrap_err().code,
            IssueCode::BadInput
        );

        let multi_doc = format!("---\n{EXAMPLE_A}---\n{EXAMPLE_A}");
        assert_eq!(
            parse_adapter_yaml(&multi_doc).unwrap_err().code,
            IssueCode::BadInput
        );

        let trailing_after_end = format!("{EXAMPLE_A}...\nversion: 1\n");
        assert_eq!(
            parse_adapter_yaml(&trailing_after_end).unwrap_err().code,
            IssueCode::BadInput
        );

        let yaml_1_1 = format!("%YAML 1.1\n---\n{EXAMPLE_A}");
        assert_eq!(
            parse_adapter_yaml(&yaml_1_1).unwrap_err().code,
            IssueCode::UnsupportedVersion
        );

        let lone_surrogate = EXAMPLE_A.replace("sessions", "\"\\uD800\"");
        assert_eq!(
            parse_adapter_yaml(&lone_surrogate).unwrap_err().code,
            IssueCode::BadInput
        );

        let non_string_key = EXAMPLE_A.replace("agentdata: agentData", "123: agentData");
        assert_eq!(
            parse_adapter_yaml(&non_string_key).unwrap_err().code,
            IssueCode::BadInput
        );

        let bool_key = EXAMPLE_A.replace("agentdata: agentData", "true: agentData");
        assert_eq!(
            parse_adapter_yaml(&bool_key).unwrap_err().code,
            IssueCode::BadInput
        );

        let complex_key = "? [a, b]\n: 1\n";
        assert_eq!(
            parse_adapter_yaml(complex_key).unwrap_err().code,
            IssueCode::BadInput
        );

        for bad_bool in ["True", "TRUE", "False", "FALSE"] {
            let yaml = format!(
                "version: 1\nkind: Settings\nscope: global\noptions:\n  graphEnabled: {bad_bool}\n"
            );
            assert_eq!(
                parse_settings_yaml(&yaml).unwrap_err().code,
                IssueCode::BadInput
            );
        }

        for bad_null in ["~", "Null", "NULL"] {
            let yaml = format!("version: 1\nkind: Settings\nscope: global\noptions: {bad_null}\n");
            assert_eq!(
                parse_settings_yaml(&yaml).unwrap_err().code,
                IssueCode::BadInput
            );
        }

        for bad_number in [
            "1.0", "1e0", "0x1", "0o1", "0b1", "+1", ".inf", "-.inf", ".nan",
        ] {
            let yaml = EXAMPLE_A.replace("version: 1", &format!("version: {bad_number}"));
            assert_eq!(
                parse_adapter_yaml(&yaml).unwrap_err().code,
                IssueCode::BadInput,
                "expected rejection for {bad_number}"
            );
        }

        let float_record_bytes = EXAMPLE_A.replace("32768", "32768.0");
        assert_eq!(
            parse_adapter_yaml(&float_record_bytes).unwrap_err().code,
            IssueCode::BadInput
        );

        let sci_record_bytes = EXAMPLE_A.replace("32768", "3.2768e4");
        assert_eq!(
            parse_adapter_yaml(&sci_record_bytes).unwrap_err().code,
            IssueCode::BadInput
        );

        for ts in [
            "2025-01-01",
            "2025-01-01T12:34:56Z",
            "2025-01-01 12:34:56+08:00",
        ] {
            let yaml = EXAMPLE_A.replace("sessions", ts);
            assert_eq!(
                parse_adapter_yaml(&yaml).unwrap_err().code,
                IssueCode::BadInput,
                "expected implicit timestamp rejection for {ts}"
            );
        }
    }

    #[test]
    fn rejects_schema_version_unknown_fields_and_semantic_violations() {
        let wrong_version = EXAMPLE_A.replace("version: 1", "version: 2");
        assert_eq!(
            parse_adapter_yaml(&wrong_version).unwrap_err().code,
            IssueCode::UnsupportedVersion
        );

        let unknown_field = format!("{EXAMPLE_A}extra: true\n");
        assert_eq!(
            parse_adapter_yaml(&unknown_field).unwrap_err().code,
            IssueCode::Schema
        );

        let null_option =
            "version: 1\nkind: Settings\nscope: global\noptions:\n  graphEnabled: null\n";
        assert_eq!(
            parse_settings_yaml(null_option).unwrap_err().code,
            IssueCode::Schema
        );

        let undeclared_root = EXAMPLE_A.replace("rootId: agentdata", "rootId: missing");
        assert_eq!(
            parse_adapter_yaml(&undeclared_root).unwrap_err().code,
            IssueCode::Schema
        );

        let wrong_root_kind = EXAMPLE_A.replace("agentdata: agentData", "agentdata: workspace");
        assert_eq!(
            parse_adapter_yaml(&wrong_root_kind).unwrap_err().code,
            IssueCode::Schema
        );

        let git_wip_on_global = WORKSPACE_ADAPTER.replace(
            "include:\n      - [rules, '*.md']",
            "include:\n      - [rules, '*.md']\n    gitWip: true",
        );
        assert_eq!(
            parse_adapter_yaml(&git_wip_on_global).unwrap_err().code,
            IssueCode::Schema
        );

        let double_globstar = WORKSPACE_ADAPTER.replace("['**', '*.md']", "['**', 'sub', '**']");
        assert_eq!(
            parse_adapter_yaml(&double_globstar).unwrap_err().code,
            IssueCode::Schema
        );

        let dup_sqlite_table = EXAMPLE_B.replace(
            "options:",
            "      - name: Chat_Event\n        key: [event_id]\n        columns:\n          id: event_id\n          sessionId: thread_id\n          text: body_text\noptions:",
        );
        assert_eq!(
            parse_adapter_yaml(&dup_sqlite_table).unwrap_err().code,
            IssueCode::Schema
        );

        let key_not_projected = EXAMPLE_B.replace("key: [event_id]", "key: [missing_col]");
        assert_eq!(
            parse_adapter_yaml(&key_not_projected).unwrap_err().code,
            IssueCode::Schema
        );

        let dup_key_case = EXAMPLE_B.replace("key: [event_id]", "key: [event_id, Event_Id]");
        assert_eq!(
            parse_adapter_yaml(&dup_key_case).unwrap_err().code,
            IssueCode::Schema
        );

        let utf8_lines_with_fields = EXAMPLE_A.replace("encoding: jsonl", "encoding: utf8-lines");
        assert_eq!(
            parse_adapter_yaml(&utf8_lines_with_fields)
                .unwrap_err()
                .code,
            IssueCode::Schema
        );

        let invalid_json_pointer = EXAMPLE_A.replace("/message/text", "message/text");
        assert_eq!(
            parse_adapter_yaml(&invalid_json_pointer).unwrap_err().code,
            IssueCode::Schema
        );

        let dotdot_segment =
            EXAMPLE_B.replace("[storage, demo-chat.sqlite]", "[.., demo-chat.sqlite]");
        assert_eq!(
            parse_adapter_yaml(&dotdot_segment).unwrap_err().code,
            IssueCode::Schema
        );
    }
}
