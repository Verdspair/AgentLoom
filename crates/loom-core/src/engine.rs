use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use loom_adapter::{
    AdapterDoc, ApplyRequest, ApplyResult, ApplyState, Candidate, DryRunContext, DryRunResult,
    Envelope, InspectResult, InspectionPermit, Issue, IssueCode, Operation, OptionsSpec,
    PolicyCaps, PreparedPlan, ProposeRequest, ProposeResult, ProposeState, RootBinding, ScanLimits,
    Scope, Status, ValidateResult, ValidationContext, digest_json, inspect_directory,
    parse_adapter_yaml, prepare_candidate_plan, root_mapping_digest, validate_candidate,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::apply::ApplyCoordinator;
use crate::catalog::CatalogIndex;
use crate::error::{CoreError, Result};
use crate::event_bus::{EventBus, LoomEventKind};
use crate::rollback::{DEFAULT_RETAIN_SNAPSHOTS, RollbackVault};
use crate::store::AuthorityStore;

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

#[derive(Debug, Clone)]
struct ApprovalGrant {
    plan_id: String,
    scope: Scope,
    expires_at: DateTime<Utc>,
    consumed: bool,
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
    policy_head: String,
    active_adapters: BTreeMap<String, ActiveAdapterEntry>,
    root_bindings: BTreeMap<String, RootBinding>,
    inspections: BTreeMap<String, InspectionPermit>,
    plans: BTreeMap<String, StoredPlan>,
    drafts: BTreeMap<String, PendingDraft>,
    approvals: BTreeMap<String, ApprovalGrant>,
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
            policy_head: "sha256:0000000000000000000000000000000000000000000000000000000000000000"
                .into(),
            active_adapters: BTreeMap::new(),
            root_bindings: BTreeMap::new(),
            inspections: BTreeMap::new(),
            plans: BTreeMap::new(),
            drafts: BTreeMap::new(),
            approvals: BTreeMap::new(),
            applied_ops: BTreeMap::new(),
        };
        engine.load_persisted_adapters()?;
        Ok(engine)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn set_policy_head(&mut self, head: impl Into<String>) {
        self.policy_head = head.into();
    }

    pub fn bind_root(&mut self, root_id: impl Into<String>, binding: RootBinding) {
        self.root_bindings.insert(root_id.into(), binding);
    }

    pub fn active_adapters(&self) -> &BTreeMap<String, ActiveAdapterEntry> {
        &self.active_adapters
    }

    pub fn pending_drafts(&self) -> Vec<PendingDraft> {
        self.drafts.values().cloned().collect()
    }

    pub fn inspect_dir(
        &mut self,
        dir: &Path,
        scope: Scope,
        limits: &ScanLimits,
    ) -> Envelope<InspectResult> {
        match inspect_directory(dir, limits) {
            Ok(res) => {
                let mapping_digest = root_mapping_digest(&self.root_bindings)
                    .unwrap_or_else(|_| self.policy_head.clone());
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
            policy_head: &self.policy_head,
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
                vec![Issue::error(
                    IssueCode::PlanStale,
                    "plan not found or expired",
                )],
            );
        };
        if stored.prepared.expires_at < Utc::now()
            || stored.prepared.scope != req.scope
            || stored.prepared.config_digest != req.config_digest
            || stored.prepared.base_revision != req.base_revision
        {
            return Envelope::error(
                Operation::Propose,
                Status::Blocked,
                vec![Issue::error(
                    IssueCode::PlanStale,
                    "plan does not match request or has expired",
                )],
            );
        }
        if let Some(existing) = self.drafts.values().find(|d| d.plan_id == req.plan_id) {
            return Envelope::ok(
                Operation::Propose,
                ProposeResult {
                    draft_id: existing.draft_id.clone(),
                    plan_id: existing.plan_id.clone(),
                    state: ProposeState::PendingReview,
                    expires_at: existing.expires_at,
                },
            );
        }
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

    pub fn issue_human_approval_token(&mut self, plan_id: &str, scope: &Scope) -> Result<String> {
        let stored = self
            .plans
            .get(plan_id)
            .ok_or_else(|| CoreError::StalePlan("plan not found".into()))?;
        if stored.prepared.expires_at < Utc::now() || &stored.prepared.scope != scope {
            return Err(CoreError::StalePlan(
                "plan expired or scope mismatch".into(),
            ));
        }
        let token = format!("appr-{}", Uuid::new_v4());
        self.approvals.insert(
            token.clone(),
            ApprovalGrant {
                plan_id: plan_id.to_string(),
                scope: scope.clone(),
                expires_at: Utc::now() + Duration::minutes(10),
                consumed: false,
            },
        );
        Ok(token)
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

        let Some(grant) = self.approvals.get(&req.approval_token) else {
            return Envelope::error(
                Operation::Apply,
                Status::Blocked,
                vec![Issue::error(
                    IssueCode::ApprovalRequired,
                    "valid local human approval token required",
                )],
            );
        };
        if grant.consumed
            || grant.expires_at < Utc::now()
            || grant.plan_id != req.plan_id
            || grant.scope != req.scope
        {
            return Envelope::error(
                Operation::Apply,
                Status::Blocked,
                vec![Issue::error(
                    IssueCode::ApprovalRequired,
                    "approval token invalid, consumed, or expired",
                )],
            );
        }

        let current_mapping =
            root_mapping_digest(&self.root_bindings).unwrap_or_else(|_| self.policy_head.clone());
        let (adapter_id, config_digest, config_yaml, fingerprints) = {
            let Some(stored) = self.plans.get(&req.plan_id) else {
                return Envelope::error(
                    Operation::Apply,
                    Status::Blocked,
                    vec![Issue::error(
                        IssueCode::PlanStale,
                        "plan missing or expired",
                    )],
                );
            };
            if stored.prepared.expires_at < Utc::now()
                || stored.prepared.scope != req.scope
                || stored.prepared.config_digest != req.config_digest
                || stored.prepared.base_revision != req.base_revision
                || stored.prepared.policy_head != self.policy_head
                || stored.prepared.root_mapping_digest != current_mapping
            {
                return Envelope::error(
                    Operation::Apply,
                    Status::Blocked,
                    vec![Issue::error(
                        IssueCode::PlanStale,
                        "plan invalidated by policy, mapping, or expiration",
                    )],
                );
            }
            (
                stored.prepared.adapter_id.clone(),
                stored.prepared.config_digest.clone(),
                stored.config_yaml.clone(),
                stored.prepared.fingerprints.clone(),
            )
        };

        let current_rev = self
            .active_adapters
            .get(&adapter_id)
            .map(|a| a.revision.clone());
        if current_rev != req.base_revision {
            return Envelope::error(
                Operation::Apply,
                Status::Blocked,
                vec![Issue::error(
                    IssueCode::BaseChanged,
                    "active adapter revision changed since dry-run",
                )],
            );
        }

        if let Some(g) = self.approvals.get_mut(&req.approval_token) {
            g.consumed = true;
        }
        let entry = ActiveAdapterEntry {
            adapter_id,
            revision: config_digest,
            config_yaml,
            fingerprints,
            activated_at: Utc::now(),
        };
        self.active_adapters
            .insert(entry.adapter_id.clone(), entry.clone());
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
            adapter_id: entry.adapter_id.clone(),
            revision: entry.revision,
            previous_revision: current_rev,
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
            Some(entry.adapter_id),
            "adapter revision activated",
            false,
        );
        Envelope::ok(Operation::Apply, result)
    }

    pub fn remove_adapter(&mut self, adapter_id: &str) -> Result<bool> {
        let existed = self.active_adapters.remove(adapter_id).is_some();
        if existed {
            self.persist_adapters()?;
        }
        Ok(existed)
    }

    fn adapters_path(&self) -> PathBuf {
        self.data_dir.join("active-adapters.json")
    }

    fn persist_adapters(&self) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.active_adapters)?;
        let path = self.adapters_path();
        let tmp = self
            .data_dir
            .join(format!(".adapters.tmp.{}", Uuid::new_v4()));
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    fn load_persisted_adapters(&mut self) -> Result<()> {
        let path = self.adapters_path();
        if !path.exists() {
            return Ok(());
        }
        let bytes = fs::read(path)?;
        self.active_adapters = serde_json::from_slice(&bytes)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loom_adapter::RootKind;

    #[test]
    fn executes_full_inspect_validate_dry_run_propose_approve_idempotent_apply_pipeline() {
        let tmp = tempfile::tempdir().unwrap();
        let agent_dir = tmp.path().join("demo-agent-data");
        fs::create_dir_all(agent_dir.join("sessions")).unwrap();
        fs::write(
            agent_dir.join("sessions/s1.jsonl"),
            "{\"record_id\":\"r1\",\"session_id\":\"s1\",\"role\":\"user\",\"message\":{\"text\":\"hello\"}}\n",
        )
        .unwrap();

        let mut engine = LoomEngine::open(&tmp.path().join("loom-state")).unwrap();
        let scope = Scope {
            workspace_id: "demo-app".into(),
            device_id: "alice-mac".into(),
        };
        engine.bind_root(
            "agentdata",
            RootBinding {
                kind: RootKind::AgentData,
                local_directory: agent_dir.clone(),
            },
        );

        let inspect_env = engine.inspect_dir(&agent_dir, scope.clone(), &ScanLimits::default());
        assert_eq!(inspect_env.status, Status::Ok);
        let inspection_id = inspect_env.result.unwrap().inspection_id;

        let yaml = r#"version: 1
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
"#;
        let cand = Candidate {
            api_version: 1,
            scope: scope.clone(),
            config_yaml: yaml.into(),
            base_revision: None,
            inspection_id: Some(inspection_id),
        };
        let val_env = engine.validate_adapter(&cand, scope.clone());
        assert_eq!(val_env.status, Status::Ok);

        let dry_env = engine.dry_run_adapter(
            &cand,
            scope.clone(),
            &DryRunLayerOptions::default(),
            &PolicyCaps::default(),
            &ScanLimits::default(),
        );
        assert_eq!(dry_env.status, Status::Ok);
        let dry_res = dry_env.result.unwrap();
        let plan_id = dry_res.plan_id.expect("planId issued");

        let prop_env = engine.propose_adapter_draft(&ProposeRequest {
            api_version: 1,
            scope: scope.clone(),
            plan_id: plan_id.clone(),
            config_digest: dry_res.config_digest.clone(),
            base_revision: None,
        });
        assert_eq!(prop_env.status, Status::Ok);
        assert_eq!(engine.pending_drafts().len(), 1);

        let apply_without_approval = engine.apply_adapter(&ApplyRequest {
            api_version: 1,
            scope: scope.clone(),
            plan_id: plan_id.clone(),
            config_digest: dry_res.config_digest.clone(),
            base_revision: None,
            approval_token: "forged-token".into(),
            operation_id: "op-apply-1".into(),
        });
        assert_eq!(apply_without_approval.status, Status::Blocked);

        let token = engine.issue_human_approval_token(&plan_id, &scope).unwrap();
        let req = ApplyRequest {
            api_version: 1,
            scope: scope.clone(),
            plan_id,
            config_digest: dry_res.config_digest,
            base_revision: None,
            approval_token: token,
            operation_id: "op-apply-1".into(),
        };
        let applied = engine.apply_adapter(&req);
        assert_eq!(applied.status, Status::Ok);
        assert!(!applied.result.as_ref().unwrap().replayed);

        let replayed = engine.apply_adapter(&req);
        assert_eq!(replayed.status, Status::Ok);
        assert!(replayed.result.as_ref().unwrap().replayed);
        assert!(engine.active_adapters().contains_key("demo-cli"));
    }
}
