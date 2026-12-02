use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{CoreError, Result};
use crate::rollback::{CommitStage, RollbackVault};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteBarrierStatus {
    VerifiedStopped,
    TargetRunning { pids: Vec<u32> },
    Unverifiable { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyPlan {
    pub operation_id: String,
    pub target_id: String,
    pub workspace_id: String,
    pub base_revision: String,
    pub local_revision: String,
    pub remote_revision: String,
    pub target_dir: PathBuf,
    pub relative_files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplyOutcome {
    Applied {
        snapshot_id: String,
        target_revision: String,
    },
    QueuedWaitingExit {
        operation_id: String,
    },
    Forked {
        fork_id: String,
        local_head: String,
        remote_head: String,
    },
    Held {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveWriteLease {
    pub scope: String,
    pub holder_device: String,
    pub epoch: u64,
    pub granted_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuspendReport {
    pub flushed_pending_count: usize,
    pub retained_active_leases: usize,
    pub suspended_at: DateTime<Utc>,
}

#[derive(Default)]
pub struct ApplyCoordinator {
    pending_queue: VecDeque<ApplyPlan>,
    active_leases: BTreeMap<String, ActiveWriteLease>,
    forks: Vec<(String, String, String)>,
}

impl ApplyCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_write_lease(&mut self, lease: ActiveWriteLease) {
        self.active_leases.insert(lease.scope.clone(), lease);
    }

    pub fn active_leases(&self) -> &BTreeMap<String, ActiveWriteLease> {
        &self.active_leases
    }

    pub fn pending_queue(&self) -> &VecDeque<ApplyPlan> {
        &self.pending_queue
    }

    pub fn forks(&self) -> &[(String, String, String)] {
        &self.forks
    }

    pub fn evaluate_and_apply<F>(
        &mut self,
        plan: ApplyPlan,
        barrier: WriteBarrierStatus,
        vault: &RollbackVault,
        apply_fn: F,
    ) -> Result<ApplyOutcome>
    where
        F: FnOnce(&Path) -> Result<()>,
    {
        if plan.local_revision != plan.base_revision
            && plan.remote_revision != plan.base_revision
            && plan.local_revision != plan.remote_revision
        {
            let fork_id = format!("fork-{}", Uuid::new_v4());
            self.forks.push((
                fork_id.clone(),
                plan.local_revision.clone(),
                plan.remote_revision.clone(),
            ));
            return Ok(ApplyOutcome::Forked {
                fork_id,
                local_head: plan.local_revision,
                remote_head: plan.remote_revision,
            });
        }

        match barrier {
            WriteBarrierStatus::TargetRunning { .. } => {
                let op_id = plan.operation_id.clone();
                self.pending_queue.push_back(plan);
                Ok(ApplyOutcome::QueuedWaitingExit {
                    operation_id: op_id,
                })
            }
            WriteBarrierStatus::Unverifiable { reason } => Ok(ApplyOutcome::Held { reason }),
            WriteBarrierStatus::VerifiedStopped => {
                let snap = vault.capture_preimage(
                    &plan.target_id,
                    &plan.target_dir,
                    &plan.relative_files,
                )?;
                vault.record_journal_stage(
                    &plan.operation_id,
                    &plan.target_id,
                    &snap.snapshot_id,
                    CommitStage::BackedUp,
                )?;
                vault.record_journal_stage(
                    &plan.operation_id,
                    &plan.target_id,
                    &snap.snapshot_id,
                    CommitStage::CommitIntent,
                )?;
                match apply_fn(&plan.target_dir) {
                    Ok(()) => {
                        vault.record_journal_stage(
                            &plan.operation_id,
                            &plan.target_id,
                            &snap.snapshot_id,
                            CommitStage::Verified,
                        )?;
                        let _ = vault.prune_target(&plan.target_id);
                        Ok(ApplyOutcome::Applied {
                            snapshot_id: snap.snapshot_id,
                            target_revision: plan.remote_revision,
                        })
                    }
                    Err(err) => {
                        let _ = vault.restore_snapshot(&snap.snapshot_id, &plan.target_dir);
                        let _ = vault.record_journal_stage(
                            &plan.operation_id,
                            &plan.target_id,
                            &snap.snapshot_id,
                            CommitStage::RolledBack,
                        );
                        Err(err)
                    }
                }
            }
        }
    }

    pub fn on_target_exited<F>(
        &mut self,
        target_id: &str,
        current_local_revision: &str,
        barrier: WriteBarrierStatus,
        vault: &RollbackVault,
        mut apply_fn: F,
    ) -> Result<Vec<ApplyOutcome>>
    where
        F: FnMut(&ApplyPlan) -> Result<()>,
    {
        let mut remaining = VecDeque::new();
        let mut to_run = Vec::new();
        while let Some(plan) = self.pending_queue.pop_front() {
            if plan.target_id == target_id {
                to_run.push(plan);
            } else {
                remaining.push_back(plan);
            }
        }
        self.pending_queue = remaining;

        let mut outcomes = Vec::new();
        for mut plan in to_run {
            plan.local_revision = current_local_revision.to_string();
            let cloned = plan.clone();
            let outcome =
                self.evaluate_and_apply(plan, barrier.clone(), vault, |_| apply_fn(&cloned))?;
            outcomes.push(outcome);
        }
        Ok(outcomes)
    }

    pub fn on_system_suspend(&self) -> SuspendReport {
        SuspendReport {
            flushed_pending_count: self.pending_queue.len(),
            retained_active_leases: self.active_leases.len(),
            suspended_at: Utc::now(),
        }
    }

    pub fn release_write_lease_explicitly(
        &mut self,
        scope: &str,
        holder_device: &str,
    ) -> Result<ActiveWriteLease> {
        let Some(existing) = self.active_leases.get(scope) else {
            return Err(CoreError::NotFound(format!("lease {scope} not found")));
        };
        if existing.holder_device != holder_device {
            return Err(CoreError::Unauthorized(
                "only current lease holder may explicitly release write authority".into(),
            ));
        }
        Ok(self.active_leases.remove(scope).expect("present"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn queues_when_running_applies_on_exit_forks_on_concurrency_and_retains_lease_on_suspend() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = RollbackVault::open(&tmp.path().join("vault"), 10).unwrap();
        let target = tmp.path().join("target");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("session.jsonl"), "base\n").unwrap();

        let mut coord = ApplyCoordinator::new();
        coord.register_write_lease(ActiveWriteLease {
            scope: "demo-app:demo-cli".into(),
            holder_device: "alice-mac".into(),
            epoch: 1,
            granted_at: Utc::now(),
        });

        let suspend = coord.on_system_suspend();
        assert_eq!(suspend.retained_active_leases, 1);
        assert!(coord.active_leases().contains_key("demo-app:demo-cli"));

        let plan = ApplyPlan {
            operation_id: "op-1".into(),
            target_id: "demo-cli".into(),
            workspace_id: "demo-app".into(),
            base_revision: "rev-1".into(),
            local_revision: "rev-1".into(),
            remote_revision: "rev-2".into(),
            target_dir: target.clone(),
            relative_files: vec!["session.jsonl".into()],
        };
        let queued = coord
            .evaluate_and_apply(
                plan,
                WriteBarrierStatus::TargetRunning { pids: vec![4242] },
                &vault,
                |_| Ok(()),
            )
            .unwrap();
        assert!(matches!(queued, ApplyOutcome::QueuedWaitingExit { .. }));
        assert_eq!(coord.pending_queue().len(), 1);

        let outcomes = coord
            .on_target_exited(
                "demo-cli",
                "rev-1",
                WriteBarrierStatus::VerifiedStopped,
                &vault,
                |p| {
                    fs::write(p.target_dir.join("session.jsonl"), "base\nremote\n")?;
                    Ok(())
                },
            )
            .unwrap();
        assert!(matches!(outcomes[0], ApplyOutcome::Applied { .. }));
        assert_eq!(
            fs::read_to_string(target.join("session.jsonl")).unwrap(),
            "base\nremote\n"
        );

        let fork_plan = ApplyPlan {
            operation_id: "op-2".into(),
            target_id: "demo-cli".into(),
            workspace_id: "demo-app".into(),
            base_revision: "rev-2".into(),
            local_revision: "rev-3-local".into(),
            remote_revision: "rev-3-remote".into(),
            target_dir: target.clone(),
            relative_files: vec!["session.jsonl".into()],
        };
        let forked = coord
            .evaluate_and_apply(
                fork_plan,
                WriteBarrierStatus::VerifiedStopped,
                &vault,
                |_| Ok(()),
            )
            .unwrap();
        assert!(matches!(forked, ApplyOutcome::Forked { .. }));
    }
}
