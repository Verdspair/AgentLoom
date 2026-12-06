use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use loom_adapter::{
    AdapterDoc, ApplyRequest, ApplyResult, ApplyState, Candidate, DryRunContext, DryRunResult,
    Envelope, InspectResult, InspectionPermit, Issue, IssueCode, Operation, OptionsSpec,
    PolicyCaps, PreparedPlan, ProposeRequest, ProposeResult, ProposeState, RootBinding, ScanLimits,
    Scope, Status, ValidateResult, ValidationContext, digest_json, inspect_directory,
    parse_adapter_yaml, prepare_candidate_plan, root_mapping_digest, validate_adapter_semantics,
    validate_candidate,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::apply::ApplyCoordinator;
use crate::catalog::CatalogIndex;
use crate::error::Result;
use crate::event_bus::{EventBus, LoomEventKind};
use crate::policy::MeshPolicyStore;
use crate::rollback::{DEFAULT_RETAIN_SNAPSHOTS, RollbackVault};
use crate::store::AuthorityStore;

fn default_sync_scope_mode() -> String {
    "all".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterSyncScope {
    pub adapter_id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default = "default_sync_scope_mode")]
    pub mode: String,
    #[serde(default)]
    pub include_workspaces: Vec<String>,
    #[serde(default)]
    pub include_sessions: Vec<String>,
    #[serde(default)]
    pub include_standalone: bool,
}

impl AdapterSyncScope {
    pub fn all_for(adapter_id: impl Into<String>) -> Self {
        Self {
            adapter_id: adapter_id.into(),
            display_name: None,
            mode: "all".to_string(),
            include_workspaces: Vec::new(),
            include_sessions: Vec::new(),
            include_standalone: true,
        }
    }

    pub fn allows(&self, workspace_id: &str, session_id: &str, is_standalone: bool) -> bool {
        if self.mode != "selected" {
            return true;
        }
        if self.include_sessions.iter().any(|s| s == session_id) {
            return true;
        }
        if is_standalone {
            return self.include_standalone;
        }
        self.include_workspaces.iter().any(|w| w == workspace_id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveAdapterEntry {
    pub adapter_id: String,
    pub revision: String,
    pub config_yaml: String,
    pub fingerprints: BTreeMap<String, String>,
    pub activated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingDraft {
    pub draft_id: String,
    pub plan_id: String,
    pub adapter_id: String,
    pub scope: Scope,
    pub config_digest: String,
    pub base_revision: Option<String>,
    pub expires_at: DateTime<Utc>,
}

struct StoredPlan {
    prepared: PreparedPlan,
    config_yaml: String,
}

#[derive(Debug, Clone, Default)]
pub struct DryRunLayerOptions<'a> {
    pub global: Option<&'a OptionsSpec>,
    pub device: Option<&'a OptionsSpec>,
    pub workspace: Option<&'a OptionsSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordedApplyOp {
    request_digest: String,
    result: ApplyResult,
}

pub struct LoomEngine {
    data_dir: PathBuf,
    pub store: AuthorityStore,
    pub catalog: CatalogIndex,
    pub event_bus: EventBus,
    pub rollback: RollbackVault,
    pub apply: ApplyCoordinator,
    active_adapters: BTreeMap<String, ActiveAdapterEntry>,
    adapter_scopes: BTreeMap<String, AdapterSyncScope>,
    mesh_policies: MeshPolicyStore,
    root_bindings: BTreeMap<String, RootBinding>,
    inspections: BTreeMap<String, InspectionPermit>,
    plans: BTreeMap<String, StoredPlan>,
    drafts: BTreeMap<String, PendingDraft>,
    applied_ops: BTreeMap<String, RecordedApplyOp>,
}

impl LoomEngine {
    pub fn open(data_dir: &Path) -> Result<Self> {
        fs::create_dir_all(data_dir)?;
        let store = AuthorityStore::open(&data_dir.join("authority"))?;
        let catalog = CatalogIndex::open(&data_dir.join("catalog.sqlite"))?;
        let rollback =
            RollbackVault::open(&data_dir.join("rollback-vault"), DEFAULT_RETAIN_SNAPSHOTS)?;
        let event_bus = EventBus::default();
        let apply = ApplyCoordinator::new();
        let mut engine = Self {
            data_dir: data_dir.to_path_buf(),
            store,
            catalog,
            event_bus,
            rollback,
            apply,
            active_adapters: BTreeMap::new(),
            adapter_scopes: BTreeMap::new(),
            mesh_policies: MeshPolicyStore::default(),
            root_bindings: BTreeMap::new(),
            inspections: BTreeMap::new(),
            plans: BTreeMap::new(),
            drafts: BTreeMap::new(),
            applied_ops: BTreeMap::new(),
        };
        engine.load_persisted_adapters()?;
        engine.load_persisted_scopes()?;
        engine.load_persisted_policies()?;
        engine.load_persisted_roots()?;
        Ok(engine)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn bind_root(&mut self, root_id: impl Into<String>, binding: RootBinding) {
        self.root_bindings.insert(root_id.into(), binding);
        let _ = self.persist_roots();
    }

    pub fn root_binding(&self, root_id: &str) -> Option<&RootBinding> {
        self.root_bindings.get(root_id)
    }

    pub fn active_adapters(&self) -> &BTreeMap<String, ActiveAdapterEntry> {
        &self.active_adapters
    }

    pub fn adapter_scopes(&self) -> &BTreeMap<String, AdapterSyncScope> {
        &self.adapter_scopes
    }

    pub fn adapter_scope(&self, adapter_id: &str) -> Option<&AdapterSyncScope> {
        self.adapter_scopes.get(adapter_id)
    }

    pub fn mesh_policies(&self) -> &MeshPolicyStore {
        &self.mesh_policies
    }

    pub fn mesh_policies_mut(&mut self) -> &mut MeshPolicyStore {
        &mut self.mesh_policies
    }

    pub fn persist_mesh_policies(&self) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.mesh_policies)?;
        let path = self.data_dir.join("sync-policies.json");
        let tmp = self
            .data_dir
            .join(format!(".policies.tmp.{}", Uuid::new_v4()));
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn set_adapter_scope(&mut self, scope: AdapterSyncScope) -> Result<()> {
        self.adapter_scopes.insert(scope.adapter_id.clone(), scope);
        self.persist_scopes()?;
        self.event_bus.publish(
            LoomEventKind::ConfigChanged,
            None,
            None,
            "adapter scope updated",
            false,
        );
        Ok(())
    }

    pub fn set_synced_adapter_scope(
        &mut self,
        owner_device_id: &str,
        editor_device_id: &str,
        editor_device_name: &str,
        scope: AdapterSyncScope,
    ) -> Result<()> {
        if owner_device_id == editor_device_id {
            self.adapter_scopes
                .insert(scope.adapter_id.clone(), scope.clone());
            self.persist_scopes()?;
        }
        self.mesh_policies.upsert_adapter_scope(
            owner_device_id,
            editor_device_id,
            editor_device_name,
            scope,
        );
        self.persist_mesh_policies()?;
        self.event_bus.publish(
            LoomEventKind::ConfigChanged,
            None,
            None,
            "adapter scope updated",
            false,
        );
        Ok(())
    }

    pub fn merge_remote_policies(
        &mut self,
        local_device_id: &str,
        remote: &MeshPolicyStore,
    ) -> Result<bool> {
        let changed = self.mesh_policies.merge_remote(remote);
        if changed {
            for synced in self.mesh_policies.adapter_scopes.values() {
                if synced.device_id == local_device_id {
                    self.adapter_scopes
                        .insert(synced.scope.adapter_id.clone(), synced.scope.clone());
                }
            }
            let _ = self.persist_scopes();
            self.persist_mesh_policies()?;
            self.event_bus.publish(
                LoomEventKind::ConfigChanged,
                None,
                None,
                "mesh policies merged",
                false,
            );
        }
        Ok(changed)
    }

    pub fn pending_drafts(&self) -> Vec<PendingDraft> {
        self.drafts.values().cloned().collect()
    }

    pub fn activate_adapter_yaml(&mut self, config_yaml: &str) -> Result<ActiveAdapterEntry> {
        let parsed = parse_adapter_yaml(config_yaml)?;
        validate_adapter_semantics(&parsed.document)?;
        let entry = ActiveAdapterEntry {
            adapter_id: parsed.document.id.clone(),
            revision: parsed.config_digest,
            config_yaml: config_yaml.to_string(),
            fingerprints: BTreeMap::new(),
            activated_at: Utc::now(),
        };
        self.active_adapters
            .insert(entry.adapter_id.clone(), entry.clone());
        self.persist_adapters()?;
        self.event_bus.publish(
            LoomEventKind::ConfigChanged,
            None,
            Some(entry.adapter_id.clone()),
            "adapter activated",
            false,
        );
        Ok(entry)
    }

    pub fn inspect_dir(
        &mut self,
        dir: &Path,
        scope: Scope,
        limits: &ScanLimits,
    ) -> Envelope<InspectResult> {
        match inspect_directory(dir, limits) {
            Ok(res) => {
                let mapping_digest =
                    root_mapping_digest(&self.root_bindings).unwrap_or_else(|_| {
                        "sha256:0000000000000000000000000000000000000000000000000000000000000000"
                            .into()
                    });
                self.inspections.insert(
                    res.inspection_id.clone(),
                    InspectionPermit {
                        inspection_id: res.inspection_id.clone(),
                        scope,
                        expires_at: res.expires_at,
                        root_mapping_digest: mapping_digest,
                    },
                );
                Envelope::ok(Operation::Inspect, res)
            }
            Err(err) => Envelope::error(
                Operation::Inspect,
                err.code.default_status(),
                vec![err.issue()],
            ),
        }
    }

    pub fn validate_adapter(
        &self,
        candidate: &Candidate,
        authorized_scope: Scope,
    ) -> Envelope<ValidateResult> {
        let ctx = ValidationContext { authorized_scope };
        validate_candidate(candidate, &ctx)
    }

    pub fn dry_run_adapter(
        &mut self,
        candidate: &Candidate,
        authorized_scope: Scope,
        layers: &DryRunLayerOptions<'_>,
        policy_caps: &PolicyCaps,
        limits: &ScanLimits,
    ) -> Envelope<DryRunResult> {
        let parsed_id = parse_adapter_yaml(&candidate.config_yaml)
            .ok()
            .map(|p| p.document.id);
        let active_entry = parsed_id
            .as_deref()
            .and_then(|id| self.active_adapters.get(id));
        let active_doc: Option<AdapterDoc> = active_entry
            .and_then(|entry| parse_adapter_yaml(&entry.config_yaml).ok())
            .map(|p| p.document);
        let current_revision = active_entry.map(|e| e.revision.as_str());
        let approved_fingerprints = active_entry
            .map(|e| e.fingerprints.clone())
            .unwrap_or_default();
        let inspection = candidate
            .inspection_id
            .as_deref()
            .and_then(|id| self.inspections.get(id));

        let validation = ValidationContext { authorized_scope };
        let ctx = DryRunContext {
            validation: &validation,
            current_revision,
            active_adapter: active_doc.as_ref(),
            root_bindings: &self.root_bindings,
            inspection,
            global: layers.global,
            device: layers.device,
            workspace: layers.workspace,
            policy_caps,
            policy_head: "sha256:0000000000000000000000000000000000000000000000000000000000000000",
            approved_fingerprints: &approved_fingerprints,
            limits,
        };
        let (env, prepared) = prepare_candidate_plan(candidate, &ctx);
        if let Some(plan) = prepared {
            self.plans.insert(
                plan.plan_id.clone(),
                StoredPlan {
                    prepared: plan,
                    config_yaml: candidate.config_yaml.clone(),
                },
            );
        }
        env
    }

    pub fn propose_adapter_draft(&mut self, req: &ProposeRequest) -> Envelope<ProposeResult> {
        if let Err(err) = req.validate() {
            return Envelope::error(
                Operation::Propose,
                Status::Invalid,
                vec![Issue::error(IssueCode::BadInput, err.to_string())],
            );
        }
        let Some(stored) = self.plans.get(&req.plan_id) else {
            return Envelope::error(
                Operation::Propose,
                Status::Blocked,
                vec![Issue::error(IssueCode::PlanStale, "plan not found")],
            );
        };
        let draft_id = format!("draft-{}", Uuid::new_v4());
        let draft = PendingDraft {
            draft_id: draft_id.clone(),
            plan_id: req.plan_id.clone(),
            adapter_id: stored.prepared.adapter_id.clone(),
            scope: req.scope.clone(),
            config_digest: req.config_digest.clone(),
            base_revision: req.base_revision.clone(),
            expires_at: stored.prepared.expires_at,
        };
        self.drafts.insert(draft_id.clone(), draft.clone());
        Envelope::ok(
            Operation::Propose,
            ProposeResult {
                draft_id,
                plan_id: draft.plan_id,
                state: ProposeState::PendingReview,
                expires_at: draft.expires_at,
            },
        )
    }

    pub fn apply_adapter(&mut self, req: &ApplyRequest) -> Envelope<ApplyResult> {
        if let Err(err) = req.validate() {
            return Envelope::error(
                Operation::Apply,
                Status::Invalid,
                vec![Issue::error(IssueCode::BadInput, err.to_string())],
            );
        }
        let req_digest = match digest_json(&req.idempotency_payload()) {
            Ok(d) => d,
            Err(err) => {
                return Envelope::error(
                    Operation::Apply,
                    Status::Invalid,
                    vec![Issue::error(IssueCode::BadInput, err.to_string())],
                );
            }
        };
        if let Some(prev) = self.applied_ops.get(&req.operation_id) {
            if prev.request_digest == req_digest {
                let mut replayed = prev.result.clone();
                replayed.replayed = true;
                return Envelope::ok(Operation::Apply, replayed);
            }
            return Envelope::error(
                Operation::Apply,
                Status::Blocked,
                vec![Issue::error(
                    IssueCode::Conflict,
                    "operationId already used with different parameters",
                )],
            );
        }
        let Some(stored) = self.plans.get(&req.plan_id) else {
            return Envelope::error(
                Operation::Apply,
                Status::Blocked,
                vec![Issue::error(IssueCode::PlanStale, "plan not found")],
            );
        };
        let adapter_id = stored.prepared.adapter_id.clone();
        let config_digest = stored.prepared.config_digest.clone();
        let config_yaml = stored.config_yaml.clone();
        let fingerprints = stored.prepared.fingerprints.clone();
        let previous_revision = self
            .active_adapters
            .get(&adapter_id)
            .map(|a| a.revision.clone());

        let entry = ActiveAdapterEntry {
            adapter_id: adapter_id.clone(),
            revision: config_digest.clone(),
            config_yaml,
            fingerprints,
            activated_at: Utc::now(),
        };
        self.active_adapters.insert(adapter_id.clone(), entry);
        if let Err(err) = self.persist_adapters() {
            return Envelope::error(
                Operation::Apply,
                Status::Unavailable,
                vec![Issue::error(IssueCode::Unavailable, err.to_string())],
            );
        }
        self.drafts.retain(|_, d| d.plan_id != req.plan_id);
        let result = ApplyResult {
            operation_id: req.operation_id.clone(),
            adapter_id: adapter_id.clone(),
            revision: config_digest,
            previous_revision,
            state: ApplyState::Active,
            replayed: false,
        };
        self.applied_ops.insert(
            req.operation_id.clone(),
            RecordedApplyOp {
                request_digest: req_digest,
                result: result.clone(),
            },
        );
        self.event_bus.publish(
            LoomEventKind::ConfigChanged,
            Some(req.scope.workspace_id.clone()),
            Some(adapter_id),
            "adapter revision activated",
            false,
        );
        Envelope::ok(Operation::Apply, result)
    }

    pub fn remove_adapter(&mut self, adapter_id: &str) -> Result<bool> {
        let existed = self.active_adapters.remove(adapter_id).is_some();
        if self.adapter_scopes.remove(adapter_id).is_some() {
            let _ = self.persist_scopes();
        }
        if existed {
            self.persist_adapters()?;
        }
        Ok(existed)
    }

    fn persist_adapters(&self) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.active_adapters)?;
        let path = self.data_dir.join("active-adapters.json");
        let tmp = self
            .data_dir
            .join(format!(".adapters.tmp.{}", Uuid::new_v4()));
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    fn load_persisted_adapters(&mut self) -> Result<()> {
        let path = self.data_dir.join("active-adapters.json");
        if path.exists() {
            self.active_adapters = serde_json::from_slice(&fs::read(path)?)?;
        }
        Ok(())
    }

    fn persist_scopes(&self) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.adapter_scopes)?;
        let path = self.data_dir.join("adapter-scopes.json");
        let tmp = self
            .data_dir
            .join(format!(".scopes.tmp.{}", Uuid::new_v4()));
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    fn load_persisted_scopes(&mut self) -> Result<()> {
        let path = self.data_dir.join("adapter-scopes.json");
        if path.exists() {
            self.adapter_scopes = serde_json::from_slice(&fs::read(path)?)?;
        }
        Ok(())
    }

    fn load_persisted_policies(&mut self) -> Result<()> {
        let path = self.data_dir.join("sync-policies.json");
        if path.exists() {
            self.mesh_policies = serde_json::from_slice(&fs::read(path)?)?;
        }
        Ok(())
    }

    fn persist_roots(&self) -> Result<()> {
        let serializable: BTreeMap<String, (loom_adapter::RootKind, PathBuf)> = self
            .root_bindings
            .iter()
            .map(|(k, v)| (k.clone(), (v.kind, v.local_directory.clone())))
            .collect();
        let bytes = serde_json::to_vec_pretty(&serializable)?;
        let path = self.data_dir.join("root-bindings.json");
        let tmp = self.data_dir.join(format!(".roots.tmp.{}", Uuid::new_v4()));
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    fn load_persisted_roots(&mut self) -> Result<()> {
        let path = self.data_dir.join("root-bindings.json");
        if path.exists() {
            let loaded: BTreeMap<String, (loom_adapter::RootKind, PathBuf)> =
                serde_json::from_slice(&fs::read(path)?)?;
            self.root_bindings = loaded
                .into_iter()
                .map(|(k, (kind, local_directory))| {
                    (
                        k,
                        RootBinding {
                            kind,
                            local_directory,
                        },
                    )
                })
                .collect();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loom_adapter::RootKind;

    #[test]
    fn activates_and_persists_adapter_without_key_ceremony() {
        let tmp = tempfile::tempdir().unwrap();
        let agent_dir = tmp.path().join("demo-agent");
        fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        fs::write(
            agent_dir.join("sessions/s1.jsonl"),
            "{\"record_id\":\"r1\",\"session_id\":\"s1\",\"role\":\"user\",\"message\":{\"text\":\"hello\"}}\n",
        )
        .unwrap();

        let state_dir = tmp.path().join("loom-state");
        let mut engine = LoomEngine::open(&state_dir).unwrap();
        engine.bind_root(
            "agentdata",
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: agent_dir.clone(),
            },
        );
        let yaml = "version: 1\nkind: Adapter\nid: demo-cli\nroots:\n  agentdata: agentData\nsources:\n  s1:\n    kind: textLog\n    encoding: jsonl\n    rootId: agentdata\n    glob: [sessions, '*.jsonl']\n    fields:\n      id: /record_id\n      sessionId: /session_id\n      role: /role\n      text: /message/text\n";
        let entry = engine.activate_adapter_yaml(yaml).unwrap();
        assert_eq!(entry.adapter_id, "demo-cli");
        drop(engine);

        let reloaded = LoomEngine::open(&state_dir).unwrap();
        assert!(reloaded.active_adapters().contains_key("demo-cli"));
        assert!(reloaded.root_binding("agentdata").is_some());
    }
}
