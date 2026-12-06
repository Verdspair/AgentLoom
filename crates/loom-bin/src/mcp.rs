use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use loom_adapter::{
    Candidate, Envelope, GetAdapterSchemaRequest, InspectAgentDirRequest, Issue, IssueCode,
    Operation, PolicyCaps, ProposeRequest, SCHEMA_DIALECT, SCHEMA_VERSION, ScanLimits,
    SchemaResult, Scope, Status, adapter_schema_digest, adapter_schema_json, is_slug,
};
use loom_core::engine::{DryRunLayerOptions, LoomEngine};
use serde::{Deserialize, Serialize};

use crate::local_preview::{discover_local_apps, preview_app_scope};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpNamespace {
    Handoff,
    Adapter,
}

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    jsonrpc: String,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Value>,
}

pub struct McpServer {
    namespace: McpNamespace,
    engine: LoomEngine,
    root_grants: BTreeMap<String, PathBuf>,
}

impl McpServer {
    pub fn open(namespace: McpNamespace, data_dir: &Path) -> anyhow::Result<Self> {
        let engine = LoomEngine::open(data_dir)?;
        Ok(Self {
            namespace,
            engine,
            root_grants: BTreeMap::new(),
        })
    }

    pub fn register_root_grant(&mut self, grant_id: impl Into<String>, path: PathBuf) {
        self.root_grants.insert(grant_id.into(), path);
    }

    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(_) => {
                let resp = JsonRpcResponse {
                    jsonrpc: "2.0",
                    id: Value::Null,
                    result: None,
                    error: Some(json!({"code": -32700, "message": "Parse error"})),
                };
                return serde_json::to_string(&resp).ok();
            }
        };
        if req.jsonrpc != "2.0" {
            let resp = JsonRpcResponse {
                jsonrpc: "2.0",
                id: req.id.unwrap_or(Value::Null),
                result: None,
                error: Some(json!({"code": -32600, "message": "Invalid JSON-RPC version"})),
            };
            return serde_json::to_string(&resp).ok();
        }
        let id = req.id?;
        let response = match req.method.as_str() {
            "initialize" => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(json!({
                    "protocolVersion": "2025-03-26",
                    "serverInfo": {
                        "name": match self.namespace {
                            McpNamespace::Handoff => "agentloom-handoff-mcp",
                            McpNamespace::Adapter => "agentloom-adapter-mcp",
                        },
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "capabilities": {
                        "tools": {},
                        "resources": if self.namespace == McpNamespace::Handoff { json!({}) } else { Value::Null }
                    }
                })),
                error: None,
            },
            "tools/list" => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(self.list_tools()),
                error: None,
            },
            "tools/call" => {
                let name = req
                    .params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let args = req
                    .params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let res = self.call_tool(name, args);
                JsonRpcResponse {
                    jsonrpc: "2.0",
                    id,
                    result: Some(res),
                    error: None,
                }
            }
            "resources/templates/list" => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(self.list_resource_templates()),
                error: None,
            },
            "resources/read" => {
                let uri = req
                    .params
                    .get("uri")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                match self.read_resource(uri) {
                    Ok(val) => JsonRpcResponse {
                        jsonrpc: "2.0",
                        id,
                        result: Some(val),
                        error: None,
                    },
                    Err((code, msg)) => JsonRpcResponse {
                        jsonrpc: "2.0",
                        id,
                        result: None,
                        error: Some(json!({"code": code, "message": msg})),
                    },
                }
            }
            _ => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: None,
                error: Some(json!({"code": -32601, "message": "Method not found"})),
            },
        };
        serde_json::to_string(&response).ok()
    }

    pub fn run_stdio(&mut self) -> io::Result<()> {
        let stdin = io::stdin();
        let mut stdout = io::stdout();
        for line in stdin.lock().lines() {
            let line = line?;
            if let Some(reply) = self.handle_line(&line) {
                writeln!(stdout, "{reply}")?;
                stdout.flush()?;
            }
        }
        Ok(())
    }

    fn list_tools(&self) -> Value {
        match self.namespace {
            McpNamespace::Handoff => json!({
                "tools": [
                    {
                        "name": "read_handoff",
                        "description": "Read authorized Universal Handoff Layer v1.0 records for a workspace checkpoint.",
                        "annotations": {"readOnlyHint": true},
                        "inputSchema": {
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["workspaceId", "checkpointRef"],
                            "properties": {
                                "workspaceId": {"type": "string"},
                                "checkpointRef": {"type": "string"},
                                "kind": {"enum": ["SessionDigest", "TaskGraph", "WorkspaceCheckpoint", "EnvFingerprint"]},
                                "limit": {"type": "integer", "minimum": 1, "maximum": 100},
                                "cursor": {"type": "string", "minLength": 1, "maxLength": 512}
                            }
                        }
                    }
                ]
            }),
            McpNamespace::Adapter => json!({
                "tools": [
                    {
                        "name": "discover_local_apps",
                        "description": "Read-only generic scan of standard local user app data folders to discover AI tools, workspace counts, and session counts without vendor presets.",
                        "annotations": {"readOnlyHint": true},
                        "inputSchema": {
                            "type": "object",
                            "additionalProperties": false,
                            "properties": {}
                        }
                    },
                    {
                        "name": "preview_app_scope",
                        "description": "Read-only preview of workspaces and standalone sessions inside a local AI tool data directory before discussing sync requirements with the user.",
                        "annotations": {"readOnlyHint": true},
                        "inputSchema": {
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["directoryPath"],
                            "properties": {
                                "directoryPath": {"type": "string", "minLength": 1}
                            }
                        }
                    },
                    {
                        "name": "inspect_agent_dir",
                        "description": "Read-only bounded structural inspection of a locally granted directory handle.",
                        "annotations": {"readOnlyHint": true},
                        "inputSchema": {
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["apiVersion", "rootGrant"],
                            "properties": {
                                "apiVersion": {"const": 1},
                                "rootGrant": {"type": "string"}
                            }
                        }
                    },
                    {
                        "name": "get_adapter_schema",
                        "description": "Return the offline Adapter YAML v1 Draft 2020-12 JSON Schema.",
                        "annotations": {"readOnlyHint": true},
                        "inputSchema": {
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["apiVersion"],
                            "properties": {
                                "apiVersion": {"const": 1}
                            }
                        }
                    },
                    {
                        "name": "dry_run_adapter",
                        "description": "Validate and dry-run a candidate Adapter YAML without modifying active configuration.",
                        "annotations": {"readOnlyHint": true},
                        "inputSchema": {"type": "object"}
                    },
                    {
                        "name": "propose_adapter",
                        "description": "Submit a validated plan as a pending draft for local human review and approval.",
                        "inputSchema": {"type": "object"}
                    }
                ]
            }),
        }
    }

    fn list_resource_templates(&self) -> Value {
        match self.namespace {
            McpNamespace::Handoff => json!({
                "resourceTemplates": [
                    {
                        "uriTemplate": "agentloom://workspace/{workspaceId}/handoff/{checkpointRef}/{kind}/{id}",
                        "name": "AgentLoom UHL Record",
                        "mimeType": "application/json"
                    }
                ]
            }),
            McpNamespace::Adapter => json!({"resourceTemplates": []}),
        }
    }

    fn read_resource(&self, uri: &str) -> Result<Value, (i32, &'static str)> {
        if self.namespace != McpNamespace::Handoff {
            return Err((-32601, "Resource reading is disabled in adapter namespace"));
        }
        let rest = uri
            .strip_prefix("agentloom://workspace/")
            .ok_or((-32602, "Resource unavailable or unauthorized"))?;
        if rest.contains('?') || rest.contains('#') || rest.contains('%') || rest.contains("..") {
            return Err((-32602, "Resource unavailable or unauthorized"));
        }
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() != 5 || parts[1] != "handoff" {
            return Err((-32602, "Resource unavailable or unauthorized"));
        }
        let (ws, cp, kind, id) = (parts[0], parts[2], parts[3], parts[4]);
        if !is_slug(ws)
            || !matches!(
                kind,
                "SessionDigest" | "TaskGraph" | "WorkspaceCheckpoint" | "EnvFingerprint"
            )
        {
            return Err((-32602, "Resource unavailable or unauthorized"));
        }
        let rec = self
            .engine
            .catalog
            .get_uhl_record(ws, cp, kind, id)
            .map_err(|_| (-32603, "Resource unavailable or unauthorized"))?
            .ok_or((-32002, "Resource unavailable or unauthorized"))?;
        Ok(json!({
            "contents": [
                {
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string(&rec).unwrap_or_default()
                }
            ]
        }))
    }

    fn call_tool(&mut self, name: &str, args: Value) -> Value {
        match self.namespace {
            McpNamespace::Handoff => {
                if name != "read_handoff" {
                    return mcp_error("Tool not available in handoff namespace");
                }
                self.tool_read_handoff(args)
            }
            McpNamespace::Adapter => match name {
                "discover_local_apps" => self.tool_discover_local_apps(),
                "preview_app_scope" => self.tool_preview_app_scope(args),
                "inspect_agent_dir" => self.tool_inspect_agent_dir(args),
                "get_adapter_schema" => self.tool_get_adapter_schema(args),
                "dry_run_adapter" => self.tool_dry_run_adapter(args),
                "propose_adapter" => self.tool_propose_adapter(args),
                _ => mcp_error("Tool not available in adapter namespace"),
            },
        }
    }

    fn tool_read_handoff(&self, args: Value) -> Value {
        let Some(obj) = args.as_object() else {
            return mcp_error("Invalid arguments");
        };
        for key in obj.keys() {
            if !matches!(
                key.as_str(),
                "workspaceId" | "checkpointRef" | "kind" | "limit" | "cursor"
            ) {
                return mcp_error("Unknown parameter rejected");
            }
        }
        let Some(ws) = obj.get("workspaceId").and_then(Value::as_str) else {
            return mcp_error("workspaceId required");
        };
        let Some(cp) = obj.get("checkpointRef").and_then(Value::as_str) else {
            return mcp_error("checkpointRef required");
        };
        let kind = obj.get("kind").and_then(Value::as_str);
        let limit = obj
            .get("limit")
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .unwrap_or(20)
            .clamp(1, 100);
        let offset = match obj.get("cursor").and_then(Value::as_str) {
            Some(c) => match decode_cursor(c) {
                Some(o) => o,
                None => return mcp_error("Invalid cursor"),
            },
            None => 0,
        };
        match self
            .engine
            .catalog
            .list_uhl_records(ws, cp, kind, limit + 1, offset)
        {
            Ok(mut recs) => {
                let has_more = recs.len() > limit;
                if has_more {
                    recs.truncate(limit);
                }
                let mut structured = json!({
                    "workspaceId": ws,
                    "checkpointRef": cp,
                    "records": recs,
                });
                if has_more && let Some(m) = structured.as_object_mut() {
                    m.insert(
                        "nextCursor".into(),
                        Value::String(encode_cursor(offset + limit)),
                    );
                }
                json!({
                    "content": [{"type": "text", "text": format!("Returned {} UHL records", structured["records"].as_array().map(|a| a.len()).unwrap_or(0))}],
                    "structuredContent": structured,
                    "isError": false
                })
            }
            Err(_) => mcp_error("Resource unavailable or unauthorized"),
        }
    }

    fn tool_discover_local_apps(&self) -> Value {
        let apps = discover_local_apps();
        json!({
            "content": [{"type": "text", "text": format!("Discovered {} local AI app candidate(s)", apps.len())}],
            "structuredContent": { "apps": apps },
            "isError": false
        })
    }

    fn tool_preview_app_scope(&self, args: Value) -> Value {
        let Some(dir) = args.get("directoryPath").and_then(Value::as_str) else {
            return mcp_error("directoryPath required");
        };
        match preview_app_scope(dir) {
            Ok(preview) => json!({
                "content": [{"type": "text", "text": format!("Previewed {} session(s) across {} workspace(s)", preview.total_sessions, preview.workspaces.len())}],
                "structuredContent": preview,
                "isError": false
            }),
            Err(err) => mcp_error(&err),
        }
    }

    fn tool_inspect_agent_dir(&mut self, args: Value) -> Value {
        let req: InspectAgentDirRequest = match serde_json::from_value(args) {
            Ok(r) => r,
            Err(_) => {
                return mcp_envelope(Envelope::<Value>::error(
                    Operation::Inspect,
                    Status::Invalid,
                    vec![Issue::error(
                        IssueCode::BadInput,
                        "invalid inspect_agent_dir input",
                    )],
                ));
            }
        };
        if req.validate().is_err() {
            return mcp_envelope(Envelope::<Value>::error(
                Operation::Inspect,
                Status::Invalid,
                vec![Issue::error(IssueCode::BadInput, "invalid rootGrant")],
            ));
        }
        let Some(granted_dir) = self.root_grants.get(&req.root_grant).cloned() else {
            return mcp_envelope(Envelope::<Value>::error(
                Operation::Inspect,
                Status::Blocked,
                vec![Issue::error(
                    IssueCode::Denied,
                    "rootGrant is not authorized in this session",
                )],
            ));
        };
        let env = self.engine.inspect_dir(
            &granted_dir,
            Scope {
                workspace_id: "local-mcp".into(),
                device_id: "local-device".into(),
            },
            &ScanLimits::default(),
        );
        mcp_envelope(env)
    }

    fn tool_get_adapter_schema(&self, args: Value) -> Value {
        let req: GetAdapterSchemaRequest = match serde_json::from_value(args) {
            Ok(r) => r,
            Err(_) => {
                return mcp_envelope(Envelope::<Value>::error(
                    Operation::Schema,
                    Status::Invalid,
                    vec![Issue::error(
                        IssueCode::BadInput,
                        "invalid get_adapter_schema input",
                    )],
                ));
            }
        };
        if req.validate().is_err() {
            return mcp_envelope(Envelope::<Value>::error(
                Operation::Schema,
                Status::Invalid,
                vec![Issue::error(
                    IssueCode::UnsupportedVersion,
                    "unsupported apiVersion",
                )],
            ));
        }
        mcp_envelope(Envelope::ok(
            Operation::Schema,
            SchemaResult {
                schema_version: SCHEMA_VERSION,
                dialect: SCHEMA_DIALECT.to_string(),
                schema_digest: adapter_schema_digest().to_string(),
                schema: adapter_schema_json().clone(),
            },
        ))
    }

    fn tool_dry_run_adapter(&mut self, args: Value) -> Value {
        let cand: Candidate = match serde_json::from_value(args) {
            Ok(c) => c,
            Err(_) => {
                return mcp_envelope(Envelope::<Value>::error(
                    Operation::DryRun,
                    Status::Invalid,
                    vec![Issue::error(IssueCode::BadInput, "invalid Candidate input")],
                ));
            }
        };
        let scope = cand.scope.clone();
        let env = self.engine.dry_run_adapter(
            &cand,
            scope,
            &DryRunLayerOptions::default(),
            &PolicyCaps::default(),
            &ScanLimits::default(),
        );
        mcp_envelope(env)
    }

    fn tool_propose_adapter(&mut self, args: Value) -> Value {
        let req: ProposeRequest = match serde_json::from_value(args) {
            Ok(r) => r,
            Err(_) => {
                return mcp_envelope(Envelope::<Value>::error(
                    Operation::Propose,
                    Status::Invalid,
                    vec![Issue::error(
                        IssueCode::BadInput,
                        "invalid ProposeRequest input",
                    )],
                ));
            }
        };
        mcp_envelope(self.engine.propose_adapter_draft(&req))
    }
}

fn mcp_envelope<T: Serialize>(env: Envelope<T>) -> Value {
    let is_err = env.status.is_error();
    let structured = serde_json::to_value(&env).unwrap_or(Value::Null);
    json!({
        "content": [{"type": "text", "text": format!("operation={} status={:?}", structured["operation"], env.status)}],
        "structuredContent": structured,
        "isError": is_err
    })
}

fn mcp_error(msg: &str) -> Value {
    json!({
        "content": [{"type": "text", "text": msg}],
        "isError": true
    })
}

fn encode_cursor(offset: usize) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!("off:{offset}"))
}

fn decode_cursor(cursor: &str) -> Option<usize> {
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(cursor)
        .ok()?;
    let text = String::from_utf8(bytes).ok()?;
    text.strip_prefix("off:")?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use loom_core::catalog::BatchPublishMeta;
    use loom_core::uhl::{UhlBatch, seal_uhl_record};

    #[test]
    fn isolates_handoff_and_adapter_namespaces_strictly() {
        let tmp = tempfile::tempdir().unwrap();
        let mut handoff_srv = McpServer::open(McpNamespace::Handoff, tmp.path()).unwrap();

        let digest = seal_uhl_record(json!({
            "kind": "SessionDigest",
            "version": "1.0",
            "workspaceId": "demo-app",
            "checkpointRef": "cp-01",
            "derivation": {"recipeId": "demo", "recipeVersion": "1.0.0", "policyRef": "pol-1"},
            "completeness": "complete",
            "provenance": [{"sourceRef": "src-1", "origin": "observed", "completeness": "complete"}],
            "sessionRef": "sess-1",
            "branchHeads": [],
            "goal": {
                "text": "Handoff MCP test",
                "provenance": {"sourceRef": "src-1", "origin": "user_declared", "completeness": "complete"}
            },
            "decisions": [],
            "taskRefs": [],
            "evidence": [],
            "unresolved": [],
            "privacyLabels": ["workspace"]
        }))
        .unwrap();
        let rec_id = digest["id"].as_str().unwrap().to_string();
        handoff_srv
            .engine
            .catalog
            .publish_uhl_batch(
                &UhlBatch {
                    workspace_id: "demo-app".into(),
                    checkpoint_ref: "cp-01".into(),
                    records: vec![digest],
                },
                &BatchPublishMeta {
                    adapter_id: "demo-cli".into(),
                    device_id: "alice-mac".into(),
                    published_at: Utc::now(),
                },
            )
            .unwrap();

        let read_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "read_handoff",
                "arguments": {"workspaceId": "demo-app", "checkpointRef": "cp-01"}
            }
        });
        let reply: Value =
            serde_json::from_str(&handoff_srv.handle_line(&read_req.to_string()).unwrap()).unwrap();
        assert_eq!(reply["result"]["isError"], false);
        assert_eq!(
            reply["result"]["structuredContent"]["records"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        let res_req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "resources/read",
            "params": {
                "uri": format!("agentloom://workspace/demo-app/handoff/cp-01/SessionDigest/{rec_id}")
            }
        });
        let res_reply: Value =
            serde_json::from_str(&handoff_srv.handle_line(&res_req.to_string()).unwrap()).unwrap();
        assert!(
            res_reply["result"]["contents"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Handoff MCP test")
        );

        let cross_req = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "get_adapter_schema", "arguments": {"apiVersion": 1}}
        });
        let cross_reply: Value =
            serde_json::from_str(&handoff_srv.handle_line(&cross_req.to_string()).unwrap())
                .unwrap();
        assert_eq!(cross_reply["result"]["isError"], true);

        let mut adapter_srv = McpServer::open(McpNamespace::Adapter, tmp.path()).unwrap();
        let schema_reply: Value =
            serde_json::from_str(&adapter_srv.handle_line(&cross_req.to_string()).unwrap())
                .unwrap();
        assert_eq!(schema_reply["result"]["isError"], false);

        let apply_req = json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {"name": "apply_adapter", "arguments": {}}
        });
        let apply_reply: Value =
            serde_json::from_str(&adapter_srv.handle_line(&apply_req.to_string()).unwrap())
                .unwrap();
        assert_eq!(apply_reply["result"]["isError"], true);
    }
}
