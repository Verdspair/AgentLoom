use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::admin::{AdminRoot, AdminUnlockAuthorization, root_fingerprint};
use crate::cbor;
use crate::device::{
    DeviceChallenge, DeviceId, DeviceIdentity, DeviceProof, DevicePublicKeys, verify_signature,
};
use crate::{CryptoError, Result};

pub type PolicyDigest = [u8; 32];

const PROTOCOL: &str = "agentloom/admin-policy";
const VERSION: u16 = 1;
const POLICY_DOMAIN: &[u8] = b"agentloom/admin-policy/record/v1";
const SIGNATURE_DOMAIN: &[u8] = b"agentloom/admin-policy/authorization/v1";
const STATE_DOMAIN: &[u8] = b"agentloom/admin-policy/local-state/v1";
const NULL_DIGEST: PolicyDigest = [0; 32];
const MAX_POLICY_WIRE_SIZE: usize = 1024 * 1024;
const MAX_STATE_SIZE: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeviceRole {
    Admin,
    Device,
}

impl DeviceRole {
    fn challenge_role(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Device => "device",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkspaceRole {
    Owner,
    Member,
    Viewer,
    BlindVault,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkspaceCapability {
    Read,
    Write,
    Owner,
}

impl WorkspaceRole {
    fn allows(self, capability: WorkspaceCapability) -> bool {
        match capability {
            WorkspaceCapability::Read => self != Self::BlindVault,
            WorkspaceCapability::Write => matches!(self, Self::Owner | Self::Member),
            WorkspaceCapability::Owner => self == Self::Owner,
        }
    }

    fn no_broader_than(self, previous: Self) -> bool {
        self == previous
            || (previous.allows(WorkspaceCapability::Read)
                && self != Self::BlindVault
                && [
                    WorkspaceCapability::Read,
                    WorkspaceCapability::Write,
                    WorkspaceCapability::Owner,
                ]
                .into_iter()
                .all(|right| !self.allows(right) || previous.allows(right)))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RemoteCapability {
    Control,
    Administer,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DevicePolicyRecord {
    pub public_keys: DevicePublicKeys,
    pub role: DeviceRole,
}

impl DevicePolicyRecord {
    pub fn new(identity: &DeviceIdentity, role: DeviceRole) -> Self {
        Self {
            public_keys: *identity.public_keys(),
            role,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RevokedDeviceRecord {
    pub device: DevicePolicyRecord,
    pub workspace_roles: BTreeMap<String, WorkspaceRole>,
    pub remote_grants: BTreeSet<RemoteCapability>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePolicyRecord {
    pub epoch: u64,
    pub key_commitment: PolicyDigest,
    pub acceptance_cutoff: Option<u64>,
    pub frozen: bool,
    pub members: BTreeMap<DeviceId, WorkspaceRole>,
}

pub type WorkspacePolicy = WorkspacePolicyRecord;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RootPolicyRecord {
    pub generation: u64,
    pub sign_pub: [u8; 32],
    pub recipient_pub: [u8; 32],
    pub fingerprint: String,
}

impl RootPolicyRecord {
    pub fn new(root: &AdminRoot, generation: u64) -> Self {
        Self {
            generation,
            sign_pub: root.signing_public_key(),
            recipient_pub: root.recipient_public_key(),
            fingerprint: root.root_fingerprint(),
        }
    }

    fn keys(&self) -> DevicePublicKeys {
        DevicePublicKeys {
            sign_pub: self.sign_pub,
            recipient_pub: self.recipient_pub,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VaultPolicyRecord {
    pub revision: u64,
    pub digest: PolicyDigest,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryConfiguration {
    pub threshold: u16,
    pub signers: BTreeSet<[u8; 32]>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AdminPolicy {
    pub protocol: String,
    pub version: u16,
    pub trust_domain_id: String,
    pub generation: u64,
    pub seq: u64,
    pub prev_digest: Option<PolicyDigest>,
    pub root: RootPolicyRecord,
    pub vault: VaultPolicyRecord,
    pub devices: BTreeMap<DeviceId, DevicePolicyRecord>,
    pub workspaces: BTreeMap<String, WorkspacePolicyRecord>,
    pub revoked_devices: BTreeMap<DeviceId, RevokedDeviceRecord>,
    pub remote_grants: BTreeMap<DeviceId, BTreeSet<RemoteCapability>>,
    pub recovery_signers: RecoveryConfiguration,
}

impl AdminPolicy {
    pub fn genesis(
        trust_domain_id: impl Into<String>,
        root: &AdminRoot,
        vault: VaultPolicyRecord,
    ) -> Self {
        Self {
            protocol: PROTOCOL.into(),
            version: VERSION,
            trust_domain_id: trust_domain_id.into(),
            generation: 1,
            seq: 0,
            prev_digest: None,
            root: RootPolicyRecord::new(root, 1),
            vault,
            devices: BTreeMap::new(),
            workspaces: BTreeMap::new(),
            revoked_devices: BTreeMap::new(),
            remote_grants: BTreeMap::new(),
            recovery_signers: RecoveryConfiguration::default(),
        }
    }

    pub fn successor(previous: &SignedPolicy) -> Result<Self> {
        let mut next = previous.policy.clone();
        next.seq = next.seq.checked_add(1).ok_or(CryptoError::InvalidInput)?;
        next.prev_digest = Some(previous.digest()?);
        Ok(next)
    }

    pub fn revocation_record(&self, device_id: &DeviceId) -> Result<RevokedDeviceRecord> {
        let device = self
            .devices
            .get(device_id)
            .ok_or(CryptoError::Unauthorized)?
            .clone();
        let workspace_roles = self
            .workspaces
            .iter()
            .filter_map(|(id, workspace)| {
                workspace
                    .members
                    .get(device_id)
                    .copied()
                    .map(|role| (id.clone(), role))
            })
            .collect();
        let remote_grants = self
            .remote_grants
            .get(device_id)
            .cloned()
            .unwrap_or_default();
        Ok(RevokedDeviceRecord {
            device,
            workspace_roles,
            remote_grants,
        })
    }

    fn validate(&self) -> Result<()> {
        if self.protocol != PROTOCOL || self.version != VERSION {
            return Err(CryptoError::Unsupported);
        }
        if !valid_name(&self.trust_domain_id)
            || self.trust_domain_id.len() > 128
            || self.generation == 0
            || self.root.generation == 0
            || self.vault.revision == 0
            || self.vault.digest == NULL_DIGEST
            || self.root.fingerprint
                != root_fingerprint(&self.root.sign_pub, &self.root.recipient_pub)
        {
            return Err(CryptoError::InvalidInput);
        }
        self.root.keys().verify()?;
        let mut commitments = BTreeSet::new();
        let mut keys = BTreeSet::from([self.root.sign_pub]);
        if !keys.insert(self.root.recipient_pub) {
            return Err(CryptoError::InvalidInput);
        }
        for (id, device) in self.devices.iter().chain(
            self.revoked_devices
                .iter()
                .map(|(id, revoked)| (id, &revoked.device)),
        ) {
            device.public_keys.verify()?;
            if &DeviceId::from_public_keys(&device.public_keys) != id
                || !keys.insert(device.public_keys.sign_pub)
                || !keys.insert(device.public_keys.recipient_pub)
            {
                return Err(CryptoError::InvalidInput);
            }
        }
        if usize::from(self.recovery_signers.threshold) > self.recovery_signers.signers.len()
            || (self.recovery_signers.threshold == 0) != self.recovery_signers.signers.is_empty()
        {
            return Err(CryptoError::InvalidInput);
        }
        for key in &self.recovery_signers.signers {
            let key_shape = ed25519_dalek::VerifyingKey::from_bytes(key)
                .map_err(|_| CryptoError::InvalidInput)?;
            if key_shape.is_weak() || !keys.insert(*key) {
                return Err(CryptoError::InvalidInput);
            }
        }
        for (id, workspace) in &self.workspaces {
            if !valid_name(id)
                || workspace.epoch == 0
                || workspace
                    .acceptance_cutoff
                    .is_some_and(|cutoff| cutoff == 0 || cutoff > self.seq)
                || workspace
                    .members
                    .keys()
                    .any(|id| !self.devices.contains_key(id))
                || (workspace.frozen != (workspace.key_commitment == NULL_DIGEST))
                || (!workspace.frozen && !commitments.insert(workspace.key_commitment))
                || (!workspace.frozen
                    && !workspace
                        .members
                        .values()
                        .any(|role| *role == WorkspaceRole::Owner))
            {
                return Err(CryptoError::InvalidInput);
            }
        }
        for (id, grants) in &self.remote_grants {
            let Some(device) = self.devices.get(id) else {
                return Err(CryptoError::InvalidInput);
            };
            if grants.is_empty()
                || (grants.contains(&RemoteCapability::Administer)
                    && device.role != DeviceRole::Admin)
            {
                return Err(CryptoError::InvalidInput);
            }
        }
        Ok(())
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentProof {
    pub challenge: DeviceChallenge,
    pub proof: DeviceProof,
}

impl EnrollmentProof {
    pub fn issue(
        trust_domain_id: &str,
        policy_head: PolicyDigest,
        identity: &DeviceIdentity,
        role: DeviceRole,
    ) -> Result<Self> {
        let challenge = DeviceChallenge::random(
            trust_domain_id,
            identity.id().clone(),
            "registration",
            role.challenge_role(),
            policy_head,
        )?;
        let proof = identity.prove(&challenge)?;
        Ok(Self { challenge, proof })
    }

    pub fn prove_rotation(
        trust_domain_id: &str,
        policy_head: PolicyDigest,
        root: &AdminRoot,
    ) -> Result<Self> {
        let keys = RootPolicyRecord::new(root, 1).keys();
        let challenge = DeviceChallenge::random(
            trust_domain_id,
            DeviceId::from_public_keys(&keys),
            "root-rotation",
            "root",
            policy_head,
        )?;
        let proof = root.prove(&challenge)?;
        Ok(Self { challenge, proof })
    }

    fn verify(
        &self,
        trust_domain_id: &str,
        policy_head: PolicyDigest,
        keys: &DevicePublicKeys,
        purpose: &str,
        role: &str,
    ) -> Result<()> {
        if self.challenge.trust_domain_id != trust_domain_id
            || self.challenge.device_id != DeviceId::from_public_keys(keys)
            || self.challenge.purpose != purpose
            || self.challenge.role != role
            || self.challenge.policy_head != policy_head
        {
            return Err(CryptoError::Authentication);
        }
        self.proof.verify(&self.challenge, keys)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryResolution {
    pub ancestor: PolicyDigest,
    pub covered_heads: BTreeSet<PolicyDigest>,
    pub disposition: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum PolicyApproval {
    Genesis {
        root_signature: Vec<u8>,
    },
    Ordinary {
        root_signature: Vec<u8>,
        admin: DeviceId,
        admin_signature: Vec<u8>,
        owners: BTreeMap<DeviceId, Vec<u8>>,
    },
    Recovery {
        signatures: BTreeMap<[u8; 32], Vec<u8>>,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignedPolicy {
    pub policy: AdminPolicy,
    pub enrollments: BTreeMap<DeviceId, EnrollmentProof>,
    pub new_root_proof: Option<EnrollmentProof>,
    pub resolution: Option<RecoveryResolution>,
    pub approval: PolicyApproval,
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
enum ApprovalContext<'a> {
    Genesis,
    Ordinary(&'a DeviceId),
    Recovery,
}

impl SignedPolicy {
    pub fn digest(&self) -> Result<PolicyDigest> {
        cbor::digest(POLICY_DOMAIN, &(&self.policy, &self.resolution))
    }

    pub fn from_cbor(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_POLICY_WIRE_SIZE {
            return Err(CryptoError::InvalidEncoding);
        }
        cbor::from_slice_exact(bytes)
    }

    pub fn to_cbor(&self) -> Result<Vec<u8>> {
        let bytes = cbor::to_vec(self)?;
        if bytes.len() > MAX_POLICY_WIRE_SIZE {
            return Err(CryptoError::InvalidEncoding);
        }
        Ok(bytes)
    }

    pub fn signature_payload(&self) -> Result<Vec<u8>> {
        let context = match &self.approval {
            PolicyApproval::Genesis { .. } => ApprovalContext::Genesis,
            PolicyApproval::Ordinary { admin, .. } => ApprovalContext::Ordinary(admin),
            PolicyApproval::Recovery { .. } => ApprovalContext::Recovery,
        };
        cbor::signing_bytes(
            SIGNATURE_DOMAIN,
            &(
                &self.policy,
                &self.enrollments,
                &self.new_root_proof,
                &self.resolution,
                context,
            ),
        )
    }

    pub fn sign_genesis(
        policy: AdminPolicy,
        enrollments: BTreeMap<DeviceId, EnrollmentProof>,
        root: &AdminRoot,
    ) -> Result<Self> {
        let mut record = Self {
            policy,
            enrollments,
            new_root_proof: None,
            resolution: None,
            approval: PolicyApproval::Genesis {
                root_signature: Vec::new(),
            },
        };
        record.approval = PolicyApproval::Genesis {
            root_signature: root.sign(&record.signature_payload()?),
        };
        record.verify_genesis()?;
        Ok(record)
    }

    pub fn sign_successor(
        policy: AdminPolicy,
        enrollments: BTreeMap<DeviceId, EnrollmentProof>,
        new_root: Option<&AdminRoot>,
        previous_root: &AdminRoot,
        admin: &DeviceIdentity,
        owners: &[&DeviceIdentity],
    ) -> Result<Self> {
        let new_root_proof = new_root
            .map(|root| {
                EnrollmentProof::prove_rotation(
                    &policy.trust_domain_id,
                    policy.prev_digest.ok_or(CryptoError::InvalidInput)?,
                    root,
                )
            })
            .transpose()?;
        let mut record = Self {
            policy,
            enrollments,
            new_root_proof,
            resolution: None,
            approval: PolicyApproval::Ordinary {
                root_signature: Vec::new(),
                admin: admin.id().clone(),
                admin_signature: Vec::new(),
                owners: BTreeMap::new(),
            },
        };
        let payload = record.signature_payload()?;
        record.approval = PolicyApproval::Ordinary {
            root_signature: previous_root.sign(&payload),
            admin: admin.id().clone(),
            admin_signature: admin.sign(&payload),
            owners: owners
                .iter()
                .map(|owner| (owner.id().clone(), owner.sign(&payload)))
                .collect(),
        };
        Ok(record)
    }

    pub fn recovery_proposal(
        policy: AdminPolicy,
        resolution: RecoveryResolution,
        enrollments: BTreeMap<DeviceId, EnrollmentProof>,
        new_root: Option<&AdminRoot>,
    ) -> Result<Self> {
        let new_root_proof = new_root
            .map(|root| {
                EnrollmentProof::prove_rotation(&policy.trust_domain_id, resolution.ancestor, root)
            })
            .transpose()?;
        Ok(Self {
            policy,
            enrollments,
            new_root_proof,
            resolution: Some(resolution),
            approval: PolicyApproval::Recovery {
                signatures: BTreeMap::new(),
            },
        })
    }

    pub fn add_recovery_signature(&mut self, signer: [u8; 32], signature: Vec<u8>) -> Result<()> {
        verify_signature(&signer, &self.signature_payload()?, &signature)?;
        let PolicyApproval::Recovery { signatures } = &mut self.approval else {
            return Err(CryptoError::InvalidInput);
        };
        signatures.insert(signer, signature);
        Ok(())
    }

    fn verify_genesis(&self) -> Result<()> {
        self.policy.validate()?;
        let PolicyApproval::Genesis { root_signature } = &self.approval else {
            return Err(CryptoError::InvalidInput);
        };
        if self.policy.seq != 0
            || self.policy.generation != 1
            || self.policy.root.generation != 1
            || self.policy.prev_digest.is_some()
            || self.new_root_proof.is_some()
            || self.resolution.is_some()
            || !self.policy.revoked_devices.is_empty()
            || !self
                .policy
                .devices
                .values()
                .any(|device| device.role == DeviceRole::Admin)
        {
            return Err(CryptoError::InvalidInput);
        }
        self.verify_enrollments(self.policy.devices.keys().cloned().collect(), NULL_DIGEST)?;
        verify_signature(
            &self.policy.root.sign_pub,
            &self.signature_payload()?,
            root_signature,
        )
    }

    fn verify_enrollments(
        &self,
        new_devices: BTreeSet<DeviceId>,
        parent: PolicyDigest,
    ) -> Result<()> {
        if !self.enrollments.keys().eq(new_devices.iter()) {
            return Err(CryptoError::Unauthorized);
        }
        for (id, enrollment) in &self.enrollments {
            let device = self
                .policy
                .devices
                .get(id)
                .ok_or(CryptoError::Unauthorized)?;
            enrollment.verify(
                &self.policy.trust_domain_id,
                parent,
                &device.public_keys,
                "registration",
                device.role.challenge_role(),
            )?;
        }
        Ok(())
    }

    fn verify_root_proof(&self, parent: PolicyDigest) -> Result<()> {
        self.new_root_proof
            .as_ref()
            .ok_or(CryptoError::Authentication)?
            .verify(
                &self.policy.trust_domain_id,
                parent,
                &self.policy.root.keys(),
                "root-rotation",
                "root",
            )
    }
}

fn verify_ordinary(
    record: &SignedPolicy,
    parent_digest: PolicyDigest,
    previous: &AdminPolicy,
) -> Result<()> {
    let next = &record.policy;
    let PolicyApproval::Ordinary {
        root_signature,
        admin,
        admin_signature,
        owners,
    } = &record.approval
    else {
        return Err(CryptoError::InvalidInput);
    };
    next.validate()?;
    if next.trust_domain_id != previous.trust_domain_id
        || next.generation != previous.generation
        || Some(next.seq) != previous.seq.checked_add(1)
        || next.prev_digest != Some(parent_digest)
        || next.recovery_signers != previous.recovery_signers
        || record.resolution.is_some()
    {
        return Err(CryptoError::InvalidInput);
    }
    let administrator = previous
        .devices
        .get(admin)
        .filter(|record| record.role == DeviceRole::Admin)
        .ok_or(CryptoError::Unauthorized)?;
    let payload = record.signature_payload()?;
    verify_signature(&previous.root.sign_pub, &payload, root_signature)?;
    verify_signature(
        &administrator.public_keys.sign_pub,
        &payload,
        admin_signature,
    )?;
    for (id, signature) in owners {
        let device = previous
            .devices
            .get(id)
            .or_else(|| next.devices.get(id))
            .ok_or(CryptoError::Unauthorized)?;
        verify_signature(&device.public_keys.sign_pub, &payload, signature)?;
    }
    if next.root == previous.root {
        if record.new_root_proof.is_some() {
            return Err(CryptoError::InvalidInput);
        }
    } else {
        verify_root_transition(
            record,
            &previous.root,
            previous.root.generation,
            parent_digest,
        )?;
    }
    verify_vault_transition(
        &next.vault,
        &previous.vault,
        previous.vault.revision,
        next.root != previous.root,
    )?;
    let newly_revoked: BTreeSet<_> = previous
        .devices
        .keys()
        .filter(|id| !next.devices.contains_key(*id))
        .cloned()
        .collect();
    for (id, revoked) in &previous.revoked_devices {
        if next.revoked_devices.get(id) != Some(revoked) {
            return Err(CryptoError::Unauthorized);
        }
    }
    if next.revoked_devices.len() != previous.revoked_devices.len() + newly_revoked.len() {
        return Err(CryptoError::Unauthorized);
    }
    for id in &newly_revoked {
        if next.revoked_devices.get(id) != Some(&previous.revocation_record(id)?) {
            return Err(CryptoError::Unauthorized);
        }
    }
    let mut new_enrollments = BTreeSet::new();
    for (id, device) in &next.devices {
        if let Some(old) = previous.devices.get(id) {
            if device.public_keys != old.public_keys {
                return Err(CryptoError::Unauthorized);
            }
            if old.role == DeviceRole::Device && device.role == DeviceRole::Admin {
                new_enrollments.insert(id.clone());
            }
        } else {
            new_enrollments.insert(id.clone());
        }
    }
    record.verify_enrollments(new_enrollments, parent_digest)?;
    verify_workspaces(next, previous, &newly_revoked, owners)
}

fn verify_root_transition(
    record: &SignedPolicy,
    previous: &RootPolicyRecord,
    highest_generation: u64,
    parent: PolicyDigest,
) -> Result<()> {
    let next = &record.policy.root;
    if Some(next.generation) != highest_generation.checked_add(1)
        || next.sign_pub == previous.sign_pub
        || next.recipient_pub == previous.recipient_pub
    {
        return Err(CryptoError::Unauthorized);
    }
    record.verify_root_proof(parent)
}

fn verify_vault_transition(
    next: &VaultPolicyRecord,
    previous: &VaultPolicyRecord,
    highest_revision: u64,
    root_changed: bool,
) -> Result<()> {
    if next == previous && !root_changed && next.revision == highest_revision {
        return Ok(());
    }
    if Some(next.revision) != highest_revision.checked_add(1) || next.digest == previous.digest {
        return Err(CryptoError::Unauthorized);
    }
    Ok(())
}

fn verify_workspaces(
    next: &AdminPolicy,
    previous: &AdminPolicy,
    newly_revoked: &BTreeSet<DeviceId>,
    owners: &BTreeMap<DeviceId, Vec<u8>>,
) -> Result<()> {
    if previous
        .workspaces
        .keys()
        .any(|id| !next.workspaces.contains_key(id))
    {
        return Err(CryptoError::Unauthorized);
    }
    for (id, workspace) in &next.workspaces {
        let Some(old) = previous.workspaces.get(id) else {
            if workspace.epoch != 1
                || workspace.acceptance_cutoff.is_some()
                || !workspace
                    .members
                    .iter()
                    .any(|(id, role)| *role == WorkspaceRole::Owner && owners.contains_key(id))
            {
                return Err(CryptoError::Unauthorized);
            }
            continue;
        };
        if workspace == old {
            continue;
        }
        let lost_read = old.members.iter().any(|(id, role)| {
            role.allows(WorkspaceCapability::Read)
                && !workspace
                    .members
                    .get(id)
                    .is_some_and(|next_role| next_role.allows(WorkspaceCapability::Read))
        });
        let mut retained = old.members.clone();
        retained.retain(|id, _| !newly_revoked.contains(id));
        let emergency_freeze = retained.len() != old.members.len()
            && workspace.members == retained
            && workspace.frozen;
        if !emergency_freeze
            && !old.members.iter().any(|(id, role)| {
                *role == WorkspaceRole::Owner
                    && !newly_revoked.contains(id)
                    && owners.contains_key(id)
            })
        {
            return Err(CryptoError::Unauthorized);
        }
        if workspace.epoch == old.epoch {
            if lost_read
                || retained.len() != old.members.len()
                || workspace.frozen != old.frozen
                || workspace.key_commitment != old.key_commitment
                || workspace.acceptance_cutoff != old.acceptance_cutoff
            {
                return Err(CryptoError::Unauthorized);
            }
        } else if Some(workspace.epoch) != old.epoch.checked_add(1)
            || (!workspace.frozen && workspace.key_commitment == old.key_commitment)
            || workspace.acceptance_cutoff != Some(next.seq)
        {
            return Err(CryptoError::Unauthorized);
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyAnchor {
    pub trust_domain_id: String,
    pub genesis_digest: PolicyDigest,
}

impl PolicyAnchor {
    pub fn new(
        trust_domain_id: impl Into<String>,
        independently_checked_genesis: PolicyDigest,
    ) -> Self {
        Self {
            trust_domain_id: trust_domain_id.into(),
            genesis_digest: independently_checked_genesis,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyHighWatermark {
    pub anchor: PolicyAnchor,
    pub seq: u64,
    pub head_digest: PolicyDigest,
    pub state_digest: PolicyDigest,
    pub frozen: bool,
}

pub trait TrustedPolicyHighWatermark: Send + Sync {
    fn read(&self, anchor: &PolicyAnchor) -> Result<Option<PolicyHighWatermark>>;
    fn compare_and_set(
        &self,
        anchor: &PolicyAnchor,
        expected: Option<&PolicyHighWatermark>,
        next: &PolicyHighWatermark,
    ) -> Result<()>;
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct PolicyState {
    anchor: PolicyAnchor,
    records: BTreeMap<PolicyDigest, SignedPolicy>,
    head: PolicyDigest,
    tips: BTreeSet<PolicyDigest>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Admission {
    Duplicate,
    Updated,
    StaleEvidence,
}

impl PolicyState {
    fn from_genesis(anchor: PolicyAnchor, genesis: SignedPolicy) -> Result<Self> {
        genesis.verify_genesis()?;
        let digest = genesis.digest()?;
        if anchor.trust_domain_id != genesis.policy.trust_domain_id
            || anchor.genesis_digest != digest
        {
            return Err(CryptoError::Authentication);
        }
        Ok(Self {
            anchor,
            records: BTreeMap::from([(digest, genesis)]),
            head: digest,
            tips: BTreeSet::from([digest]),
        })
    }

    fn frozen(&self) -> bool {
        self.tips.len() > 1
    }

    fn record(&self, digest: &PolicyDigest) -> Result<&SignedPolicy> {
        self.records.get(digest).ok_or(CryptoError::Conflict)
    }

    fn policy(&self, digest: &PolicyDigest) -> Result<&AdminPolicy> {
        Ok(&self.record(digest)?.policy)
    }

    fn high_watermark(&self, bytes: &[u8]) -> Result<PolicyHighWatermark> {
        Ok(PolicyHighWatermark {
            anchor: self.anchor.clone(),
            seq: self.policy(&self.head)?.seq,
            head_digest: self.head,
            state_digest: cbor::domain_hash(STATE_DOMAIN, bytes),
            frozen: self.frozen(),
        })
    }

    fn ancestor_of(&self, ancestor: &PolicyDigest, mut child: PolicyDigest) -> bool {
        loop {
            if ancestor == &child {
                return true;
            }
            let Some(parent) = self
                .records
                .get(&child)
                .and_then(|record| record.policy.prev_digest)
            else {
                return false;
            };
            child = parent;
        }
    }

    fn common_ancestor(&self, tips: &BTreeSet<PolicyDigest>) -> Result<PolicyDigest> {
        let mut candidate = *tips.first().ok_or(CryptoError::InvalidInput)?;
        loop {
            if tips.iter().all(|tip| self.ancestor_of(&candidate, *tip)) {
                return Ok(candidate);
            }
            candidate = self
                .policy(&candidate)?
                .prev_digest
                .ok_or(CryptoError::Conflict)?;
        }
    }

    fn lineage(
        &self,
        heads: impl IntoIterator<Item = PolicyDigest>,
    ) -> Result<BTreeSet<PolicyDigest>> {
        let mut lineage = BTreeSet::new();
        let mut remaining: Vec<_> = heads.into_iter().collect();
        while let Some(digest) = remaining.pop() {
            if lineage.insert(digest) {
                let record = self.record(&digest)?;
                remaining.extend(record.policy.prev_digest);
                if let Some(resolution) = &record.resolution {
                    remaining.extend(resolution.covered_heads.iter().copied());
                }
            }
        }
        Ok(lineage)
    }

    fn verify_fresh_keys(
        &self,
        record: &SignedPolicy,
        baseline: &AdminPolicy,
        root_changed: bool,
        lineage: &BTreeSet<PolicyDigest>,
    ) -> Result<()> {
        let mut fresh_keys = BTreeSet::new();
        if root_changed {
            fresh_keys.extend([
                record.policy.root.sign_pub,
                record.policy.root.recipient_pub,
            ]);
        }
        for (id, device) in &record.policy.devices {
            if !baseline.devices.contains_key(id) {
                fresh_keys.extend([
                    device.public_keys.sign_pub,
                    device.public_keys.recipient_pub,
                ]);
            }
        }
        if fresh_keys.is_empty() {
            return Ok(());
        }
        for digest in lineage {
            let policy = self.policy(digest)?;
            if fresh_keys.contains(&policy.root.sign_pub)
                || fresh_keys.contains(&policy.root.recipient_pub)
                || !fresh_keys.is_disjoint(&policy.recovery_signers.signers)
                || policy
                    .devices
                    .values()
                    .chain(policy.revoked_devices.values().map(|item| &item.device))
                    .any(|device| {
                        fresh_keys.contains(&device.public_keys.sign_pub)
                            || fresh_keys.contains(&device.public_keys.recipient_pub)
                    })
            {
                return Err(CryptoError::Unauthorized);
            }
        }
        Ok(())
    }

    fn verify_fresh_workspace_keys(
        &self,
        record: &SignedPolicy,
        baseline: &AdminPolicy,
        lineage: &BTreeSet<PolicyDigest>,
    ) -> Result<()> {
        for (id, workspace) in &record.policy.workspaces {
            if workspace.frozen
                || baseline
                    .workspaces
                    .get(id)
                    .is_some_and(|old| old.epoch == workspace.epoch)
            {
                continue;
            }
            for digest in lineage {
                if self
                    .policy(digest)?
                    .workspaces
                    .values()
                    .any(|past| past.key_commitment == workspace.key_commitment)
                {
                    return Err(CryptoError::Unauthorized);
                }
            }
        }
        Ok(())
    }

    fn verify_recovery(
        &self,
        record: &SignedPolicy,
        trusted_signers: &BTreeSet<[u8; 32]>,
    ) -> Result<BTreeSet<PolicyDigest>> {
        let PolicyApproval::Recovery { signatures } = &record.approval else {
            return Err(CryptoError::InvalidInput);
        };
        let resolution = record
            .resolution
            .as_ref()
            .ok_or(CryptoError::InvalidInput)?;
        let next = &record.policy;
        next.validate()?;
        if next.trust_domain_id != self.anchor.trust_domain_id
            || next.prev_digest != Some(resolution.ancestor)
            || !valid_name(&resolution.disposition)
            || resolution.ancestor != self.common_ancestor(&resolution.covered_heads)?
        {
            return Err(CryptoError::InvalidInput);
        }
        let ancestor = self.policy(&resolution.ancestor)?;
        if ancestor.recovery_signers.threshold == 0
            || signatures.len() < usize::from(ancestor.recovery_signers.threshold)
            || !next
                .recovery_signers
                .signers
                .is_subset(&ancestor.recovery_signers.signers)
            || !next.recovery_signers.signers.is_subset(trusted_signers)
            || (next.recovery_signers.threshold != 0
                && next.recovery_signers.threshold < ancestor.recovery_signers.threshold)
        {
            return Err(CryptoError::Unauthorized);
        }
        let payload = record.signature_payload()?;
        for (signer, signature) in signatures {
            if !ancestor.recovery_signers.signers.contains(signer)
                || !trusted_signers.contains(signer)
            {
                return Err(CryptoError::Unauthorized);
            }
            verify_signature(signer, &payload, signature)?;
        }
        let covered = self.lineage(resolution.covered_heads.iter().copied())?;
        if resolution.covered_heads.iter().any(|tip| {
            resolution
                .covered_heads
                .iter()
                .any(|other| tip != other && self.ancestor_of(tip, *other))
        }) {
            return Err(CryptoError::InvalidInput);
        }
        let branches = resolution
            .covered_heads
            .iter()
            .map(|tip| self.policy(tip))
            .collect::<Result<Vec<_>>>()?;
        if !branches.iter().all(|branch| next.seq > branch.seq)
            || Some(next.generation)
                != branches
                    .iter()
                    .map(|branch| branch.generation)
                    .max()
                    .and_then(|generation| generation.checked_add(1))
        {
            return Err(CryptoError::Unauthorized);
        }
        let root_changed = branches.iter().any(|branch| branch.root != next.root);
        if root_changed {
            let max_generation = branches
                .iter()
                .map(|branch| branch.root.generation)
                .max()
                .ok_or(CryptoError::InvalidInput)?;
            verify_root_transition(record, &ancestor.root, max_generation, resolution.ancestor)?;
        } else if record.new_root_proof.is_some() {
            return Err(CryptoError::InvalidInput);
        }
        let vault_base = branches
            .iter()
            .map(|branch| &branch.vault)
            .max_by_key(|vault| vault.revision)
            .ok_or(CryptoError::InvalidInput)?;
        let vault_changed = branches.iter().any(|branch| branch.vault != next.vault);
        if vault_changed
            && branches
                .iter()
                .any(|branch| branch.vault.digest == next.vault.digest)
        {
            return Err(CryptoError::Unauthorized);
        }
        verify_vault_transition(
            &next.vault,
            vault_base,
            vault_base.revision,
            root_changed || vault_changed,
        )?;
        for branch in &branches {
            if signatures.len() < usize::from(branch.recovery_signers.threshold)
                || (next.recovery_signers.threshold != 0
                    && next.recovery_signers.threshold < branch.recovery_signers.threshold)
                || !next
                    .recovery_signers
                    .signers
                    .is_subset(&branch.recovery_signers.signers)
                || signatures
                    .keys()
                    .any(|signer| !branch.recovery_signers.signers.contains(signer))
            {
                return Err(CryptoError::Unauthorized);
            }
        }
        let mut retirements: BTreeMap<DeviceId, Vec<RevokedDeviceRecord>> = BTreeMap::new();
        for branch in std::iter::once(ancestor).chain(branches.iter().copied()) {
            for (id, revoked) in &branch.revoked_devices {
                if next.devices.contains_key(id) {
                    return Err(CryptoError::Unauthorized);
                }
                retirements
                    .entry(id.clone())
                    .or_default()
                    .push(revoked.clone());
            }
            for id in branch.devices.keys() {
                if !next.devices.contains_key(id) {
                    retirements
                        .entry(id.clone())
                        .or_default()
                        .push(branch.revocation_record(id)?);
                }
            }
        }
        if next.revoked_devices.len() != retirements.len()
            || next.revoked_devices.iter().any(|(id, record)| {
                !retirements
                    .get(id)
                    .is_some_and(|evidence| evidence.contains(record))
            })
        {
            return Err(CryptoError::Unauthorized);
        }
        let mut enrollments = BTreeSet::new();
        for (id, device) in &next.devices {
            if let Some(baseline) = ancestor.devices.get(id) {
                if baseline.public_keys != device.public_keys
                    || !branches
                        .iter()
                        .all(|branch| branch.devices.contains_key(id))
                    || (device.role == DeviceRole::Admin
                        && (baseline.role != DeviceRole::Admin
                            || !branches.iter().all(|branch| {
                                branch
                                    .devices
                                    .get(id)
                                    .is_some_and(|record| record.role == DeviceRole::Admin)
                            })))
                {
                    return Err(CryptoError::Unauthorized);
                }
            } else {
                enrollments.insert(id.clone());
            }
        }
        for (id, grants) in &next.remote_grants {
            if !std::iter::once(ancestor)
                .chain(branches.iter().copied())
                .all(|branch| {
                    branch
                        .remote_grants
                        .get(id)
                        .is_some_and(|previous| grants.is_subset(previous))
                })
            {
                return Err(CryptoError::Unauthorized);
            }
        }
        verify_recovered_workspaces(next, ancestor, &branches)?;
        record.verify_enrollments(enrollments, resolution.ancestor)?;
        self.verify_fresh_keys(record, ancestor, root_changed, &covered)?;
        self.verify_fresh_workspace_keys(record, ancestor, &covered)?;
        Ok(covered)
    }

    fn admit(
        &mut self,
        record: SignedPolicy,
        trusted_recovery_signers: &BTreeSet<[u8; 32]>,
    ) -> Result<Admission> {
        let digest = record.digest()?;
        let known = self.records.contains_key(&digest);
        if self.records.get(&digest) == Some(&record) {
            return if self.tips.contains(&digest) || self.head == digest && self.frozen() {
                Ok(Admission::Duplicate)
            } else {
                Err(CryptoError::Rollback)
            };
        }
        match &record.approval {
            PolicyApproval::Ordinary { .. } => {
                let parent = record.policy.prev_digest.ok_or(CryptoError::InvalidInput)?;
                let previous = self.policy(&parent)?;
                verify_ordinary(&record, parent, previous)?;
                let lineage = self.lineage([parent])?;
                self.verify_fresh_keys(
                    &record,
                    previous,
                    record.policy.root != previous.root,
                    &lineage,
                )?;
                self.verify_fresh_workspace_keys(&record, previous, &lineage)?;
                if known {
                    return if self.tips.contains(&digest) {
                        Ok(Admission::Duplicate)
                    } else {
                        Err(CryptoError::Rollback)
                    };
                }
                if previous.generation < self.policy(&self.head)?.generation
                    && !self.tips.iter().any(|tip| {
                        self.policy(tip)
                            .is_ok_and(|policy| policy.generation == previous.generation)
                            && self.ancestor_of(&parent, *tip)
                    })
                {
                    self.records.insert(digest, record);
                    return Ok(Admission::StaleEvidence);
                }
                self.tips.remove(&parent);
            }
            PolicyApproval::Recovery { .. } => {
                let covered = self.verify_recovery(&record, trusted_recovery_signers)?;
                if known {
                    return if self.tips.contains(&digest) {
                        Ok(Admission::Duplicate)
                    } else {
                        Err(CryptoError::Rollback)
                    };
                }
                self.tips.retain(|tip| !covered.contains(tip));
            }
            PolicyApproval::Genesis { .. } => return Err(CryptoError::Rollback),
        }
        self.tips.insert(digest);
        if !self.frozen() {
            self.head = digest;
        }
        self.records.insert(digest, record);
        Ok(Admission::Updated)
    }
}

fn verify_recovered_workspaces(
    next: &AdminPolicy,
    ancestor: &AdminPolicy,
    branches: &[&AdminPolicy],
) -> Result<()> {
    let states = || std::iter::once(ancestor).chain(branches.iter().copied());
    let ids: BTreeSet<_> = states().flat_map(|state| state.workspaces.keys()).collect();
    if !next.workspaces.keys().eq(ids) {
        return Err(CryptoError::Unauthorized);
    }
    for (id, workspace) in &next.workspaces {
        let highest_epoch = states()
            .filter_map(|state| state.workspaces.get(id))
            .map(|old| old.epoch)
            .max();
        if Some(workspace.epoch) != highest_epoch.and_then(|epoch| epoch.checked_add(1))
            || workspace.acceptance_cutoff != Some(next.seq)
        {
            return Err(CryptoError::Unauthorized);
        }
        for (device, role) in &workspace.members {
            if !states().all(|state| {
                state
                    .workspaces
                    .get(id)
                    .and_then(|old| old.members.get(device))
                    .is_some_and(|previous| role.no_broader_than(*previous))
            }) {
                return Err(CryptoError::Unauthorized);
            }
        }
    }
    Ok(())
}

struct PolicyFiles {
    state: PathBuf,
    pending: PathBuf,
    lock: PathBuf,
}

impl PolicyFiles {
    fn new(state: &Path) -> Result<Self> {
        let name = state.file_name().ok_or(CryptoError::InvalidInput)?;
        let sibling = |suffix: &str| {
            let mut sibling = name.to_os_string();
            sibling.push(suffix);
            state.with_file_name(sibling)
        };
        Ok(Self {
            state: state.to_owned(),
            pending: sibling(".pending"),
            lock: sibling(".lock"),
        })
    }

    fn lock(&self) -> Result<File> {
        let file = private_file_options()
            .read(true)
            .create(true)
            .open(&self.lock)
            .map_err(|_| CryptoError::Storage)?;
        file.lock().map_err(|_| CryptoError::Storage)?;
        Ok(file)
    }

    fn stage(&self, bytes: &[u8]) -> Result<()> {
        remove_if_present(&self.pending)?;
        let mut file = private_file_options()
            .create_new(true)
            .open(&self.pending)
            .map_err(|_| CryptoError::Storage)?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|_| CryptoError::Storage)?;
        #[cfg(unix)]
        sync_parent(&self.pending)?;
        Ok(())
    }

    fn commit(&self) -> Result<()> {
        durable_rename(&self.pending, &self.state)?;
        #[cfg(unix)]
        sync_parent(&self.state)?;
        Ok(())
    }

    fn load(&self, expected: &PolicyHighWatermark) -> Result<PolicyState> {
        let committed = match read_state(&self.state, expected) {
            Ok(state) => return Ok(state),
            Err(error) => error,
        };
        match read_state(&self.pending, expected) {
            Ok(state) => {
                self.commit()?;
                Ok(state)
            }
            Err(_) => Err(committed),
        }
    }
}

fn private_file_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(CryptoError::Storage),
    }
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> Result<()> {
    let parent = path
        .parent()
        .filter(|directory| !directory.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| CryptoError::Storage)
}

#[cfg(not(windows))]
fn durable_rename(source: &Path, destination: &Path) -> Result<()> {
    fs::rename(source, destination).map_err(|_| CryptoError::Storage)
}

#[cfg(windows)]
fn durable_rename(source: &Path, destination: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    let wide = |path: &Path| -> Result<Vec<u16>> {
        let mut result: Vec<u16> = path.as_os_str().encode_wide().collect();
        if result.contains(&0) {
            return Err(CryptoError::InvalidInput);
        }
        result.push(0);
        Ok(result)
    };
    let source = wide(source)?;
    let destination = wide(destination)?;
    if unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(CryptoError::Storage);
    }
    Ok(())
}

fn read_committed_bytes(path: &Path, expected: &PolicyHighWatermark) -> Result<Vec<u8>> {
    let file = File::open(path).map_err(|_| CryptoError::Locked)?;
    let mut bytes = Vec::new();
    file.take(MAX_STATE_SIZE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| CryptoError::Locked)?;
    if bytes.len() as u64 > MAX_STATE_SIZE {
        return Err(CryptoError::Locked);
    }
    if cbor::domain_hash(STATE_DOMAIN, &bytes) != expected.state_digest {
        return Err(CryptoError::Rollback);
    }
    Ok(bytes)
}

fn read_state(path: &Path, expected: &PolicyHighWatermark) -> Result<PolicyState> {
    let bytes = read_committed_bytes(path, expected)?;
    let state: PolicyState = cbor::from_slice_exact(&bytes).map_err(|_| CryptoError::Locked)?;
    if state
        .high_watermark(&bytes)
        .map_err(|_| CryptoError::Locked)?
        != *expected
        || state.tips.is_empty()
        || (!state.frozen() && state.tips.first() != Some(&state.head))
        || !state.tips.iter().all(|tip| state.records.contains_key(tip))
    {
        return Err(CryptoError::Locked);
    }
    let genesis = state
        .record(&expected.anchor.genesis_digest)
        .map_err(|_| CryptoError::Locked)?;
    if genesis.digest()? != expected.anchor.genesis_digest
        || genesis.policy.trust_domain_id != expected.anchor.trust_domain_id
    {
        return Err(CryptoError::Locked);
    }
    genesis.verify_genesis().map_err(|_| CryptoError::Locked)?;
    Ok(state)
}

pub struct PolicyStore {
    files: PolicyFiles,
    backend: Arc<dyn TrustedPolicyHighWatermark>,
    state: PolicyState,
    watermark: PolicyHighWatermark,
    blocked: bool,
    #[cfg(test)]
    fixture_directory: Option<tempfile::TempDir>,
}

impl PolicyStore {
    pub fn initialize(
        path: impl AsRef<Path>,
        anchor: PolicyAnchor,
        genesis: SignedPolicy,
        backend: Arc<dyn TrustedPolicyHighWatermark>,
    ) -> Result<Self> {
        Self::initialize_state(
            path.as_ref(),
            PolicyState::from_genesis(anchor, genesis)?,
            backend,
        )
    }

    pub fn initialize_from_path(
        path: impl AsRef<Path>,
        anchor: PolicyAnchor,
        genesis: SignedPolicy,
        verified_path: impl IntoIterator<Item = SignedPolicy>,
        independently_checked_head: PolicyDigest,
        trusted_recovery_signers: &BTreeSet<[u8; 32]>,
        backend: Arc<dyn TrustedPolicyHighWatermark>,
    ) -> Result<Self> {
        let mut state = PolicyState::from_genesis(anchor, genesis)?;
        for record in verified_path {
            state.admit(record, trusted_recovery_signers)?;
        }
        if state.frozen() || state.head != independently_checked_head {
            return Err(CryptoError::Authentication);
        }
        Self::initialize_state(path.as_ref(), state, backend)
    }

    fn initialize_state(
        path: &Path,
        state: PolicyState,
        backend: Arc<dyn TrustedPolicyHighWatermark>,
    ) -> Result<Self> {
        let files = PolicyFiles::new(path)?;
        let _lock = files.lock()?;
        if files.state.try_exists().map_err(|_| CryptoError::Locked)?
            || files
                .pending
                .try_exists()
                .map_err(|_| CryptoError::Locked)?
            || backend
                .read(&state.anchor)
                .map_err(|_| CryptoError::Locked)?
                .is_some()
        {
            return Err(CryptoError::Locked);
        }
        let bytes = state_bytes(&state)?;
        let watermark = state.high_watermark(&bytes)?;
        files.stage(&bytes)?;
        backend.compare_and_set(&state.anchor, None, &watermark)?;
        files.commit()?;
        Ok(Self::loaded(files, backend, state, watermark))
    }

    pub fn open(
        path: impl AsRef<Path>,
        anchor: PolicyAnchor,
        backend: Arc<dyn TrustedPolicyHighWatermark>,
    ) -> Result<Self> {
        let files = PolicyFiles::new(path.as_ref())?;
        let _lock = files.lock().map_err(|_| CryptoError::Locked)?;
        let watermark = backend
            .read(&anchor)
            .map_err(|_| CryptoError::Locked)?
            .ok_or(CryptoError::Locked)?;
        if watermark.anchor != anchor {
            return Err(CryptoError::Locked);
        }
        let state = files.load(&watermark)?;
        Ok(Self::loaded(files, backend, state, watermark))
    }

    fn loaded(
        files: PolicyFiles,
        backend: Arc<dyn TrustedPolicyHighWatermark>,
        state: PolicyState,
        watermark: PolicyHighWatermark,
    ) -> Self {
        Self {
            files,
            backend,
            state,
            watermark,
            blocked: false,
            #[cfg(test)]
            fixture_directory: None,
        }
    }

    fn check_anchor(&self) -> Result<()> {
        if self.blocked {
            return Err(CryptoError::Locked);
        }
        let observed = self
            .backend
            .read(&self.state.anchor)
            .map_err(|_| CryptoError::Locked)?
            .ok_or(CryptoError::Locked)?;
        if observed != self.watermark {
            return Err(CryptoError::Rollback);
        }
        read_committed_bytes(&self.files.state, &observed)?;
        Ok(())
    }

    pub fn current(&self) -> Result<&AdminPolicy> {
        self.check_anchor()?;
        if self.state.frozen() {
            return Err(CryptoError::FrozenForFork);
        }
        self.state.policy(&self.state.head)
    }

    pub fn head_digest(&self) -> Result<PolicyDigest> {
        self.current()?;
        Ok(self.state.head)
    }

    pub fn evidence(&self, digest: &PolicyDigest) -> Result<&SignedPolicy> {
        self.check_anchor()?;
        self.state.record(digest)
    }

    pub fn high_watermark(&self) -> Result<&PolicyHighWatermark> {
        self.check_anchor()?;
        Ok(&self.watermark)
    }

    pub fn fork_evidence(&self) -> Result<Option<RecoveryResolution>> {
        self.check_anchor()?;
        if !self.state.frozen() {
            return Ok(None);
        }
        Ok(Some(RecoveryResolution {
            ancestor: self.state.common_ancestor(&self.state.tips)?,
            covered_heads: self.state.tips.clone(),
            disposition: String::new(),
        }))
    }

    pub fn admit(
        &mut self,
        record: SignedPolicy,
        trusted_recovery_signers: &BTreeSet<[u8; 32]>,
    ) -> Result<PolicyDigest> {
        let _lock = self.files.lock()?;
        self.check_anchor()?;
        let mut next = self.state.clone();
        let admission = next.admit(record, trusted_recovery_signers)?;
        if admission == Admission::StaleEvidence {
            return Err(CryptoError::Rollback);
        }
        if admission != Admission::Duplicate
            && let Err(error) = self.persist(next)
        {
            self.blocked = true;
            return Err(error);
        }
        if self.state.frozen() {
            return Err(CryptoError::FrozenForFork);
        }
        Ok(self.state.head)
    }

    pub fn admit_recovery_with_evidence(
        &mut self,
        recovery: SignedPolicy,
        predecessor_records: impl IntoIterator<Item = SignedPolicy>,
        trusted_recovery_signers: &BTreeSet<[u8; 32]>,
    ) -> Result<PolicyDigest> {
        if !matches!(recovery.approval, PolicyApproval::Recovery { .. }) {
            return Err(CryptoError::InvalidInput);
        }
        let _lock = self.files.lock()?;
        self.check_anchor()?;
        let mut next = self.state.clone();
        let expected_ancestry = recovery
            .resolution
            .as_ref()
            .ok_or(CryptoError::InvalidInput)?
            .covered_heads
            .clone();
        let mut new_predecessors = BTreeSet::new();
        for candidate in predecessor_records {
            let digest = candidate.digest()?;
            if !next.records.contains_key(&digest) {
                next.admit(candidate, trusted_recovery_signers)?;
                new_predecessors.insert(digest);
            }
        }
        if !new_predecessors.is_subset(&next.lineage(expected_ancestry)?) {
            return Err(CryptoError::Unauthorized);
        }
        if next.admit(recovery, trusted_recovery_signers)? != Admission::Duplicate
            && let Err(error) = self.persist(next)
        {
            self.blocked = true;
            return Err(error);
        }
        if self.state.frozen() {
            return Err(CryptoError::FrozenForFork);
        }
        Ok(self.state.head)
    }

    fn persist(&mut self, next: PolicyState) -> Result<()> {
        let bytes = cbor::to_vec(&next)?;
        let watermark = next.high_watermark(&bytes)?;
        let staged = if bytes.len() as u64 <= MAX_STATE_SIZE {
            self.files.stage(&bytes)
        } else {
            Err(CryptoError::Storage)
        };
        if staged.is_err() && next.frozen() && !self.state.frozen() {
            let _ = self
                .backend
                .compare_and_set(&next.anchor, Some(&self.watermark), &watermark);
        }
        staged?;
        self.backend
            .compare_and_set(&next.anchor, Some(&self.watermark), &watermark)?;
        self.files.commit()?;
        self.state = next;
        self.watermark = watermark;
        Ok(())
    }

    pub fn authorize_device(&self, id: &DeviceId) -> Result<&DevicePolicyRecord> {
        self.current()?
            .devices
            .get(id)
            .ok_or(CryptoError::Unauthorized)
    }

    pub fn authorize_admin_unlock<'a>(
        &'a self,
        identity: &'a DeviceIdentity,
    ) -> Result<AdminUnlockAuthorization<'a>> {
        let id = identity.id();
        let policy = self.current()?;
        if !policy.devices.get(id).is_some_and(|device| {
            device.role == DeviceRole::Admin && &device.public_keys == identity.public_keys()
        }) {
            return Err(CryptoError::Unauthorized);
        }
        Ok(AdminUnlockAuthorization::new(
            &policy.trust_domain_id,
            policy.root.generation,
            policy.vault.revision,
            policy.vault.digest,
            policy.root.sign_pub,
            policy.root.recipient_pub,
            id,
        )
        .bind_policy(self, self.state.head))
    }

    pub(crate) fn check_admin_unlock_head(
        &self,
        expected_head: &PolicyDigest,
        id: &DeviceId,
    ) -> Result<()> {
        let current = self.current().map_err(|_| CryptoError::Locked)?;
        if &self.state.head != expected_head
            || !current
                .devices
                .get(id)
                .is_some_and(|device| device.role == DeviceRole::Admin)
        {
            return Err(CryptoError::Locked);
        }
        Ok(())
    }

    pub fn authorize_remote(
        &self,
        id: &DeviceId,
        capability: RemoteCapability,
    ) -> Result<&DevicePolicyRecord> {
        let policy = self.current()?;
        if !policy
            .remote_grants
            .get(id)
            .is_some_and(|grants| grants.contains(&capability))
        {
            return Err(CryptoError::Unauthorized);
        }
        policy.devices.get(id).ok_or(CryptoError::Unauthorized)
    }

    pub fn authorize_workspace(
        &self,
        workspace_id: &str,
        epoch: u64,
        id: &DeviceId,
        capability: WorkspaceCapability,
    ) -> Result<&DevicePolicyRecord> {
        authorize_workspace(self.current()?, workspace_id, epoch, id, capability)
    }

    pub fn authorize_workspace_at(
        &self,
        policy_head: &PolicyDigest,
        workspace_id: &str,
        epoch: u64,
        id: &DeviceId,
        capability: WorkspaceCapability,
    ) -> Result<&DevicePolicyRecord> {
        let current = self.current()?;
        let device = authorize_workspace(current, workspace_id, epoch, id, capability)?;
        if !self.state.ancestor_of(policy_head, self.state.head) {
            return Err(CryptoError::Unauthorized);
        }
        let historical = self.state.policy(policy_head)?;
        if current.generation != historical.generation
            || current
                .workspaces
                .get(workspace_id)
                .map(|workspace| workspace.key_commitment)
                != historical
                    .workspaces
                    .get(workspace_id)
                    .map(|workspace| workspace.key_commitment)
        {
            return Err(CryptoError::Unauthorized);
        }
        authorize_workspace(historical, workspace_id, epoch, id, capability)?;
        Ok(device)
    }
}

fn state_bytes(state: &PolicyState) -> Result<Vec<u8>> {
    let bytes = cbor::to_vec(state)?;
    if bytes.len() as u64 > MAX_STATE_SIZE {
        return Err(CryptoError::Storage);
    }
    Ok(bytes)
}

fn authorize_workspace<'a>(
    policy: &'a AdminPolicy,
    workspace_id: &str,
    epoch: u64,
    id: &DeviceId,
    capability: WorkspaceCapability,
) -> Result<&'a DevicePolicyRecord> {
    let workspace = policy
        .workspaces
        .get(workspace_id)
        .ok_or(CryptoError::Unauthorized)?;
    if workspace.frozen
        || workspace.epoch != epoch
        || !workspace
            .members
            .get(id)
            .is_some_and(|role| role.allows(capability))
    {
        return Err(CryptoError::Unauthorized);
    }
    policy.devices.get(id).ok_or(CryptoError::Unauthorized)
}

#[cfg(test)]
const TEST_TRUST_DOMAIN: &str = "fictional-trust-domain";

#[cfg(test)]
#[derive(Default)]
struct TestWatermark(std::sync::Mutex<Option<PolicyHighWatermark>>);

#[cfg(test)]
impl TrustedPolicyHighWatermark for TestWatermark {
    fn read(&self, anchor: &PolicyAnchor) -> Result<Option<PolicyHighWatermark>> {
        let state = self.0.lock().map_err(|_| CryptoError::Storage)?;
        Ok(state
            .as_ref()
            .filter(|state| &state.anchor == anchor)
            .cloned())
    }

    fn compare_and_set(
        &self,
        anchor: &PolicyAnchor,
        expected: Option<&PolicyHighWatermark>,
        next: &PolicyHighWatermark,
    ) -> Result<()> {
        let mut state = self.0.lock().map_err(|_| CryptoError::Storage)?;
        if state.as_ref() != expected || &next.anchor != anchor {
            return Err(CryptoError::Rollback);
        }
        *state = Some(next.clone());
        Ok(())
    }
}

#[cfg(test)]
fn test_genesis(
    devices: &[(&DeviceIdentity, WorkspaceRole)],
    workspace_id: &str,
    epoch: u64,
    key_commitment: PolicyDigest,
    root: &AdminRoot,
    recovery_signers: RecoveryConfiguration,
) -> SignedPolicy {
    let mut policy = AdminPolicy::genesis(
        TEST_TRUST_DOMAIN,
        root,
        VaultPolicyRecord {
            revision: 1,
            digest: [7; 32],
        },
    );
    policy.recovery_signers = recovery_signers;
    let mut workspace = WorkspacePolicyRecord {
        epoch,
        key_commitment,
        acceptance_cutoff: None,
        frozen: false,
        members: BTreeMap::new(),
    };
    let mut enrollments = BTreeMap::new();
    for (index, (identity, workspace_role)) in devices.iter().enumerate() {
        let role = if index == 0 {
            DeviceRole::Admin
        } else {
            DeviceRole::Device
        };
        policy.devices.insert(
            identity.id().clone(),
            DevicePolicyRecord::new(identity, role),
        );
        workspace
            .members
            .insert(identity.id().clone(), *workspace_role);
        enrollments.insert(
            identity.id().clone(),
            EnrollmentProof::issue(&policy.trust_domain_id, NULL_DIGEST, identity, role).unwrap(),
        );
    }
    policy.workspaces.insert(workspace_id.to_owned(), workspace);
    SignedPolicy::sign_genesis(policy, enrollments, root).unwrap()
}

#[cfg(test)]
pub(crate) fn test_store_with_root(
    devices: &[(&DeviceIdentity, WorkspaceRole)],
    workspace_id: &str,
    epoch: u64,
    key_commitment: PolicyDigest,
) -> (PolicyStore, AdminRoot) {
    let root = AdminRoot::from_entropy(&[17; 32]).unwrap();
    let genesis = test_genesis(
        devices,
        workspace_id,
        epoch,
        key_commitment,
        &root,
        RecoveryConfiguration::default(),
    );
    let anchor = PolicyAnchor::new(TEST_TRUST_DOMAIN, genesis.digest().unwrap());
    let directory = tempfile::tempdir().unwrap();
    let mut store = PolicyStore::initialize(
        directory.path().join("authority.cbor"),
        anchor,
        genesis,
        Arc::new(TestWatermark::default()),
    )
    .unwrap();
    store.fixture_directory = Some(directory);
    (store, root)
}

#[cfg(test)]
pub(crate) fn test_store(
    devices: &[(&DeviceIdentity, WorkspaceRole)],
    workspace_id: &str,
    epoch: u64,
    key_commitment: PolicyDigest,
) -> PolicyStore {
    test_store_with_root(devices, workspace_id, epoch, key_commitment).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    const WORKSPACE: &str = "fictional-workspace";

    struct Fixture {
        directory: tempfile::TempDir,
        backend: Arc<TestWatermark>,
        root: AdminRoot,
        admin: DeviceIdentity,
        owner: DeviceIdentity,
        member: DeviceIdentity,
        reader: DeviceIdentity,
        offline: [SigningKey; 3],
        genesis: SignedPolicy,
        anchor: PolicyAnchor,
    }

    impl Fixture {
        fn new() -> Self {
            let identity = |a, b| DeviceIdentity::from_secret_seeds(&[a; 32], &[b; 32]).unwrap();
            let directory = tempfile::tempdir().unwrap();
            let backend = Arc::new(TestWatermark::default());
            let root = AdminRoot::from_entropy(&[11; 32]).unwrap();
            let admin = identity(13, 16);
            let owner = identity(19, 24);
            let member = identity(21, 29);
            let reader = identity(28, 32);
            let offline = [41, 42, 43].map(|seed| SigningKey::from_bytes(&[seed; 32]));
            let trusted = offline
                .iter()
                .map(|key| key.verifying_key().to_bytes())
                .collect();
            let genesis = test_genesis(
                &[
                    (&admin, WorkspaceRole::BlindVault),
                    (&owner, WorkspaceRole::Owner),
                    (&member, WorkspaceRole::Member),
                    (&reader, WorkspaceRole::Viewer),
                ],
                WORKSPACE,
                1,
                [27; 32],
                &root,
                RecoveryConfiguration {
                    threshold: 2,
                    signers: trusted,
                },
            );
            let anchor = PolicyAnchor::new(TEST_TRUST_DOMAIN, genesis.digest().unwrap());
            Self {
                directory,
                backend,
                root,
                admin,
                owner,
                member,
                reader,
                offline,
                genesis,
                anchor,
            }
        }

        fn path(&self) -> PathBuf {
            self.directory.path().join("policy.cbor")
        }

        fn initialize(&self) -> PolicyStore {
            PolicyStore::initialize(
                self.path(),
                self.anchor.clone(),
                self.genesis.clone(),
                self.backend.clone(),
            )
            .unwrap()
        }

        fn open(&self) -> Result<PolicyStore> {
            PolicyStore::open(self.path(), self.anchor.clone(), self.backend.clone())
        }

        fn trusted(&self) -> &BTreeSet<[u8; 32]> {
            &self.genesis.policy.recovery_signers.signers
        }

        fn ordinary(&self, policy: AdminPolicy, owners: &[&DeviceIdentity]) -> SignedPolicy {
            SignedPolicy::sign_successor(
                policy,
                BTreeMap::new(),
                None,
                &self.root,
                &self.admin,
                owners,
            )
            .unwrap()
        }

        fn remote_branch(&self, device: &DeviceIdentity) -> SignedPolicy {
            let mut next = AdminPolicy::successor(&self.genesis).unwrap();
            next.remote_grants.insert(
                device.id().clone(),
                BTreeSet::from([RemoteCapability::Control]),
            );
            self.ordinary(next, &[])
        }

        fn resolved(
            &self,
            store: &PolicyStore,
            mut facts: RecoveryResolution,
            commitment: u8,
            signers: usize,
        ) -> SignedPolicy {
            let base = &store.evidence(&facts.ancestor).unwrap().policy;
            let mut next = base.clone();
            let branches: Vec<_> = facts
                .covered_heads
                .iter()
                .map(|tip| &store.evidence(tip).unwrap().policy)
                .collect();
            next.seq = branches.iter().map(|branch| branch.seq).max().unwrap() + 1;
            next.generation = branches
                .iter()
                .map(|branch| branch.generation)
                .max()
                .unwrap()
                + 1;
            next.prev_digest = Some(facts.ancestor);
            let workspace = next.workspaces.get_mut(WORKSPACE).unwrap();
            workspace.epoch = branches
                .iter()
                .map(|branch| branch.workspaces[WORKSPACE].epoch)
                .max()
                .unwrap()
                + 1;
            workspace.acceptance_cutoff = Some(next.seq);
            workspace.key_commitment = [commitment; 32];
            facts.disposition = "fictional independent reconciliation".to_owned();
            let mut proposal =
                SignedPolicy::recovery_proposal(next, facts, BTreeMap::new(), None).unwrap();
            let payload = proposal.signature_payload().unwrap();
            for signer in &self.offline[..signers] {
                proposal
                    .add_recovery_signature(
                        signer.verifying_key().to_bytes(),
                        signer.sign(&payload).to_bytes().to_vec(),
                    )
                    .unwrap();
            }
            proposal
        }
    }

    #[test]
    fn verifies_genesis_and_checks_anchor_independently() {
        let fixture = Fixture::new();
        let bytes = fixture.genesis.to_cbor().unwrap();
        assert_eq!(SignedPolicy::from_cbor(&bytes).unwrap(), fixture.genesis);
        assert_eq!(
            SignedPolicy::from_cbor(&[bytes.as_slice(), &[0]].concat()),
            Err(CryptoError::InvalidEncoding)
        );
        let mut forged = fixture.genesis.clone();
        forged
            .enrollments
            .get_mut(fixture.admin.id())
            .unwrap()
            .challenge
            .policy_head = [1; 32];
        assert_eq!(forged.verify_genesis(), Err(CryptoError::Authentication));
        let mut unknown = fixture.genesis.clone();
        unknown.policy.version = 2;
        assert_eq!(unknown.verify_genesis(), Err(CryptoError::Unsupported));
        let mismatched = PolicyAnchor::new(TEST_TRUST_DOMAIN, [2; 32]);
        assert!(matches!(
            PolicyStore::initialize(
                fixture.path(),
                mismatched,
                fixture.genesis.clone(),
                fixture.backend.clone()
            ),
            Err(CryptoError::Authentication)
        ));
        let store = fixture.initialize();
        assert!(store.authorize_admin_unlock(&fixture.admin).is_ok());
        assert!(matches!(
            store.authorize_admin_unlock(&fixture.owner),
            Err(CryptoError::Unauthorized)
        ));
        assert_eq!(
            store.authorize_workspace(WORKSPACE, 1, fixture.admin.id(), WorkspaceCapability::Read),
            Err(CryptoError::Unauthorized)
        );
        assert_eq!(
            store.authorize_remote(fixture.owner.id(), RemoteCapability::Control),
            Err(CryptoError::Unauthorized)
        );
    }

    #[test]
    fn forward_chain_reopens_and_old_or_missing_files_do_not_authorize() {
        let fixture = Fixture::new();
        let mut store = fixture.initialize();
        let stale_handle = fixture.open().unwrap();
        let stale = fs::read(fixture.path()).unwrap();
        let left = fixture.remote_branch(&fixture.owner);
        let next = fixture.ordinary(AdminPolicy::successor(&left).unwrap(), &[]);
        assert_eq!(
            store.admit(next.clone(), fixture.trusted()),
            Err(CryptoError::Conflict)
        );
        assert_eq!(
            store.admit(left.clone(), fixture.trusted()).unwrap(),
            left.digest().unwrap()
        );
        assert_eq!(stale_handle.current(), Err(CryptoError::Rollback));
        assert_eq!(
            store.admit(next.clone(), fixture.trusted()).unwrap(),
            next.digest().unwrap()
        );
        let mut reopened = fixture.open().unwrap();
        assert_eq!(reopened.current().unwrap().seq, 2);
        assert!(
            reopened
                .authorize_remote(fixture.owner.id(), RemoteCapability::Control)
                .is_ok()
        );
        assert!(
            reopened
                .authorize_workspace_at(
                    &left.digest().unwrap(),
                    WORKSPACE,
                    1,
                    fixture.owner.id(),
                    WorkspaceCapability::Write
                )
                .is_ok()
        );
        assert_eq!(
            reopened.admit(left, fixture.trusted()),
            Err(CryptoError::Rollback)
        );
        fs::write(fixture.path(), &stale).unwrap();
        assert_eq!(reopened.current(), Err(CryptoError::Rollback));
        assert!(matches!(fixture.open(), Err(CryptoError::Rollback)));
        fs::remove_file(fixture.path()).unwrap();
        assert!(matches!(fixture.open(), Err(CryptoError::Locked)));
        assert!(matches!(
            PolicyStore::initialize(
                fixture.path(),
                fixture.anchor.clone(),
                fixture.genesis.clone(),
                fixture.backend.clone()
            ),
            Err(CryptoError::Locked)
        ));
    }

    #[test]
    fn unlock_authority_cannot_survive_another_handle_advancing_the_head() {
        let fixture = Fixture::new();
        let mut writer = fixture.initialize();
        let reader = fixture.open().unwrap();
        let auth = reader.authorize_admin_unlock(&fixture.admin).unwrap();
        assert_eq!(auth.check_fresh(), Ok(()));
        writer
            .admit(fixture.remote_branch(&fixture.owner), fixture.trusted())
            .unwrap();
        assert_eq!(auth.check_fresh(), Err(CryptoError::Locked));
        assert!(writer.authorize_admin_unlock(&fixture.admin).is_ok());
    }

    #[test]
    fn late_old_generation_may_supply_recovery_evidence_but_not_take_authority() {
        let fixture = Fixture::new();
        let mut store = fixture.initialize();
        let left = fixture.remote_branch(&fixture.owner);
        let right = fixture.remote_branch(&fixture.member);
        let left_hash = store.admit(left.clone(), fixture.trusted()).unwrap();
        let selected = fixture.resolved(
            &store,
            RecoveryResolution {
                ancestor: left_hash,
                covered_heads: BTreeSet::from([left_hash]),
                disposition: String::new(),
            },
            66,
            2,
        );
        let head = store.admit(selected, fixture.trusted()).unwrap();
        assert_eq!(
            store.admit(right.clone(), fixture.trusted()),
            Err(CryptoError::Rollback)
        );
        assert_eq!(store.head_digest(), Ok(head));
        let other_path = fixture.directory.path().join("separate-authority.cbor");
        let other_backend = Arc::new(TestWatermark::default());
        let right_hash = right.digest().unwrap();
        assert!(matches!(
            PolicyStore::initialize_from_path(
                &other_path,
                fixture.anchor.clone(),
                fixture.genesis.clone(),
                [right.clone()],
                left_hash,
                fixture.trusted(),
                other_backend.clone()
            ),
            Err(CryptoError::Authentication)
        ));
        let other = PolicyStore::initialize_from_path(
            &other_path,
            fixture.anchor.clone(),
            fixture.genesis.clone(),
            [right.clone()],
            right_hash,
            fixture.trusted(),
            other_backend,
        )
        .unwrap();
        let competitor = fixture.resolved(
            &other,
            RecoveryResolution {
                ancestor: right_hash,
                covered_heads: BTreeSet::from([right_hash]),
                disposition: String::new(),
            },
            67,
            2,
        );
        assert_eq!(
            store.admit(competitor.clone(), fixture.trusted()),
            Err(CryptoError::Conflict)
        );
        assert_eq!(
            store.admit_recovery_with_evidence(competitor, [right], fixture.trusted()),
            Err(CryptoError::FrozenForFork)
        );
        assert_eq!(
            fixture.open().unwrap().current(),
            Err(CryptoError::FrozenForFork)
        );
    }

    #[test]
    fn durable_stage_completes_only_if_the_external_anchor_matches() {
        let fixture = Fixture::new();
        let store = fixture.initialize();
        let mut state = store.state.clone();
        let record = fixture.remote_branch(&fixture.reader);
        state.admit(record, fixture.trusted()).unwrap();
        let bytes = state_bytes(&state).unwrap();
        let watermark = state.high_watermark(&bytes).unwrap();
        store.files.stage(&bytes).unwrap();
        assert_eq!(fixture.open().unwrap().current().unwrap().seq, 0);
        fixture
            .backend
            .compare_and_set(&fixture.anchor, Some(&store.watermark), &watermark)
            .unwrap();
        assert_eq!(store.current(), Err(CryptoError::Rollback));
        assert_eq!(fixture.open().unwrap().current().unwrap().seq, 1);
        assert!(!store.files.pending.exists());
        *fixture.backend.0.lock().unwrap() = None;
        assert!(matches!(fixture.open(), Err(CryptoError::Locked)));
    }

    #[test]
    fn verified_fork_with_unwritable_local_evidence_still_closes_authority() {
        let fixture = Fixture::new();
        let mut store = fixture.initialize();
        let left = fixture.remote_branch(&fixture.owner);
        let right = fixture.remote_branch(&fixture.member);
        store.admit(left, fixture.trusted()).unwrap();
        fs::create_dir(&store.files.pending).unwrap();
        assert_eq!(
            store.admit(right, fixture.trusted()),
            Err(CryptoError::Storage)
        );
        assert_eq!(store.current(), Err(CryptoError::Locked));
        let watermark = fixture.backend.read(&fixture.anchor).unwrap().unwrap();
        assert!(watermark.frozen);
        assert!(matches!(fixture.open(), Err(CryptoError::Rollback)));
    }

    #[test]
    fn owner_approval_and_new_epoch_required_for_active_revocation() {
        let fixture = Fixture::new();
        let mut store = fixture.initialize();
        let mut next = AdminPolicy::successor(&fixture.genesis).unwrap();
        for id in [fixture.member.id(), fixture.reader.id()] {
            next.revoked_devices.insert(
                id.clone(),
                fixture.genesis.policy.revocation_record(id).unwrap(),
            );
            next.devices.remove(id);
            next.workspaces
                .get_mut(WORKSPACE)
                .unwrap()
                .members
                .remove(id);
        }
        let bad_epoch = fixture.ordinary(next.clone(), &[&fixture.owner]);
        assert_eq!(
            store.admit(bad_epoch, fixture.trusted()),
            Err(CryptoError::Unauthorized)
        );
        let workspace = next.workspaces.get_mut(WORKSPACE).unwrap();
        workspace.epoch += 1;
        workspace.key_commitment = [34; 32];
        workspace.acceptance_cutoff = Some(next.seq);
        let without_owner = fixture.ordinary(next.clone(), &[&fixture.admin]);
        assert_eq!(
            store.admit(without_owner, fixture.trusted()),
            Err(CryptoError::Unauthorized)
        );
        let record = fixture.ordinary(next, &[&fixture.owner]);
        store.admit(record.clone(), fixture.trusted()).unwrap();
        assert_eq!(
            store.authorize_device(fixture.member.id()),
            Err(CryptoError::Unauthorized)
        );
        assert_eq!(
            store.authorize_device(fixture.reader.id()),
            Err(CryptoError::Unauthorized)
        );
        assert_eq!(
            store.authorize_workspace_at(
                &fixture.anchor.genesis_digest,
                WORKSPACE,
                1,
                fixture.owner.id(),
                WorkspaceCapability::Write
            ),
            Err(CryptoError::Unauthorized)
        );
        assert!(
            store
                .authorize_workspace(WORKSPACE, 2, fixture.owner.id(), WorkspaceCapability::Owner)
                .is_ok()
        );
        let mut resurrect = AdminPolicy::successor(&record).unwrap();
        let revived = resurrect
            .revoked_devices
            .remove(fixture.member.id())
            .unwrap();
        resurrect
            .devices
            .insert(fixture.member.id().clone(), revived.device);
        assert_eq!(
            store.admit(fixture.ordinary(resurrect, &[]), fixture.trusted()),
            Err(CryptoError::Unauthorized)
        );
    }

    #[test]
    fn global_revocation_without_an_owner_can_only_freeze() {
        let fixture = Fixture::new();
        let mut store = fixture.initialize();
        let mut next = AdminPolicy::successor(&fixture.genesis).unwrap();
        let owner = fixture.owner.id();
        next.revoked_devices.insert(
            owner.clone(),
            fixture.genesis.policy.revocation_record(owner).unwrap(),
        );
        next.devices.remove(owner);
        let workspace = next.workspaces.get_mut(WORKSPACE).unwrap();
        workspace.members.remove(owner);
        workspace.frozen = true;
        workspace.key_commitment = NULL_DIGEST;
        workspace.epoch += 1;
        workspace.acceptance_cutoff = Some(next.seq);
        store
            .admit(fixture.ordinary(next, &[]), fixture.trusted())
            .unwrap();
        assert_eq!(
            store.authorize_device(owner),
            Err(CryptoError::Unauthorized)
        );
        assert_eq!(
            store.authorize_workspace(WORKSPACE, 2, fixture.member.id(), WorkspaceCapability::Read),
            Err(CryptoError::Unauthorized)
        );
    }

    #[test]
    fn forged_branch_does_not_freeze_but_valid_fork_does_and_can_recover() {
        let fixture = Fixture::new();
        let mut store = fixture.initialize();
        let left = fixture.remote_branch(&fixture.owner);
        let right = fixture.remote_branch(&fixture.member);
        let stale = fs::read(fixture.path()).unwrap();
        store.admit(left.clone(), fixture.trusted()).unwrap();
        let mut forged = right.clone();
        let PolicyApproval::Ordinary { root_signature, .. } = &mut forged.approval else {
            panic!();
        };
        root_signature[0] ^= 1;
        assert_eq!(
            store.admit(forged, fixture.trusted()),
            Err(CryptoError::Authentication)
        );
        assert!(store.current().is_ok());
        assert_eq!(
            store.admit(right.clone(), fixture.trusted()),
            Err(CryptoError::FrozenForFork)
        );
        let mut reopened = fixture.open().unwrap();
        assert_eq!(reopened.current(), Err(CryptoError::FrozenForFork));
        assert_eq!(
            reopened.authorize_device(fixture.owner.id()),
            Err(CryptoError::FrozenForFork)
        );
        let evidence = reopened.fork_evidence().unwrap().unwrap();
        assert_eq!(evidence.ancestor, fixture.anchor.genesis_digest);
        assert_eq!(
            evidence.covered_heads,
            BTreeSet::from([left.digest().unwrap(), right.digest().unwrap()])
        );
        let frozen_bytes = fs::read(fixture.path()).unwrap();
        fs::write(fixture.path(), stale).unwrap();
        assert!(matches!(fixture.open(), Err(CryptoError::Rollback)));
        fs::write(fixture.path(), frozen_bytes).unwrap();
        let short = fixture.resolved(&reopened, evidence.clone(), 48, 1);
        assert_eq!(
            reopened.admit(short, fixture.trusted()),
            Err(CryptoError::Unauthorized)
        );
        let recovery = fixture.resolved(&reopened, evidence.clone(), 48, 2);
        let not_trusted = BTreeSet::from([fixture.offline[0].verifying_key().to_bytes()]);
        assert_eq!(
            reopened.admit(recovery.clone(), &not_trusted),
            Err(CryptoError::Unauthorized)
        );
        let recovered_head = reopened.admit(recovery.clone(), fixture.trusted()).unwrap();
        assert_eq!(recovered_head, recovery.digest().unwrap());
        let recovered = fixture.open().unwrap();
        assert_eq!(recovered.current().unwrap().generation, 2);
        assert_eq!(
            recovered.authorize_remote(fixture.owner.id(), RemoteCapability::Control),
            Err(CryptoError::Unauthorized)
        );
        assert_eq!(
            recovered.authorize_workspace(
                WORKSPACE,
                1,
                fixture.owner.id(),
                WorkspaceCapability::Read
            ),
            Err(CryptoError::Unauthorized)
        );
        assert!(
            recovered
                .authorize_workspace(WORKSPACE, 2, fixture.owner.id(), WorkspaceCapability::Read)
                .is_ok()
        );
        let mut recovered = recovered;
        let stale_successor = fixture.ordinary(AdminPolicy::successor(&left).unwrap(), &[]);
        assert_eq!(
            recovered.admit(stale_successor, fixture.trusted()),
            Err(CryptoError::Rollback)
        );
        assert_eq!(recovered.head_digest().unwrap(), recovered_head);
        let competitor = fixture.resolved(&recovered, evidence, 49, 2);
        assert_eq!(
            recovered.admit(competitor, fixture.trusted()),
            Err(CryptoError::FrozenForFork)
        );
        assert_eq!(
            fixture.open().unwrap().current(),
            Err(CryptoError::FrozenForFork)
        );
    }

    #[test]
    fn recovery_cannot_omit_known_evidence_or_merge_grants() {
        let fixture = Fixture::new();
        let mut store = fixture.initialize();
        let left = fixture.remote_branch(&fixture.owner);
        let right = fixture.remote_branch(&fixture.member);
        let left_hash = store.admit(left, fixture.trusted()).unwrap();
        assert_eq!(
            store.admit(right, fixture.trusted()),
            Err(CryptoError::FrozenForFork)
        );
        let complete = store.fork_evidence().unwrap().unwrap();
        let points = RecoveryResolution {
            ancestor: left_hash,
            covered_heads: BTreeSet::from([left_hash]),
            disposition: String::new(),
        };
        let omitted = fixture.resolved(&store, points, 51, 2);
        assert_eq!(
            store.admit(omitted, fixture.trusted()),
            Err(CryptoError::FrozenForFork)
        );
        assert_eq!(store.high_watermark().unwrap().head_digest, left_hash);
        let mut union = fixture.resolved(&store, complete, 52, 0);
        union.policy.remote_grants.insert(
            fixture.owner.id().clone(),
            BTreeSet::from([RemoteCapability::Control]),
        );
        let payload = union.signature_payload().unwrap();
        for signer in &fixture.offline[..2] {
            union
                .add_recovery_signature(
                    signer.verifying_key().to_bytes(),
                    signer.sign(&payload).to_bytes().to_vec(),
                )
                .unwrap();
        }
        assert_eq!(
            store.admit(union, fixture.trusted()),
            Err(CryptoError::Unauthorized)
        );
        let complete = store.fork_evidence().unwrap().unwrap();
        let proper = fixture.resolved(&store, complete, 53, 2);
        assert!(store.admit(proper, fixture.trusted()).is_ok());
    }

    #[test]
    fn root_rotation_requires_a_new_key_pair_and_both_old_authorities() {
        let fixture = Fixture::new();
        let mut store = fixture.initialize();
        let replacement = AdminRoot::from_entropy(&[74; 32]).unwrap();
        let mut policy = AdminPolicy::successor(&fixture.genesis).unwrap();
        policy.root = RootPolicyRecord::new(&replacement, 2);
        policy.vault = VaultPolicyRecord {
            revision: 2,
            digest: [35; 32],
        };
        assert_eq!(
            store.admit(fixture.ordinary(policy.clone(), &[]), fixture.trusted()),
            Err(CryptoError::Authentication)
        );
        let record = SignedPolicy::sign_successor(
            policy,
            BTreeMap::new(),
            Some(&replacement),
            &fixture.root,
            &fixture.admin,
            &[],
        )
        .unwrap();
        store.admit(record.clone(), fixture.trusted()).unwrap();
        let policy = AdminPolicy::successor(&record).unwrap();
        assert_eq!(
            store.admit(fixture.ordinary(policy.clone(), &[]), fixture.trusted()),
            Err(CryptoError::Authentication)
        );
        let not_admin = SignedPolicy::sign_successor(
            policy.clone(),
            BTreeMap::new(),
            None,
            &replacement,
            &fixture.owner,
            &[],
        )
        .unwrap();
        assert_eq!(
            store.admit(not_admin, fixture.trusted()),
            Err(CryptoError::Unauthorized)
        );
        let next = SignedPolicy::sign_successor(
            policy,
            BTreeMap::new(),
            None,
            &replacement,
            &fixture.admin,
            &[],
        )
        .unwrap();
        assert!(store.admit(next, fixture.trusted()).is_ok());
    }
}
