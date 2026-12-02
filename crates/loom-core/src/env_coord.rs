use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::store::sha256_prefixed;

const LOCKFILE_SPECS: &[(&str, &str, &str)] = &[
    ("mise.toml", "mise", "mise install"),
    ("uv.lock", "python-uv", "uv sync --locked"),
    (
        "pnpm-lock.yaml",
        "node-pnpm",
        "pnpm install --frozen-lockfile",
    ),
    ("package-lock.json", "node-npm", "npm ci"),
    ("Cargo.lock", "rust-cargo", "cargo fetch --locked"),
    ("go.sum", "go-mod", "go mod download"),
    (
        ".devcontainer/devcontainer.json",
        "devcontainer",
        "devcontainer up --workspace-folder .",
    ),
    (
        "devcontainer.json",
        "devcontainer",
        "devcontainer up --workspace-folder .",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvState {
    Unknown,
    Fingerprinted,
    PlanReady,
    AwaitApproval,
    Provisioning,
    Verified,
    Incompatible,
    Failed,
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockfileRecord {
    pub relative_path: String,
    pub ecosystem: String,
    pub digest: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEnvFingerprint {
    pub workspace_id: String,
    pub os: String,
    pub arch: String,
    pub lockfiles: Vec<LockfileRecord>,
    pub combined_digest: String,
    pub observed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvStep {
    pub ecosystem: String,
    pub command_preview: String,
    pub required: bool,
    pub requires_network: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvPlan {
    pub workspace_id: String,
    pub fingerprint_digest: String,
    pub target_os: String,
    pub target_arch: String,
    pub state: EnvState,
    pub steps: Vec<EnvStep>,
    pub created_at: DateTime<Utc>,
}

pub struct EnvCoordinator;

impl EnvCoordinator {
    pub fn fingerprint_workspace(
        workspace_id: &str,
        workspace_dir: &Path,
    ) -> Result<WorkspaceEnvFingerprint> {
        let mut lockfiles = Vec::new();
        for &(rel, eco, _) in LOCKFILE_SPECS {
            let path = workspace_dir.join(rel);
            if !path.exists() {
                continue;
            }
            let meta = fs::symlink_metadata(&path)?;
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            let bytes = fs::read(&path)?;
            lockfiles.push(LockfileRecord {
                relative_path: rel.to_string(),
                ecosystem: eco.to_string(),
                digest: sha256_prefixed(&bytes),
                bytes: bytes.len() as u64,
            });
        }
        lockfiles.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
        let combined_bytes = serde_jcs::to_vec(&lockfiles).unwrap_or_default();
        Ok(WorkspaceEnvFingerprint {
            workspace_id: workspace_id.to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            lockfiles,
            combined_digest: sha256_prefixed(&combined_bytes),
            observed_at: Utc::now(),
        })
    }

    pub fn build_env_plan(fingerprint: &WorkspaceEnvFingerprint, allow_network: bool) -> EnvPlan {
        let mut steps = Vec::new();
        for lf in &fingerprint.lockfiles {
            if let Some(&(_, _, cmd)) = LOCKFILE_SPECS
                .iter()
                .find(|&&(rel, _, _)| rel == lf.relative_path)
            {
                steps.push(EnvStep {
                    ecosystem: lf.ecosystem.clone(),
                    command_preview: cmd.to_string(),
                    required: lf.ecosystem != "devcontainer",
                    requires_network: !allow_network,
                });
            }
        }
        let state = if steps.is_empty() {
            EnvState::Fingerprinted
        } else {
            EnvState::AwaitApproval
        };
        EnvPlan {
            workspace_id: fingerprint.workspace_id.clone(),
            fingerprint_digest: fingerprint.combined_digest.clone(),
            target_os: std::env::consts::OS.to_string(),
            target_arch: std::env::consts::ARCH.to_string(),
            state,
            steps,
            created_at: Utc::now(),
        }
    }

    pub fn is_plan_stale(plan: &EnvPlan, latest: &WorkspaceEnvFingerprint) -> bool {
        plan.fingerprint_digest != latest.combined_digest
            || plan.target_os != latest.os
            || plan.target_arch != latest.arch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_lockfiles_builds_plan_without_executing_and_detects_staleness() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("uv.lock"), "version = 1\n").unwrap();
        fs::write(
            tmp.path().join("pnpm-lock.yaml"),
            "lockfileVersion: '9.0'\n",
        )
        .unwrap();

        let fp1 = EnvCoordinator::fingerprint_workspace("demo-app", tmp.path()).unwrap();
        assert_eq!(fp1.lockfiles.len(), 2);

        let plan = EnvCoordinator::build_env_plan(&fp1, false);
        assert_eq!(plan.state, EnvState::AwaitApproval);
        assert_eq!(plan.steps.len(), 2);
        assert!(!EnvCoordinator::is_plan_stale(&plan, &fp1));

        fs::write(tmp.path().join("uv.lock"), "version = 2\n").unwrap();
        let fp2 = EnvCoordinator::fingerprint_workspace("demo-app", tmp.path()).unwrap();
        assert!(EnvCoordinator::is_plan_stale(&plan, &fp2));
    }
}
