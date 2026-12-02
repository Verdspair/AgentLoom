use std::collections::BTreeMap;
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceSyncMode {
    #[default]
    HistoryOnly,
    DiffAware,
    LocalPrepare,
}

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
pub struct EnvDelta {
    pub workspace_id: String,
    pub source_platform: String,
    pub local_platform: String,
    pub platform_changed: bool,
    pub matched_lockfiles: Vec<String>,
    pub drifted_lockfiles: Vec<String>,
    pub missing_locally: Vec<String>,
    pub extra_locally: Vec<String>,
    pub guidance_lines: Vec<String>,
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

    pub fn diff_fingerprints(
        source: &WorkspaceEnvFingerprint,
        local: &WorkspaceEnvFingerprint,
    ) -> EnvDelta {
        let source_platform = format!("{}/{}", source.os, source.arch);
        let local_platform = format!("{}/{}", local.os, local.arch);
        let platform_changed = source_platform != local_platform;

        let src_map: BTreeMap<&str, &LockfileRecord> = source
            .lockfiles
            .iter()
            .map(|r| (r.relative_path.as_str(), r))
            .collect();
        let loc_map: BTreeMap<&str, &LockfileRecord> = local
            .lockfiles
            .iter()
            .map(|r| (r.relative_path.as_str(), r))
            .collect();

        let mut matched_lockfiles = Vec::new();
        let mut drifted_lockfiles = Vec::new();
        let mut missing_locally = Vec::new();
        let mut extra_locally = Vec::new();

        for (path, s_rec) in &src_map {
            match loc_map.get(path) {
                Some(l_rec) if l_rec.digest == s_rec.digest => {
                    matched_lockfiles.push((*path).to_string());
                }
                Some(_) => {
                    drifted_lockfiles.push((*path).to_string());
                }
                None => {
                    missing_locally.push((*path).to_string());
                }
            }
        }
        for path in loc_map.keys() {
            if !src_map.contains_key(path) {
                extra_locally.push((*path).to_string());
            }
        }

        let mut guidance_lines = Vec::new();
        if platform_changed {
            guidance_lines.push(format!(
                "Platform changed from {source_platform} to {local_platform}; native binaries and virtual environments must be rebuilt locally."
            ));
        }
        if !drifted_lockfiles.is_empty() {
            guidance_lines.push(format!(
                "Lockfiles drifted between source and local workspace: {}.",
                drifted_lockfiles.join(", ")
            ));
        }
        if !missing_locally.is_empty() {
            guidance_lines.push(format!(
                "Lockfiles present on source but absent locally: {}.",
                missing_locally.join(", ")
            ));
        }
        if guidance_lines.is_empty() {
            guidance_lines
                .push("Source and local runtime lockfiles match on the same platform.".to_string());
        }

        EnvDelta {
            workspace_id: local.workspace_id.clone(),
            source_platform,
            local_platform,
            platform_changed,
            matched_lockfiles,
            drifted_lockfiles,
            missing_locally,
            extra_locally,
            guidance_lines,
        }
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
    fn fingerprints_diffs_builds_plan_without_executing_and_detects_staleness() {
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
        let mut fp2 = EnvCoordinator::fingerprint_workspace("demo-app", tmp.path()).unwrap();
        assert!(EnvCoordinator::is_plan_stale(&plan, &fp2));

        fp2.os = "windows".into();
        fp2.arch = "x86_64".into();
        let delta = EnvCoordinator::diff_fingerprints(&fp1, &fp2);
        assert_eq!(delta.drifted_lockfiles, vec!["uv.lock"]);
        assert_eq!(delta.matched_lockfiles, vec!["pnpm-lock.yaml"]);
        assert!(!delta.guidance_lines.is_empty());
    }
}
