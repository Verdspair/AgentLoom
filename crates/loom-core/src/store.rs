use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use loom_crypto::device::{DeviceIdentity, verify_signature};
use loom_crypto::envelope::{EpochKey, ObjectDescriptor, WorkspaceObjectEnvelope};
use loom_crypto::policy::PolicyStore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{CoreError, Result};

const EVENT_SIG_DOMAIN: &[u8] = b"agentloom/workspace-event/v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureQuality {
    Sealed,
    Observed,
    Partial,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEventBody {
    pub protocol_version: u16,
    pub workspace_id: String,
    pub origin_device: String,
    pub origin_seq: u64,
    pub prev_origin_digest: Option<String>,
    pub causal_parents: Vec<String>,
    pub refs: Vec<String>,
    pub policy_head: String,
    pub epoch: u64,
    pub event_type: String,
    pub recorded_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEvent {
    pub body: WorkspaceEventBody,
    pub digest: String,
    pub signature: Vec<u8>,
}

impl WorkspaceEvent {
    pub fn sign(body: WorkspaceEventBody, signer: &DeviceIdentity) -> Result<Self> {
        let canonical = serde_jcs::to_vec(&body)
            .map_err(|err| CoreError::InvalidInput(format!("event jcs failed: {err}")))?;
        let digest = sha256_prefixed(&canonical);
        let mut msg = Vec::with_capacity(EVENT_SIG_DOMAIN.len() + canonical.len());
        msg.extend_from_slice(EVENT_SIG_DOMAIN);
        msg.extend_from_slice(&canonical);
        let signature = signer.sign(&msg);
        Ok(Self {
            body,
            digest,
            signature,
        })
    }

    pub fn verify(&self, public_sign_key: &[u8; 32]) -> Result<()> {
        let canonical = serde_jcs::to_vec(&self.body)
            .map_err(|err| CoreError::InvalidInput(format!("event jcs failed: {err}")))?;
        let expected_digest = sha256_prefixed(&canonical);
        if self.digest != expected_digest {
            return Err(CoreError::Conflict(
                "workspace event digest mismatch".into(),
            ));
        }
        let mut msg = Vec::with_capacity(EVENT_SIG_DOMAIN.len() + canonical.len());
        msg.extend_from_slice(EVENT_SIG_DOMAIN);
        msg.extend_from_slice(&canonical);
        verify_signature(public_sign_key, &msg, &self.signature)?;
        Ok(())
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
pub struct GapRequest {
    pub workspace_id: String,
    pub missing_ranges: Vec<(String, u64, u64)>,
    pub missing_objects: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tombstone {
    pub tombstone_id: String,
    pub workspace_id: String,
    pub target_digest: String,
    pub issued_by: String,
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
            "quarantine",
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
            safe_filename(&event.body.workspace_id),
            safe_filename(&event.body.origin_device),
            event.body.origin_seq
        );
        let slot_path = events_dir.join(&slot_name);
        let bytes = serde_jcs::to_vec(event)
            .map_err(|err| CoreError::InvalidInput(format!("event serialize failed: {err}")))?;
        if slot_path.exists() {
            let existing: WorkspaceEvent = serde_json::from_slice(&fs::read(&slot_path)?)?;
            if existing.digest == event.digest {
                return Ok(false);
            }
            let q_name = format!(
                "equivocation__{}__{}.json",
                safe_filename(&slot_name),
                Uuid::new_v4()
            );
            let q_path = self.root.join("quarantine").join(q_name);
            write_immutable_file(&self.root.join("quarantine"), &q_path, &bytes)?;
            return Err(CoreError::Conflict(format!(
                "equivocation for origin {} seq {}",
                event.body.origin_device, event.body.origin_seq
            )));
        }
        write_immutable_file(&events_dir, &slot_path, &bytes)?;
        Ok(true)
    }

    pub fn list_events(&self, workspace_id: &str) -> Result<Vec<WorkspaceEvent>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.root.join("events"))? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let evt: WorkspaceEvent = serde_json::from_slice(&fs::read(&path)?)?;
            if evt.body.workspace_id == workspace_id {
                out.push(evt);
            }
        }
        out.sort_by(|a, b| {
            a.body
                .origin_device
                .cmp(&b.body.origin_device)
                .then_with(|| a.body.origin_seq.cmp(&b.body.origin_seq))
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

    pub fn publish_encrypted_outbox(
        &self,
        policy: &PolicyStore,
        workspace_id: &str,
        issuer: &DeviceIdentity,
        epoch_key: &EpochKey,
        descriptor: ObjectDescriptor,
        plaintext: &[u8],
    ) -> Result<(String, PathBuf)> {
        let env = WorkspaceObjectEnvelope::seal(
            policy,
            workspace_id,
            issuer,
            epoch_key,
            descriptor,
            plaintext,
        )?;
        let cbor = env.to_cbor()?;
        let opaque_id = hex::encode(env.object_id()?);
        let dir = self.outbox_dir();
        let path = dir.join(format!("{opaque_id}.loomobj"));
        write_immutable_file(&dir, &path, &cbor)?;
        Ok((format!("sha256:{opaque_id}"), path))
    }

    pub fn ingest_encrypted_inbox(
        &self,
        envelope_path: &Path,
        policy: &PolicyStore,
        workspace_id: &str,
        reader: &DeviceIdentity,
        epoch_key: &EpochKey,
    ) -> Result<(String, Vec<u8>)> {
        let raw = fs::read(envelope_path)?;
        let env = WorkspaceObjectEnvelope::from_cbor(&raw)?;
        let plaintext = env.open(policy, workspace_id, reader, epoch_key)?;
        let obj_digest = self.put_object(plaintext.as_slice())?;
        Ok((obj_digest, plaintext.to_vec()))
    }

    pub fn watermark(&self, workspace_id: &str) -> Result<SyncWatermark> {
        let events = self.list_events(workspace_id)?;
        let mut origin_high_water: BTreeMap<String, u64> = BTreeMap::new();
        let mut known_digests = BTreeSet::new();
        for evt in events {
            known_digests.insert(evt.digest);
            let entry = origin_high_water.entry(evt.body.origin_device).or_insert(0);
            if evt.body.origin_seq > *entry {
                *entry = evt.body.origin_seq;
            }
        }
        Ok(SyncWatermark {
            workspace_id: workspace_id.to_string(),
            origin_high_water,
            known_digests,
        })
    }

    pub fn compute_missing_gaps(
        &self,
        local: &SyncWatermark,
        remote: &SyncWatermark,
    ) -> Result<GapRequest> {
        if local.workspace_id != remote.workspace_id {
            return Err(CoreError::InvalidInput(
                "workspace mismatch in gap check".into(),
            ));
        }
        let mut missing_ranges = Vec::new();
        for (origin, &remote_seq) in &remote.origin_high_water {
            let local_seq = local.origin_high_water.get(origin).copied().unwrap_or(0);
            if remote_seq > local_seq {
                missing_ranges.push((origin.clone(), local_seq + 1, remote_seq));
            }
        }
        let missing_objects: Vec<String> = remote
            .known_digests
            .difference(&local.known_digests)
            .cloned()
            .collect();
        Ok(GapRequest {
            workspace_id: local.workspace_id.clone(),
            missing_ranges,
            missing_objects,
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
    use loom_crypto::admin::AdminRoot;
    use loom_crypto::policy::{
        AdminPolicy, DevicePolicyRecord, DeviceRole, EnrollmentProof, PolicyAnchor,
        PolicyHighWatermark, PolicyStore, RecoveryConfiguration, SignedPolicy,
        TrustedPolicyHighWatermark, VaultPolicyRecord, WorkspacePolicyRecord, WorkspaceRole,
    };
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct MemWatermark(Mutex<Option<PolicyHighWatermark>>);

    impl TrustedPolicyHighWatermark for MemWatermark {
        fn read(&self, _anchor: &PolicyAnchor) -> loom_crypto::Result<Option<PolicyHighWatermark>> {
            Ok(self.0.lock().unwrap().clone())
        }

        fn compare_and_set(
            &self,
            _anchor: &PolicyAnchor,
            expected: Option<&PolicyHighWatermark>,
            next: &PolicyHighWatermark,
        ) -> loom_crypto::Result<()> {
            let mut guard = self.0.lock().unwrap();
            if guard.as_ref() != expected {
                return Err(loom_crypto::CryptoError::Rollback);
            }
            *guard = Some(next.clone());
            Ok(())
        }
    }

    #[test]
    fn puts_verifies_detects_equivocation_and_checks_closure() {
        let tmp = tempfile::tempdir().unwrap();
        let store = AuthorityStore::open(tmp.path()).unwrap();
        let d1 = store.put_object(b"immutable payload").unwrap();
        let d1_again = store.put_object(b"immutable payload").unwrap();
        assert_eq!(d1, d1_again);
        assert_eq!(store.get_object(&d1).unwrap(), b"immutable payload");

        let dev = DeviceIdentity::generate().unwrap();
        let body = WorkspaceEventBody {
            protocol_version: 1,
            workspace_id: "demo-app".into(),
            origin_device: dev.id().as_str().to_string(),
            origin_seq: 1,
            prev_origin_digest: None,
            causal_parents: vec![],
            refs: vec![d1.clone()],
            policy_head: "sha256:0000000000000000000000000000000000000000000000000000000000000000"
                .into(),
            epoch: 1,
            event_type: "capture".into(),
            recorded_at: Utc::now(),
        };
        let ev1 = WorkspaceEvent::sign(body.clone(), &dev).unwrap();
        ev1.verify(&dev.public_keys().sign_pub).unwrap();
        assert!(store.append_event(&ev1).unwrap());
        assert!(!store.append_event(&ev1).unwrap());

        let mut conflicting_body = body;
        conflicting_body.event_type = "tampered".into();
        let ev_bad = WorkspaceEvent::sign(conflicting_body, &dev).unwrap();
        assert!(matches!(
            store.append_event(&ev_bad),
            Err(CoreError::Conflict(_))
        ));

        let manifest = CheckpointManifest {
            checkpoint_ref: "cp-1".into(),
            workspace_id: "demo-app".into(),
            parent_checkpoints: vec![],
            branch_id: "main".into(),
            capture_quality: CaptureQuality::Sealed,
            session_frontier: vec![ev1.digest.clone()],
            required_refs: vec![d1.clone()],
            optional_refs: vec![],
            env_fingerprint_ref: None,
            created_at: Utc::now(),
        };
        store.verify_closure(&manifest).unwrap();
        store.put_manifest(&manifest).unwrap();
    }

    #[test]
    fn roundtrips_encrypted_outbox_to_inbox_with_policy() {
        let tmp = tempfile::tempdir().unwrap();
        let store_a = AuthorityStore::open(&tmp.path().join("node-a")).unwrap();
        let store_b = AuthorityStore::open(&tmp.path().join("node-b")).unwrap();

        let root = AdminRoot::from_entropy(&[19u8; 32]).unwrap();
        let dev_a = DeviceIdentity::generate().unwrap();
        let epoch_key = EpochKey::generate().unwrap();
        let mut pol = AdminPolicy::genesis(
            "dom-demo",
            &root,
            VaultPolicyRecord {
                revision: 1,
                digest: [7u8; 32],
            },
        );
        pol.recovery_signers = RecoveryConfiguration::default();
        pol.devices.insert(
            dev_a.id().clone(),
            DevicePolicyRecord::new(&dev_a, DeviceRole::Admin),
        );
        let mut ws_members = BTreeMap::new();
        ws_members.insert(dev_a.id().clone(), WorkspaceRole::Owner);
        pol.workspaces.insert(
            "demo-app".into(),
            WorkspacePolicyRecord {
                epoch: 1,
                key_commitment: epoch_key.commitment(),
                acceptance_cutoff: None,
                frozen: false,
                members: ws_members,
            },
        );
        let mut enrollments = BTreeMap::new();
        enrollments.insert(
            dev_a.id().clone(),
            EnrollmentProof::issue("dom-demo", [0u8; 32], &dev_a, DeviceRole::Admin).unwrap(),
        );
        let signed = SignedPolicy::sign_genesis(pol, enrollments, &root).unwrap();
        let anchor = PolicyAnchor::new("dom-demo", signed.digest().unwrap());
        let wm = Arc::new(MemWatermark::default());
        let policy =
            PolicyStore::initialize(tmp.path().join("policy-a.cbor"), anchor, signed, wm).unwrap();

        let desc = ObjectDescriptor {
            kind: "uhl_batch".into(),
            schema_version: 1,
            causal_parents: vec![],
        };
        let (_opaque_id, out_path) = store_a
            .publish_encrypted_outbox(
                &policy,
                "demo-app",
                &dev_a,
                &epoch_key,
                desc,
                b"secret synced progress",
            )
            .unwrap();
        let (_plain_digest, plain) = store_b
            .ingest_encrypted_inbox(&out_path, &policy, "demo-app", &dev_a, &epoch_key)
            .unwrap();
        assert_eq!(plain, b"secret synced progress");
    }
}
