use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{CoreError, Result};
use crate::store::sha256_prefixed;

pub const DEFAULT_RETAIN_SNAPSHOTS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommitStage {
    Prepared,
    BackedUp,
    CommitIntent,
    Published,
    Verified,
    RolledBack,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFileEntry {
    pub relative_path: String,
    pub digest: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotRecord {
    pub snapshot_id: String,
    pub target_id: String,
    pub commit_seq: u64,
    pub preimage_absent: bool,
    pub files: Vec<SnapshotFileEntry>,
    pub pinned: bool,
    pub conflict_protected: bool,
    pub in_flight: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitJournalEntry {
    pub commit_id: String,
    pub target_id: String,
    pub snapshot_id: String,
    pub stage: CommitStage,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResult {
    pub restored_snapshot_id: String,
    pub undo_snapshot_id: String,
    pub restored_files: usize,
}

pub struct RollbackVault {
    root: PathBuf,
    retain_count: usize,
}

impl RollbackVault {
    pub fn open(root: &Path, retain_count: usize) -> Result<Self> {
        fs::create_dir_all(root.join("snapshots"))?;
        fs::create_dir_all(root.join("journal"))?;
        Ok(Self {
            root: root.to_path_buf(),
            retain_count: retain_count.max(1),
        })
    }

    pub fn retain_count(&self) -> usize {
        self.retain_count
    }

    pub fn set_retain_count(&mut self, retain_count: usize) {
        self.retain_count = retain_count.max(1);
    }

    pub fn capture_preimage(
        &self,
        target_id: &str,
        target_dir: &Path,
        relative_files: &[String],
    ) -> Result<SnapshotRecord> {
        let next_seq = self
            .list_snapshots(Some(target_id))?
            .iter()
            .map(|s| s.commit_seq)
            .max()
            .unwrap_or(0)
            + 1;
        let snapshot_id = format!("snap-{:06}-{}", next_seq, Uuid::new_v4());
        let snap_dir = self.root.join("snapshots").join(&snapshot_id);
        let files_dir = snap_dir.join("files");
        fs::create_dir_all(&files_dir)?;

        let mut entries = Vec::new();
        let mut any_exists = false;
        for rel in relative_files {
            validate_relative_path(rel)?;
            let src = target_dir.join(rel);
            if !src.exists() {
                continue;
            }
            let meta = fs::symlink_metadata(&src)?;
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(CoreError::PathEscape(format!(
                    "refusing to snapshot symlink or non-file {rel}"
                )));
            }
            any_exists = true;
            let bytes = fs::read(&src)?;
            let digest = sha256_prefixed(&bytes);
            let dst = files_dir.join(rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            write_synced(&dst, &bytes)?;
            entries.push(SnapshotFileEntry {
                relative_path: rel.clone(),
                digest,
                bytes: bytes.len() as u64,
            });
        }

        let record = SnapshotRecord {
            snapshot_id: snapshot_id.clone(),
            target_id: target_id.to_string(),
            commit_seq: next_seq,
            preimage_absent: !any_exists,
            files: entries,
            pinned: false,
            conflict_protected: false,
            in_flight: true,
            created_at: Utc::now(),
        };
        self.write_snapshot_meta(&record)?;
        Ok(record)
    }

    pub fn mark_snapshot_flags(
        &self,
        snapshot_id: &str,
        pinned: Option<bool>,
        conflict_protected: Option<bool>,
        in_flight: Option<bool>,
    ) -> Result<SnapshotRecord> {
        let mut rec = self.load_snapshot(snapshot_id)?;
        if let Some(v) = pinned {
            rec.pinned = v;
        }
        if let Some(v) = conflict_protected {
            rec.conflict_protected = v;
        }
        if let Some(v) = in_flight {
            rec.in_flight = v;
        }
        self.write_snapshot_meta(&rec)?;
        Ok(rec)
    }

    pub fn record_journal_stage(
        &self,
        commit_id: &str,
        target_id: &str,
        snapshot_id: &str,
        stage: CommitStage,
    ) -> Result<CommitJournalEntry> {
        let entry = CommitJournalEntry {
            commit_id: commit_id.to_string(),
            target_id: target_id.to_string(),
            snapshot_id: snapshot_id.to_string(),
            stage,
            updated_at: Utc::now(),
        };
        let bytes = serde_json::to_vec(&entry)?;
        let path = self.root.join("journal").join(format!("{commit_id}.json"));
        write_atomic(&path, &bytes)?;
        if matches!(stage, CommitStage::Verified | CommitStage::RolledBack) {
            let _ = self.mark_snapshot_flags(snapshot_id, None, None, Some(false));
        }
        Ok(entry)
    }

    pub fn recover_pending_commits(&self) -> Result<Vec<CommitJournalEntry>> {
        let mut pending = Vec::new();
        for entry in fs::read_dir(self.root.join("journal"))? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let item: CommitJournalEntry = serde_json::from_slice(&fs::read(&path)?)?;
            if !matches!(item.stage, CommitStage::Verified | CommitStage::RolledBack) {
                pending.push(item);
            }
        }
        pending.sort_by_key(|a| a.updated_at);
        Ok(pending)
    }

    pub fn list_snapshots(&self, target_id: Option<&str>) -> Result<Vec<SnapshotRecord>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.root.join("snapshots"))? {
            let path = entry?.path().join("meta.json");
            if !path.exists() {
                continue;
            }
            let rec: SnapshotRecord = serde_json::from_slice(&fs::read(&path)?)?;
            if target_id.is_none_or(|t| t == rec.target_id) {
                out.push(rec);
            }
        }
        out.sort_by_key(|a| a.commit_seq);
        Ok(out)
    }

    pub fn load_snapshot(&self, snapshot_id: &str) -> Result<SnapshotRecord> {
        let path = self
            .root
            .join("snapshots")
            .join(snapshot_id)
            .join("meta.json");
        if !path.exists() {
            return Err(CoreError::NotFound(format!(
                "snapshot {snapshot_id} not found"
            )));
        }
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }

    pub fn prune_target(&self, target_id: &str) -> Result<Vec<String>> {
        let snaps = self.list_snapshots(Some(target_id))?;
        let mut eligible: Vec<SnapshotRecord> = snaps
            .into_iter()
            .filter(|s| !s.pinned && !s.conflict_protected && !s.in_flight)
            .collect();
        if eligible.len() <= self.retain_count {
            return Ok(Vec::new());
        }
        eligible.sort_by_key(|a| std::cmp::Reverse(a.commit_seq));
        let mut removed = Vec::new();
        for old in eligible.into_iter().skip(self.retain_count) {
            let dir = self.root.join("snapshots").join(&old.snapshot_id);
            if dir.exists() {
                fs::remove_dir_all(&dir)?;
            }
            removed.push(old.snapshot_id);
        }
        Ok(removed)
    }

    pub fn restore_snapshot(&self, snapshot_id: &str, target_dir: &Path) -> Result<RestoreResult> {
        let target_snap = self.load_snapshot(snapshot_id)?;
        let snap_files_dir = self.root.join("snapshots").join(snapshot_id).join("files");

        let mut verified_payloads: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for entry in &target_snap.files {
            validate_relative_path(&entry.relative_path)?;
            let src = snap_files_dir.join(&entry.relative_path);
            let bytes = fs::read(&src)?;
            if sha256_prefixed(&bytes) != entry.digest {
                return Err(CoreError::Storage(format!(
                    "snapshot {snapshot_id} file {} failed integrity check",
                    entry.relative_path
                )));
            }
            verified_payloads.insert(entry.relative_path.clone(), bytes);
        }

        let current_rel_paths: Vec<String> = verified_payloads.keys().cloned().collect();
        let undo_snap =
            self.capture_preimage(&target_snap.target_id, target_dir, &current_rel_paths)?;
        self.mark_snapshot_flags(&undo_snap.snapshot_id, None, None, Some(false))?;

        for (rel, bytes) in &verified_payloads {
            let dst = target_dir.join(rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            write_atomic(&dst, bytes)?;
        }

        Ok(RestoreResult {
            restored_snapshot_id: snapshot_id.to_string(),
            undo_snapshot_id: undo_snap.snapshot_id,
            restored_files: verified_payloads.len(),
        })
    }

    fn write_snapshot_meta(&self, record: &SnapshotRecord) -> Result<()> {
        let path = self
            .root
            .join("snapshots")
            .join(&record.snapshot_id)
            .join("meta.json");
        let bytes = serde_json::to_vec(record)?;
        write_atomic(&path, &bytes)
    }
}

fn validate_relative_path(rel: &str) -> Result<()> {
    if rel.is_empty() || rel.starts_with('/') || rel.starts_with('\\') {
        return Err(CoreError::PathEscape(
            "snapshot path must be relative".into(),
        ));
    }
    for seg in rel.split(['/', '\\']) {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains(':') {
            return Err(CoreError::PathEscape(format!(
                "illegal segment in snapshot path {rel}"
            )));
        }
    }
    Ok(())
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| CoreError::Storage("missing parent dir".into()))?;
    let tmp = parent.join(format!(".tmp.{}", Uuid::new_v4()));
    write_synced(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_latest_ten_while_preserving_pinned_and_supports_undoable_restore() {
        let tmp = tempfile::tempdir().unwrap();
        let vault =
            RollbackVault::open(&tmp.path().join("vault"), DEFAULT_RETAIN_SNAPSHOTS).unwrap();
        let target = tmp.path().join("target");
        fs::create_dir_all(&target).unwrap();

        let mut ids = Vec::new();
        for i in 1..=13u32 {
            fs::write(target.join("state.json"), format!("v{i}")).unwrap();
            let snap = vault
                .capture_preimage("demo-target", &target, &["state.json".into()])
                .unwrap();
            vault
                .record_journal_stage(
                    &format!("commit-{i}"),
                    "demo-target",
                    &snap.snapshot_id,
                    CommitStage::Verified,
                )
                .unwrap();
            ids.push(snap.snapshot_id);
        }
        vault
            .mark_snapshot_flags(&ids[0], Some(true), None, None)
            .unwrap();

        let removed = vault.prune_target("demo-target").unwrap();
        assert_eq!(removed.len(), 2);
        assert!(vault.load_snapshot(&ids[0]).is_ok());

        fs::write(target.join("state.json"), "corrupted-v99").unwrap();
        let res = vault.restore_snapshot(&ids[0], &target).unwrap();
        assert_eq!(fs::read_to_string(target.join("state.json")).unwrap(), "v1");

        vault
            .restore_snapshot(&res.undo_snapshot_id, &target)
            .unwrap();
        assert_eq!(
            fs::read_to_string(target.join("state.json")).unwrap(),
            "corrupted-v99"
        );
    }

    #[test]
    fn recovers_unfinished_journal_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = RollbackVault::open(&tmp.path().join("vault"), 10).unwrap();
        let target = tmp.path().join("target");
        fs::create_dir_all(&target).unwrap();
        let snap = vault.capture_preimage("t1", &target, &[]).unwrap();
        vault
            .record_journal_stage(
                "c-pending",
                "t1",
                &snap.snapshot_id,
                CommitStage::CommitIntent,
            )
            .unwrap();
        let pending = vault.recover_pending_commits().unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].commit_id, "c-pending");
    }
}
