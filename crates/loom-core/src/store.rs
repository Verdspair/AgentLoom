use std::collections::{BTreeMap, BTreeSet};
#[cfg(unix)]
use std::fs::File;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{CoreError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureQuality {
    Sealed,
    Observed,
    Partial,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEvent {
    pub workspace_id: String,
    pub origin_device: String,
    pub origin_seq: u64,
    pub causal_parents: Vec<String>,
    pub refs: Vec<String>,
    pub event_type: String,
    pub digest: String,
    pub recorded_at: DateTime<Utc>,
}

impl WorkspaceEvent {
    pub fn create(
        workspace_id: impl Into<String>,
        origin_device: impl Into<String>,
        origin_seq: u64,
        causal_parents: Vec<String>,
        refs: Vec<String>,
        event_type: impl Into<String>,
    ) -> Result<Self> {
        let recorded_at = Utc::now();
        let mut evt = Self {
            workspace_id: workspace_id.into(),
            origin_device: origin_device.into(),
            origin_seq,
            causal_parents,
            refs,
            event_type: event_type.into(),
            digest: String::new(),
            recorded_at,
        };
        let bytes = serde_jcs::to_vec(&evt)
            .map_err(|err| CoreError::InvalidInput(format!("event jcs failed: {err}")))?;
        evt.digest = sha256_prefixed(&bytes);
        Ok(evt)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointManifest {
    pub checkpoint_ref: String,
    pub workspace_id: String,
    pub parent_checkpoints: Vec<String>,
    pub branch_id: String,
    pub capture_quality: CaptureQuality,
    pub session_frontier: Vec<String>,
    pub required_refs: Vec<String>,
    pub optional_refs: Vec<String>,
    pub env_fingerprint_ref: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncWatermark {
    pub workspace_id: String,
    pub origin_high_water: BTreeMap<String, u64>,
    pub known_digests: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tombstone {
    pub tombstone_id: String,
    pub workspace_id: String,
    pub target_digest: String,
    pub reason: String,
    pub issued_at: DateTime<Utc>,
}

pub struct AuthorityStore {
    root: PathBuf,
}

impl AuthorityStore {
    pub fn open(root: &Path) -> Result<Self> {
        for sub in [
            "objects",
            "events",
            "manifests",
            "outbox",
            "inbox",
            "tombstones",
        ] {
            fs::create_dir_all(root.join(sub))?;
        }
        Ok(Self {
            root: root.to_path_buf(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn outbox_dir(&self) -> PathBuf {
        self.root.join("outbox")
    }

    pub fn inbox_dir(&self) -> PathBuf {
        self.root.join("inbox")
    }

    pub fn put_object(&self, bytes: &[u8]) -> Result<String> {
        let digest = sha256_prefixed(bytes);
        let hex_part = digest.strip_prefix("sha256:").expect("prefix");
        let dir = self.root.join("objects");
        let final_path = dir.join(hex_part);
        if final_path.exists() {
            let existing = fs::read(&final_path)?;
            if sha256_prefixed(&existing) != digest {
                return Err(CoreError::Storage(format!(
                    "corrupted existing object for {digest}"
                )));
            }
            return Ok(digest);
        }
        write_immutable_file(&dir, &final_path, bytes)?;
        Ok(digest)
    }

    pub fn get_object(&self, digest: &str) -> Result<Vec<u8>> {
        let hex_part = validate_digest_hex(digest)?;
        let path = self.root.join("objects").join(hex_part);
        if !path.exists() {
            return Err(CoreError::NotFound(format!("object {digest} not found")));
        }
        let bytes = fs::read(&path)?;
        if sha256_prefixed(&bytes) != digest {
            return Err(CoreError::Storage(format!(
                "integrity check failed for object {digest}"
            )));
        }
        Ok(bytes)
    }

    pub fn has_object(&self, digest: &str) -> Result<bool> {
        let hex_part = validate_digest_hex(digest)?;
        Ok(self.root.join("objects").join(hex_part).exists())
    }

    pub fn append_event(&self, event: &WorkspaceEvent) -> Result<bool> {
        let events_dir = self.root.join("events");
        let slot_name = format!(
            "{}__{}__{:020}.json",
            safe_filename(&event.workspace_id),
            safe_filename(&event.origin_device),
            event.origin_seq
        );
        let slot_path = events_dir.join(&slot_name);
        let bytes = serde_jcs::to_vec(event)
            .map_err(|err| CoreError::InvalidInput(format!("event serialize failed: {err}")))?;
        if slot_path.exists() {
            let existing: WorkspaceEvent = serde_json::from_slice(&fs::read(&slot_path)?)?;
            if existing.digest == event.digest {
                return Ok(false);
            }
            return Err(CoreError::Conflict(format!(
                "conflicting event for {} seq {}",
                event.origin_device, event.origin_seq
            )));
        }
        write_immutable_file(&events_dir, &slot_path, &bytes)?;
        Ok(true)
    }

    pub fn list_events(&self, workspace_id: &str) -> Result<Vec<WorkspaceEvent>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.root.join("events"))? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let evt: WorkspaceEvent = serde_json::from_slice(&fs::read(&path)?)?;
            if evt.workspace_id == workspace_id {
                out.push(evt);
            }
        }
        out.sort_by(|a, b| {
            a.origin_device
                .cmp(&b.origin_device)
                .then_with(|| a.origin_seq.cmp(&b.origin_seq))
        });
        Ok(out)
    }

    pub fn put_manifest(&self, manifest: &CheckpointManifest) -> Result<String> {
        let bytes = serde_jcs::to_vec(manifest)
            .map_err(|err| CoreError::InvalidInput(format!("manifest serialize failed: {err}")))?;
        let digest = sha256_prefixed(&bytes);
        let dir = self.root.join("manifests");
        let path = dir.join(format!(
            "{}__{}.json",
            safe_filename(&manifest.workspace_id),
            safe_filename(&manifest.checkpoint_ref)
        ));
        write_immutable_file(&dir, &path, &bytes)?;
        Ok(digest)
    }

    pub fn verify_closure(&self, manifest: &CheckpointManifest) -> Result<()> {
        let mut missing = Vec::new();
        for req in &manifest.required_refs {
            if !self.has_object(req)? {
                missing.push(req.clone());
            }
        }
        if !missing.is_empty() {
            return Err(CoreError::IncompleteClosure(format!(
                "missing {} required objects",
                missing.len()
            )));
        }
        Ok(())
    }

    pub fn write_outbox_bundle(&self, bundle_id: &str, bytes: &[u8]) -> Result<PathBuf> {
        let dir = self.outbox_dir();
        let path = dir.join(format!("{}.loom.json", safe_filename(bundle_id)));
        write_immutable_file(&dir, &path, bytes)?;
        Ok(path)
    }

    pub fn write_inbox_bundle(&self, bundle_id: &str, bytes: &[u8]) -> Result<PathBuf> {
        let dir = self.inbox_dir();
        let path = dir.join(format!("{}.loom.json", safe_filename(bundle_id)));
        write_immutable_file(&dir, &path, bytes)?;
        Ok(path)
    }

    pub fn list_outbox_ids(&self) -> Result<Vec<String>> {
        let mut ids = Vec::new();
        for entry in fs::read_dir(self.outbox_dir())? {
            let path = entry?.path();
            if let Some(name) = path.file_name().and_then(|n| n.to_str())
                && let Some(stem) = name.strip_suffix(".loom.json")
            {
                ids.push(stem.to_string());
            }
        }
        ids.sort();
        Ok(ids)
    }

    pub fn read_outbox_bundle(&self, bundle_id: &str) -> Result<Vec<u8>> {
        let path = self
            .outbox_dir()
            .join(format!("{}.loom.json", safe_filename(bundle_id)));
        if !path.exists() {
            return Err(CoreError::NotFound(format!("bundle {bundle_id} not found")));
        }
        Ok(fs::read(path)?)
    }

    pub fn list_all_bundle_ids(&self) -> Result<Vec<String>> {
        let mut ids = BTreeSet::new();
        for dir in [self.outbox_dir(), self.inbox_dir()] {
            if !dir.exists() {
                continue;
            }
            for entry in fs::read_dir(dir)? {
                let path = entry?.path();
                if let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && let Some(stem) = name.strip_suffix(".loom.json")
                {
                    ids.insert(stem.to_string());
                }
            }
        }
        Ok(ids.into_iter().collect())
    }

    pub fn read_bundle(&self, bundle_id: &str) -> Result<Vec<u8>> {
        let file_name = format!("{}.loom.json", safe_filename(bundle_id));
        let outbox_path = self.outbox_dir().join(&file_name);
        if outbox_path.exists() {
            return Ok(fs::read(outbox_path)?);
        }
        let inbox_path = self.inbox_dir().join(&file_name);
        if inbox_path.exists() {
            return Ok(fs::read(inbox_path)?);
        }
        Err(CoreError::NotFound(format!("bundle {bundle_id} not found")))
    }

    pub fn watermark(&self, workspace_id: &str) -> Result<SyncWatermark> {
        let events = self.list_events(workspace_id)?;
        let mut origin_high_water: BTreeMap<String, u64> = BTreeMap::new();
        let mut known_digests = BTreeSet::new();
        for evt in events {
            known_digests.insert(evt.digest);
            let entry = origin_high_water.entry(evt.origin_device).or_insert(0);
            if evt.origin_seq > *entry {
                *entry = evt.origin_seq;
            }
        }
        Ok(SyncWatermark {
            workspace_id: workspace_id.to_string(),
            origin_high_water,
            known_digests,
        })
    }

    pub fn record_tombstone(
        &self,
        tombstone: &Tombstone,
        protected_refs: &BTreeSet<String>,
    ) -> Result<()> {
        if protected_refs.contains(&tombstone.target_digest) {
            return Err(CoreError::Conflict(format!(
                "cannot tombstone protected digest {}",
                tombstone.target_digest
            )));
        }
        let bytes = serde_jcs::to_vec(tombstone)
            .map_err(|err| CoreError::InvalidInput(format!("tombstone serialize failed: {err}")))?;
        let dir = self.root.join("tombstones");
        let path = dir.join(format!("{}.json", safe_filename(&tombstone.tombstone_id)));
        write_immutable_file(&dir, &path, &bytes)?;
        Ok(())
    }
}

pub fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
}

fn validate_digest_hex(digest: &str) -> Result<&str> {
    let hex_part = digest
        .strip_prefix("sha256:")
        .ok_or_else(|| CoreError::InvalidInput("digest must start with sha256:".into()))?;
    if hex_part.len() != 64
        || !hex_part
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Err(CoreError::InvalidInput("invalid sha256 hex digest".into()));
    }
    Ok(hex_part)
}

fn safe_filename(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn write_immutable_file(dir: &Path, final_path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp_path = dir.join(format!(".tmp.{}", Uuid::new_v4()));
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    match fs::hard_link(&tmp_path, final_path) {
        Ok(()) => {
            let _ = fs::remove_file(&tmp_path);
            sync_parent_dir(dir)?;
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = fs::remove_file(&tmp_path);
            Ok(())
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(CoreError::Io(err))
        }
    }
}

#[cfg(unix)]
fn sync_parent_dir(dir: &Path) -> Result<()> {
    let f = File::open(dir)?;
    f.sync_all()?;
    Ok(())
}

#[cfg(not(unix))]
fn sync_parent_dir(_dir: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_verifies_detects_conflict_and_writes_bundles() {
        let tmp = tempfile::tempdir().unwrap();
        let store = AuthorityStore::open(tmp.path()).unwrap();
        let d1 = store.put_object(b"immutable payload").unwrap();
        assert_eq!(store.put_object(b"immutable payload").unwrap(), d1);
        assert_eq!(store.get_object(&d1).unwrap(), b"immutable payload");

        let ev1 = WorkspaceEvent::create(
            "demo-app",
            "alice-mac",
            1,
            vec![],
            vec![d1.clone()],
            "capture",
        )
        .unwrap();
        assert!(store.append_event(&ev1).unwrap());
        assert!(!store.append_event(&ev1).unwrap());

        let mut bad = ev1.clone();
        bad.digest = sha256_prefixed(b"different");
        assert!(matches!(
            store.append_event(&bad),
            Err(CoreError::Conflict(_))
        ));

        store
            .write_outbox_bundle("bundle-1", b"{\"ok\":true}")
            .unwrap();
        assert_eq!(store.list_outbox_ids().unwrap(), vec!["bundle-1"]);
        assert_eq!(
            store.read_outbox_bundle("bundle-1").unwrap(),
            b"{\"ok\":true}"
        );
    }
}
