use crate::blocks::{AssetEntry, LogicalRecord};
use crate::scan::is_sensitive_name;
use crate::{
    AdapterError, Issue, IssueCode, PathRef, Severity, digest_bytes, digest_json, is_digest,
    is_slug,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MAX_ISSUES: usize = 256;
const MAX_GRAPH_ID_CHARS: usize = 256;
const MAX_SAFE_OPAQUE_CHARS: usize = 128;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GraphNodeKind {
    Session,
    Task,
    Artifact,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphNodeId {
    pub kind: GraphNodeKind,
    pub id: String,
}

impl GraphNodeId {
    pub fn session(id: impl Into<String>) -> Self {
        Self {
            kind: GraphNodeKind::Session,
            id: id.into(),
        }
    }

    pub fn task(id: impl Into<String>) -> Self {
        Self {
            kind: GraphNodeKind::Task,
            id: id.into(),
        }
    }

    pub fn artifact(id: impl Into<String>) -> Self {
        Self {
            kind: GraphNodeKind::Artifact,
            id: id.into(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphNode {
    pub kind: GraphNodeKind,
    pub id: String,
    pub source_ids: Vec<String>,
    pub record_ids: Vec<String>,
    pub path: Option<PathRef>,
    pub digest: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GraphEdgeKind {
    ParentSession,
    SessionTask,
    SessionArtifact,
    TaskArtifact,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphEdge {
    pub kind: GraphEdgeKind,
    pub from: GraphNodeId,
    pub to: GraphNodeId,
    pub evidence_record_ids: Vec<String>,
    pub source_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizedReference {
    pub kind: GraphNodeKind,
    pub ref_id: String,
    pub source_id: String,
    pub path: Option<PathRef>,
    pub digest: Option<String>,
}

impl AuthorizedReference {
    pub fn new(
        kind: GraphNodeKind,
        ref_id: impl Into<String>,
        source_id: impl Into<String>,
        path: Option<PathRef>,
        digest: Option<String>,
    ) -> Result<Self, AdapterError> {
        let ref_id = ref_id.into();
        let source_id = source_id.into();
        if !is_slug(&source_id) {
            return Err(AdapterError::bad_input(
                "Reference source identifier is invalid",
            ));
        }
        if !is_valid_graph_id(&ref_id) {
            return Err(AdapterError::schema(
                "Graph reference identifier is invalid",
            ));
        }
        if let Some(value) = digest.as_deref()
            && !is_digest(value)
        {
            return Err(AdapterError::schema("Graph reference digest is invalid"));
        }
        Ok(Self {
            kind,
            ref_id,
            source_id,
            path,
            digest,
        })
    }

    pub fn from_asset(
        ref_id: impl Into<String>,
        source_id: impl Into<String>,
        entry: &AssetEntry,
    ) -> Result<Self, AdapterError> {
        Self::new(
            GraphNodeKind::Artifact,
            ref_id,
            source_id,
            Some(entry.path.clone()),
            Some(entry.content_digest.clone()),
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UnresolvedReason {
    MissingParentSession,
    UnauthorizedArtifact,
    InvalidReference,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnresolvedReference {
    pub kind: GraphNodeKind,
    pub reference_digest: String,
    pub reference_id: Option<String>,
    pub from: GraphNodeId,
    pub source_id: String,
    pub record_id: String,
    pub reason: UnresolvedReason,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub unresolved: Vec<UnresolvedReference>,
    pub session_cycles: Vec<Vec<String>>,
    pub unused_authorized_ref_count: usize,
    pub complete: bool,
    pub fingerprint: String,
    pub issues: Vec<Issue>,
}

pub struct AgentGraphBlock;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GraphFingerprintPayload<'a> {
    block: &'static str,
    nodes: &'a [GraphNode],
    edges: &'a [GraphEdge],
    unresolved: &'a [UnresolvedReference],
    session_cycles: &'a [Vec<String>],
    complete: bool,
}

#[derive(Default)]
struct NodeAccumulator {
    source_ids: BTreeSet<String>,
    record_ids: BTreeSet<String>,
    path: Option<PathRef>,
    digest: Option<String>,
}

#[derive(Default)]
struct EdgeAccumulator {
    evidence_record_ids: BTreeSet<String>,
    source_ids: BTreeSet<String>,
}

struct AuthorizedEntry {
    source_ids: BTreeSet<String>,
    path: Option<PathRef>,
    digest: Option<String>,
}

impl AgentGraphBlock {
    pub fn build(
        records: &[LogicalRecord],
        authorized_refs: &[AuthorizedReference],
    ) -> Result<AgentGraph, AdapterError> {
        let mut authorized_map: BTreeMap<(GraphNodeKind, String), AuthorizedEntry> =
            BTreeMap::new();
        for reference in authorized_refs {
            if !is_slug(&reference.source_id) {
                return Err(AdapterError::bad_input(
                    "Reference source identifier is invalid",
                ));
            }
            if !is_valid_graph_id(&reference.ref_id) {
                return Err(AdapterError::schema(
                    "Graph reference identifier is invalid",
                ));
            }
            if let Some(value) = reference.digest.as_deref()
                && !is_digest(value)
            {
                return Err(AdapterError::schema("Graph reference digest is invalid"));
            }
            let key = (reference.kind, reference.ref_id.clone());
            match authorized_map.get_mut(&key) {
                Some(existing) => {
                    if existing.path != reference.path || existing.digest != reference.digest {
                        return Err(AdapterError::new(
                            IssueCode::Conflict,
                            "Conflicting authorized graph references",
                        ));
                    }
                    existing.source_ids.insert(reference.source_id.clone());
                }
                None => {
                    authorized_map.insert(
                        key,
                        AuthorizedEntry {
                            source_ids: BTreeSet::from([reference.source_id.clone()]),
                            path: reference.path.clone(),
                            digest: reference.digest.clone(),
                        },
                    );
                }
            }
        }

        let mut observed_sessions: BTreeSet<String> = BTreeSet::new();
        for record in records {
            if !is_slug(&record.source_id) {
                return Err(AdapterError::bad_input(
                    "Record source identifier is invalid",
                ));
            }
            if !is_valid_graph_id(&record.record_id) || !is_valid_graph_id(&record.session_id) {
                return Err(AdapterError::schema(
                    "Record and session identifiers must be valid",
                ));
            }
            observed_sessions.insert(record.session_id.clone());
        }

        let mut nodes: BTreeMap<GraphNodeId, NodeAccumulator> = BTreeMap::new();
        let mut edges: BTreeMap<(GraphEdgeKind, GraphNodeId, GraphNodeId), EdgeAccumulator> =
            BTreeMap::new();
        let mut unresolved: BTreeSet<UnresolvedReference> = BTreeSet::new();
        let mut used_authorized: BTreeSet<(GraphNodeKind, String)> = BTreeSet::new();
        let mut parent_adjacency: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut self_cycles: BTreeSet<String> = BTreeSet::new();
        let mut issues: Vec<Issue> = Vec::new();
        let mut complete = true;

        for record in records {
            let session_node = GraphNodeId::session(record.session_id.clone());
            let acc = nodes.entry(session_node.clone()).or_default();
            acc.source_ids.insert(record.source_id.clone());
            acc.record_ids.insert(record.record_id.clone());
            if let Some(auth) =
                authorized_map.get(&(GraphNodeKind::Session, record.session_id.clone()))
            {
                used_authorized.insert((GraphNodeKind::Session, record.session_id.clone()));
                apply_authorized(acc, auth);
            }

            if let Some(parent_id) = record.parent_session_id.as_deref() {
                if !is_valid_graph_id(parent_id) {
                    complete = false;
                    unresolved.insert(make_unresolved(
                        GraphNodeKind::Session,
                        parent_id,
                        session_node.clone(),
                        record,
                        UnresolvedReason::InvalidReference,
                    ));
                    push_issue(
                        &mut issues,
                        IssueCode::Path,
                        Severity::Warning,
                        "Skipped an invalid parent session reference",
                        Some(&record.source_id),
                    );
                } else if parent_id == record.session_id {
                    complete = false;
                    self_cycles.insert(record.session_id.clone());
                    push_issue(
                        &mut issues,
                        IssueCode::Conflict,
                        Severity::Warning,
                        "Detected a self-referential parent session link",
                        Some(&record.source_id),
                    );
                } else {
                    let parent_key = (GraphNodeKind::Session, parent_id.to_owned());
                    let auth = authorized_map.get(&parent_key);
                    if observed_sessions.contains(parent_id) || auth.is_some() {
                        let parent_node = GraphNodeId::session(parent_id.to_owned());
                        let pacc = nodes.entry(parent_node.clone()).or_default();
                        if let Some(auth) = auth {
                            used_authorized.insert(parent_key);
                            apply_authorized(pacc, auth);
                        }
                        parent_adjacency
                            .entry(parent_id.to_owned())
                            .or_default()
                            .insert(record.session_id.clone());
                        add_edge(
                            &mut edges,
                            GraphEdgeKind::ParentSession,
                            parent_node,
                            session_node.clone(),
                            record,
                        );
                    } else {
                        complete = false;
                        let safe = is_safe_opaque_ref(parent_id);
                        let (reason, code) = if safe {
                            (UnresolvedReason::MissingParentSession, IssueCode::Scope)
                        } else {
                            (UnresolvedReason::InvalidReference, IssueCode::Path)
                        };
                        unresolved.insert(make_unresolved(
                            GraphNodeKind::Session,
                            parent_id,
                            session_node.clone(),
                            record,
                            reason,
                        ));
                        push_issue(
                            &mut issues,
                            code,
                            Severity::Warning,
                            "Parent session reference is outside authorized records",
                            Some(&record.source_id),
                        );
                    }
                }
            }

            let mut resolved_task: Option<GraphNodeId> = None;
            if let Some(task_id) = record.task_id.as_deref() {
                if !is_valid_graph_id(task_id) {
                    complete = false;
                    unresolved.insert(make_unresolved(
                        GraphNodeKind::Task,
                        task_id,
                        session_node.clone(),
                        record,
                        UnresolvedReason::InvalidReference,
                    ));
                    push_issue(
                        &mut issues,
                        IssueCode::Path,
                        Severity::Warning,
                        "Skipped an invalid task reference",
                        Some(&record.source_id),
                    );
                } else {
                    let task_node = GraphNodeId::task(task_id.to_owned());
                    let task_key = (GraphNodeKind::Task, task_id.to_owned());
                    let tacc = nodes.entry(task_node.clone()).or_default();
                    tacc.source_ids.insert(record.source_id.clone());
                    tacc.record_ids.insert(record.record_id.clone());
                    if let Some(auth) = authorized_map.get(&task_key) {
                        used_authorized.insert(task_key);
                        apply_authorized(tacc, auth);
                    }
                    add_edge(
                        &mut edges,
                        GraphEdgeKind::SessionTask,
                        session_node.clone(),
                        task_node.clone(),
                        record,
                    );
                    resolved_task = Some(task_node);
                }
            }

            if let Some(artifact_id) = record.artifact_id.as_deref() {
                let auth_key = (GraphNodeKind::Artifact, artifact_id.to_owned());
                if is_valid_graph_id(artifact_id)
                    && let Some(auth) = authorized_map.get(&auth_key)
                {
                    used_authorized.insert(auth_key);
                    let artifact_node = GraphNodeId::artifact(artifact_id.to_owned());
                    let aacc = nodes.entry(artifact_node.clone()).or_default();
                    aacc.source_ids.insert(record.source_id.clone());
                    aacc.record_ids.insert(record.record_id.clone());
                    apply_authorized(aacc, auth);
                    add_edge(
                        &mut edges,
                        GraphEdgeKind::SessionArtifact,
                        session_node,
                        artifact_node.clone(),
                        record,
                    );
                    if let Some(task_node) = resolved_task {
                        add_edge(
                            &mut edges,
                            GraphEdgeKind::TaskArtifact,
                            task_node,
                            artifact_node,
                            record,
                        );
                    }
                } else {
                    complete = false;
                    let safe = is_safe_opaque_ref(artifact_id);
                    let (reason, code) = if safe {
                        (UnresolvedReason::UnauthorizedArtifact, IssueCode::Denied)
                    } else {
                        (UnresolvedReason::InvalidReference, IssueCode::Path)
                    };
                    unresolved.insert(make_unresolved(
                        GraphNodeKind::Artifact,
                        artifact_id,
                        session_node,
                        record,
                        reason,
                    ));
                    push_issue(
                        &mut issues,
                        code,
                        Severity::Warning,
                        "Artifact reference is not authorized and was not resolved",
                        Some(&record.source_id),
                    );
                }
            }
        }

        let mut session_cycles = detect_session_cycles(&parent_adjacency, &self_cycles);
        session_cycles.sort();
        session_cycles.dedup();
        if !session_cycles.is_empty() {
            complete = false;
            if self_cycles.len() < session_cycles.len() {
                push_issue(
                    &mut issues,
                    IssueCode::Conflict,
                    Severity::Warning,
                    "Detected a cycle in session parent relations",
                    None,
                );
            }
        }

        let nodes: Vec<GraphNode> = nodes
            .into_iter()
            .map(|(node_id, acc)| GraphNode {
                kind: node_id.kind,
                id: node_id.id,
                source_ids: acc.source_ids.into_iter().collect(),
                record_ids: acc.record_ids.into_iter().collect(),
                path: acc.path,
                digest: acc.digest,
            })
            .collect();
        let edges: Vec<GraphEdge> = edges
            .into_iter()
            .map(|((kind, from, to), acc)| GraphEdge {
                kind,
                from,
                to,
                evidence_record_ids: acc.evidence_record_ids.into_iter().collect(),
                source_ids: acc.source_ids.into_iter().collect(),
            })
            .collect();
        let unresolved: Vec<UnresolvedReference> = unresolved.into_iter().collect();
        let unused_authorized_ref_count =
            authorized_map.len().saturating_sub(used_authorized.len());

        let fingerprint = digest_json(&GraphFingerprintPayload {
            block: "agentGraph",
            nodes: &nodes,
            edges: &edges,
            unresolved: &unresolved,
            session_cycles: &session_cycles,
            complete,
        })?;

        Ok(AgentGraph {
            nodes,
            edges,
            unresolved,
            session_cycles,
            unused_authorized_ref_count,
            complete,
            fingerprint,
            issues,
        })
    }
}

fn is_valid_graph_id(value: &str) -> bool {
    !value.is_empty()
        && value.chars().count() <= MAX_GRAPH_ID_CHARS
        && !value.chars().any(char::is_control)
}

fn is_safe_opaque_ref(value: &str) -> bool {
    !value.is_empty()
        && value.chars().count() <= MAX_SAFE_OPAQUE_CHARS
        && !value.contains("..")
        && !is_sensitive_name(value)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-'))
}

fn apply_authorized(acc: &mut NodeAccumulator, auth: &AuthorizedEntry) {
    acc.source_ids.extend(auth.source_ids.iter().cloned());
    if acc.path.is_none() {
        acc.path = auth.path.clone();
    }
    if acc.digest.is_none() {
        acc.digest = auth.digest.clone();
    }
}

fn add_edge(
    edges: &mut BTreeMap<(GraphEdgeKind, GraphNodeId, GraphNodeId), EdgeAccumulator>,
    kind: GraphEdgeKind,
    from: GraphNodeId,
    to: GraphNodeId,
    record: &LogicalRecord,
) {
    let acc = edges.entry((kind, from, to)).or_default();
    acc.source_ids.insert(record.source_id.clone());
    acc.evidence_record_ids.insert(record.record_id.clone());
}

fn make_unresolved(
    kind: GraphNodeKind,
    raw_ref: &str,
    from: GraphNodeId,
    record: &LogicalRecord,
    reason: UnresolvedReason,
) -> UnresolvedReference {
    UnresolvedReference {
        kind,
        reference_digest: digest_bytes(raw_ref.as_bytes()),
        reference_id: is_safe_opaque_ref(raw_ref).then(|| raw_ref.to_owned()),
        from,
        source_id: record.source_id.clone(),
        record_id: record.record_id.clone(),
        reason,
    }
}

fn push_issue(
    issues: &mut Vec<Issue>,
    code: IssueCode,
    severity: Severity,
    message: &'static str,
    source_id: Option<&str>,
) {
    if issues.len() >= MAX_ISSUES {
        return;
    }
    let source = source_id.filter(|value| is_slug(value)).map(str::to_owned);
    let (code, message) = if issues.len() == MAX_ISSUES - 1 {
        (IssueCode::Limit, "Diagnostic list reached its limit")
    } else {
        (code, message)
    };
    issues.push(Issue {
        code,
        severity,
        message: message.to_owned(),
        pointer: None,
        source_id: source,
    });
}

fn detect_session_cycles(
    adjacency: &BTreeMap<String, BTreeSet<String>>,
    self_cycles: &BTreeSet<String>,
) -> Vec<Vec<String>> {
    let mut all_nodes: BTreeSet<String> = BTreeSet::new();
    for (from, targets) in adjacency {
        all_nodes.insert(from.clone());
        all_nodes.extend(targets.iter().cloned());
    }
    let mut next_index = 0_usize;
    let mut indices: BTreeMap<String, usize> = BTreeMap::new();
    let mut lowlink: BTreeMap<String, usize> = BTreeMap::new();
    let mut on_stack: BTreeSet<String> = BTreeSet::new();
    let mut stack: Vec<String> = Vec::new();
    let mut cycles: Vec<Vec<String>> = self_cycles.iter().map(|id| vec![id.clone()]).collect();
    struct Frame {
        node: String,
        neighbors: Vec<String>,
        pos: usize,
    }

    for start in all_nodes {
        if indices.contains_key(&start) {
            continue;
        }
        indices.insert(start.clone(), next_index);
        lowlink.insert(start.clone(), next_index);
        next_index += 1;
        stack.push(start.clone());
        on_stack.insert(start.clone());
        let neighbors = adjacency
            .get(&start)
            .map(|set| set.iter().cloned().collect())
            .unwrap_or_default();
        let mut call_stack = vec![Frame {
            node: start,
            neighbors,
            pos: 0,
        }];

        while let Some(frame) = call_stack.last_mut() {
            if frame.pos < frame.neighbors.len() {
                let neighbor = frame.neighbors[frame.pos].clone();
                frame.pos += 1;
                if !indices.contains_key(&neighbor) {
                    indices.insert(neighbor.clone(), next_index);
                    lowlink.insert(neighbor.clone(), next_index);
                    next_index += 1;
                    stack.push(neighbor.clone());
                    on_stack.insert(neighbor.clone());
                    let next_neighbors = adjacency
                        .get(&neighbor)
                        .map(|set| set.iter().cloned().collect())
                        .unwrap_or_default();
                    call_stack.push(Frame {
                        node: neighbor,
                        neighbors: next_neighbors,
                        pos: 0,
                    });
                } else if on_stack.contains(&neighbor) {
                    let target_index = indices[&neighbor];
                    let current_low = lowlink.get_mut(&frame.node).unwrap();
                    if target_index < *current_low {
                        *current_low = target_index;
                    }
                }
            } else {
                let finished = call_stack.pop().unwrap();
                let finished_low = lowlink[&finished.node];
                if let Some(parent) = call_stack.last() {
                    let parent_low = lowlink.get_mut(&parent.node).unwrap();
                    if finished_low < *parent_low {
                        *parent_low = finished_low;
                    }
                }
                if finished_low == indices[&finished.node] {
                    let mut component = Vec::new();
                    while let Some(member) = stack.pop() {
                        on_stack.remove(&member);
                        let is_root = member == finished.node;
                        component.push(member);
                        if is_root {
                            break;
                        }
                    }
                    if component.len() > 1 {
                        component.sort();
                        cycles.push(component);
                    }
                }
            }
        }
    }
    cycles
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_record(
        record_id: &str,
        source_id: &str,
        session_id: &str,
        parent_session_id: Option<&str>,
        task_id: Option<&str>,
        artifact_id: Option<&str>,
        text: &str,
    ) -> LogicalRecord {
        LogicalRecord {
            record_id: record_id.to_owned(),
            source_id: source_id.to_owned(),
            session_id: session_id.to_owned(),
            role: Some("assistant".to_owned()),
            text: text.to_owned(),
            timestamp: None,
            parent_session_id: parent_session_id.map(str::to_owned),
            task_id: task_id.map(str::to_owned),
            artifact_id: artifact_id.map(str::to_owned),
            content_digest: digest_bytes(text.as_bytes()),
        }
    }

    #[test]
    fn builds_deterministic_graph_from_authorized_records_and_assets() {
        let asset = AssetEntry {
            path: PathRef::new("workspace", vec!["docs".into(), "spec.md".into()]).unwrap(),
            size_bytes: 128,
            content_digest: digest_bytes(b"synthetic-spec"),
            executable: false,
        };
        let auth_artifact =
            AuthorizedReference::from_asset("art-spec-01", "project-files", &asset).unwrap();
        let rec_root = synthetic_record(
            "rec-1",
            "session-log",
            "sess-root",
            None,
            Some("task-plan"),
            None,
            "SYNTHETIC_SECRET_1",
        );
        let rec_child = synthetic_record(
            "rec-2",
            "session-log",
            "sess-child",
            Some("sess-root"),
            Some("task-plan"),
            Some("art-spec-01"),
            "SYNTHETIC_SECRET_2",
        );

        let graph_a = AgentGraphBlock::build(
            &[rec_root.clone(), rec_child.clone()],
            std::slice::from_ref(&auth_artifact),
        )
        .unwrap();
        let graph_b = AgentGraphBlock::build(&[rec_child, rec_root], &[auth_artifact]).unwrap();
        assert!(graph_a.complete);
        assert_eq!(graph_a.nodes, graph_b.nodes);
        assert_eq!(graph_a.edges, graph_b.edges);
        assert_eq!(graph_a.fingerprint, graph_b.fingerprint);
        assert_eq!(graph_a.nodes.len(), 4);
        assert_eq!(graph_a.edges.len(), 5);
        assert!(graph_a.edges.iter().any(|edge| {
            edge.kind == GraphEdgeKind::ParentSession
                && edge.from == GraphNodeId::session("sess-root")
                && edge.to == GraphNodeId::session("sess-child")
        }));
        assert!(graph_a.edges.iter().any(|edge| {
            edge.kind == GraphEdgeKind::SessionArtifact
                && edge.from == GraphNodeId::session("sess-child")
                && edge.to == GraphNodeId::artifact("art-spec-01")
        }));
        assert!(graph_a.edges.iter().any(|edge| {
            edge.kind == GraphEdgeKind::TaskArtifact
                && edge.from == GraphNodeId::task("task-plan")
                && edge.to == GraphNodeId::artifact("art-spec-01")
        }));
        let serialized = serde_json::to_string(&graph_a).unwrap();
        assert!(!serialized.contains("SYNTHETIC_SECRET_1"));
        assert!(!serialized.contains("SYNTHETIC_SECRET_2"));
    }

    #[test]
    fn unresolved_and_unauthorized_refs_never_trigger_external_reads_or_leak_paths() {
        let external_dir = tempfile::tempdir().unwrap();
        let external_file = external_dir.path().join("never_read.txt");
        std::fs::write(&external_file, b"EXTERNAL_UNREAD_SENTINEL").unwrap();
        let external_path = external_file.to_string_lossy().to_string();

        let rec_a = synthetic_record(
            "r1",
            "session-log",
            "sess-alpha",
            Some("sess-missing"),
            None,
            Some(&external_path),
            "body",
        );
        let rec_b = synthetic_record(
            "r2",
            "session-log",
            "sess-alpha",
            None,
            None,
            Some("art-unapproved"),
            "body",
        );
        let graph = AgentGraphBlock::build(&[rec_a, rec_b], &[]).unwrap();

        assert!(!graph.complete);
        assert_eq!(graph.nodes.len(), 1);
        assert!(graph.edges.is_empty());
        assert_eq!(graph.unresolved.len(), 3);
        assert!(
            graph
                .unresolved
                .iter()
                .any(|u| u.reason == UnresolvedReason::MissingParentSession
                    && u.reference_id.as_deref() == Some("sess-missing"))
        );
        assert!(
            graph
                .unresolved
                .iter()
                .any(|u| u.reason == UnresolvedReason::UnauthorizedArtifact
                    && u.reference_id.as_deref() == Some("art-unapproved"))
        );
        assert!(graph.unresolved.iter().any(|u| u.reason == UnresolvedReason::InvalidReference && u.reference_id.is_none()));

        let serialized = serde_json::to_string(&graph).unwrap();
        assert!(!serialized.contains("EXTERNAL_UNREAD_SENTINEL"));
        assert!(!serialized.contains("never_read.txt"));
        assert!(!serialized.contains(&external_path));
    }

    #[test]
    fn ignores_unrelated_refs_detects_cycles_and_rejects_conflicts() {
        let unused = AuthorizedReference::new(
            GraphNodeKind::Artifact,
            "art-unrelated",
            "project-files",
            Some(PathRef::new("workspace", vec!["docs".into(), "unused.md".into()]).unwrap()),
            Some(digest_bytes(b"unused")),
        )
        .unwrap();
        let solo = AgentGraphBlock::build(
            &[synthetic_record("r1", "log", "s1", None, None, None, "ok")],
            &[unused],
        )
        .unwrap();
        assert!(solo.complete);
        assert_eq!(solo.nodes.len(), 1);
        assert_eq!(solo.unused_authorized_ref_count, 1);

        let cyclic = AgentGraphBlock::build(
            &[
                synthetic_record("r1", "log", "s-self", Some("s-self"), None, None, "a"),
                synthetic_record("r2", "log", "s-a", Some("s-b"), None, None, "b"),
                synthetic_record("r3", "log", "s-b", Some("s-a"), None, None, "c"),
            ],
            &[],
        )
        .unwrap();
        assert!(!cyclic.complete);
        assert_eq!(
            cyclic.session_cycles,
            vec![
                vec!["s-a".to_owned(), "s-b".to_owned()],
                vec!["s-self".to_owned()]
            ]
        );

        let auth_parent = AuthorizedReference::new(
            GraphNodeKind::Session,
            "sess-auth-parent",
            "log",
            None,
            None,
        )
        .unwrap();
        let child_rec = synthetic_record(
            "r9",
            "log",
            "sess-sub",
            Some("sess-auth-parent"),
            None,
            None,
            "ok",
        );
        let resolved_parent = AgentGraphBlock::build(&[child_rec], &[auth_parent]).unwrap();
        assert!(resolved_parent.complete);
        assert!(resolved_parent.unresolved.is_empty());
        assert_eq!(resolved_parent.nodes.len(), 2);
        assert_eq!(resolved_parent.edges.len(), 1);
        assert_eq!(resolved_parent.unused_authorized_ref_count, 0);

        let c1 = AuthorizedReference::new(
            GraphNodeKind::Artifact,
            "art-dup",
            "files",
            None,
            Some(digest_bytes(b"one")),
        )
        .unwrap();
        let c2 = AuthorizedReference::new(
            GraphNodeKind::Artifact,
            "art-dup",
            "files",
            None,
            Some(digest_bytes(b"two")),
        )
        .unwrap();
        assert_eq!(
            AgentGraphBlock::build(&[], &[c1, c2]).unwrap_err().code,
            IssueCode::Conflict
        );
    }
}
