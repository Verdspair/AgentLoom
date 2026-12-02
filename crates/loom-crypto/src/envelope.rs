use crate::cbor;
use crate::device::{DeviceId, DeviceIdentity, validate_recipient_pub, verify_signature};
use crate::firewall::SecretFirewall;
use crate::policy::{DevicePolicyRecord, PolicyStore, WorkspaceCapability};
use crate::{CryptoError, Result};
use bech32::{FromBase32, Variant};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use hkdf::Hkdf;
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::Sha256;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

const FORMAT_VERSION: u16 = 1;
const AEAD_TAG_BYTES: usize = 16;
const MAX_PARENTS: usize = 64;
const MAX_PROJECT_SECRET_BYTES: usize = 64 * 1024;
const MAX_AGE_CIPHERTEXT_BYTES: usize = MAX_PROJECT_SECRET_BYTES + 16 * 1024;
const MAX_AGE_RECIPIENTS: usize = 64;
const OBJECT_AAD: &[u8] = b"agentloom/workspace-object/aad/v1";
const OBJECT_CIPHERTEXT: &[u8] = b"agentloom/workspace-object/ciphertext/v1";
const OBJECT_MANIFEST: &[u8] = b"agentloom/workspace-object/manifest/v1";
const OBJECT_ID: &[u8] = b"agentloom/workspace-object/id/v1";
const KEY_COMMITMENT: &[u8] = b"agentloom/workspace-epoch-key/commitment/v1";
const WRAP_AAD: &[u8] = b"agentloom/workspace-key-wrap/aad/v1";
const WRAP_HKDF_SALT: &[u8] = b"agentloom/workspace-key-wrap/hkdf/salt/v1";
const WRAP_HKDF_INFO: &[u8] = b"agentloom/workspace-key-wrap/hkdf/info/v1";
const WRAP_CIPHERTEXT: &[u8] = b"agentloom/workspace-key-wrap/ciphertext/v1";
const WRAP_MANIFEST: &[u8] = b"agentloom/workspace-key-wrap/manifest/v1";
const SECRET_GRANT: &[u8] = b"agentloom/project-secret/grant/v1";
const SECRET_MANIFEST: &[u8] = b"agentloom/project-secret/manifest/v1";
const SECRET_CIPHERTEXT: &[u8] = b"agentloom/project-secret/ciphertext/v1";

pub const MAX_OBJECT_PLAINTEXT_BYTES: usize = 4 * 1024 * 1024;

pub struct EpochKey(Zeroizing<[u8; 32]>);

impl EpochKey {
    pub fn generate() -> Result<Self> {
        Ok(Self(random_secret()?))
    }

    pub fn commitment(&self) -> [u8; 32] {
        cbor::domain_hash(KEY_COMMITMENT, self.0.as_ref())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectDescriptor {
    pub kind: String,
    pub schema_version: u16,
    pub causal_parents: Vec<[u8; 32]>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceObjectContext {
    pub version: u16,
    pub trust_domain_id: String,
    pub workspace_id: String,
    pub epoch: u64,
    pub policy_head: [u8; 32],
    pub issuer: DeviceId,
    pub descriptor: ObjectDescriptor,
    pub nonce: [u8; 24],
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceObjectManifest {
    pub context: WorkspaceObjectContext,
    pub ciphertext_digest: [u8; 32],
    pub ciphertext_len: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceObjectEnvelope {
    manifest: WorkspaceObjectManifest,
    #[serde(with = "byte_string")]
    signature: Vec<u8>,
    #[serde(with = "byte_string")]
    ciphertext: Vec<u8>,
}

impl WorkspaceObjectEnvelope {
    pub fn seal(
        policy: &PolicyStore,
        workspace_id: &str,
        issuer: &DeviceIdentity,
        key: &EpochKey,
        descriptor: ObjectDescriptor,
        plaintext: &[u8],
    ) -> Result<Self> {
        validate_descriptor(&descriptor)?;
        if plaintext.len() > MAX_OBJECT_PLAINTEXT_BYTES {
            return Err(CryptoError::InvalidInput);
        }
        let (epoch, key_commitment) = current_workspace(policy, workspace_id)?;
        match_identity(
            issuer,
            policy.authorize_workspace(
                workspace_id,
                epoch,
                issuer.id(),
                WorkspaceCapability::Write,
            )?,
        )?;
        match_commitment(key, &key_commitment)?;
        let context = WorkspaceObjectContext {
            version: FORMAT_VERSION,
            trust_domain_id: policy.current()?.trust_domain_id.clone(),
            workspace_id: workspace_id.to_owned(),
            epoch,
            policy_head: policy.head_digest()?,
            issuer: issuer.id().clone(),
            descriptor,
            nonce: random_bytes()?,
        };
        let ciphertext = encrypt(
            &key.0,
            &context.nonce,
            &cbor::signing_bytes(OBJECT_AAD, &context)?,
            plaintext,
        )?;
        let manifest = WorkspaceObjectManifest {
            ciphertext_digest: cbor::domain_hash(OBJECT_CIPHERTEXT, &ciphertext),
            ciphertext_len: ciphertext.len() as u64,
            context,
        };
        let signature = issuer.sign(&cbor::signing_bytes(OBJECT_MANIFEST, &manifest)?);
        Ok(Self {
            manifest,
            signature,
            ciphertext,
        })
    }

    pub fn manifest(&self) -> &WorkspaceObjectManifest {
        &self.manifest
    }

    pub fn object_id(&self) -> Result<[u8; 32]> {
        cbor::digest(OBJECT_ID, &self.manifest)
    }

    pub fn verify_provenance(&self, policy: &PolicyStore, workspace_id: &str) -> Result<()> {
        self.validate_wire()?;
        let context = &self.manifest.context;
        verify_scope(
            policy,
            workspace_id,
            &context.trust_domain_id,
            &context.workspace_id,
        )?;
        let issuer = policy.authorize_workspace_at(
            &context.policy_head,
            workspace_id,
            context.epoch,
            &context.issuer,
            WorkspaceCapability::Write,
        )?;
        verify_signed_ciphertext(
            issuer,
            OBJECT_MANIFEST,
            &self.manifest,
            &self.signature,
            OBJECT_CIPHERTEXT,
            &self.manifest.ciphertext_digest,
            &self.ciphertext,
        )
    }

    pub fn open(
        &self,
        policy: &PolicyStore,
        workspace_id: &str,
        reader: &DeviceIdentity,
        key: &EpochKey,
    ) -> Result<Zeroizing<Vec<u8>>> {
        self.verify_provenance(policy, workspace_id)?;
        let context = &self.manifest.context;
        match_identity(
            reader,
            policy.authorize_workspace(
                workspace_id,
                context.epoch,
                reader.id(),
                WorkspaceCapability::Read,
            )?,
        )?;
        let (_, key_commitment) = current_workspace(policy, workspace_id)?;
        match_commitment(key, &key_commitment)?;
        decrypt(
            &key.0,
            &context.nonce,
            &cbor::signing_bytes(OBJECT_AAD, context)?,
            &self.ciphertext,
        )
    }

    pub fn to_cbor(&self) -> Result<Vec<u8>> {
        self.validate_wire()?;
        cbor::to_vec(self)
    }

    pub fn from_cbor(bytes: &[u8]) -> Result<Self> {
        let envelope: Self = decode_limited(bytes, MAX_OBJECT_PLAINTEXT_BYTES + 16 * 1024)?;
        envelope.validate_wire()?;
        Ok(envelope)
    }

    fn validate_wire(&self) -> Result<()> {
        check_version(self.manifest.context.version)?;
        validate_descriptor(&self.manifest.context.descriptor)?;
        validate_ciphertext(
            &self.signature,
            &self.ciphertext,
            self.manifest.ciphertext_len,
            AEAD_TAG_BYTES,
            MAX_OBJECT_PLAINTEXT_BYTES + AEAD_TAG_BYTES,
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceKeyWrapHeader {
    pub version: u16,
    pub trust_domain_id: String,
    pub workspace_id: String,
    pub epoch: u64,
    pub policy_head: [u8; 32],
    pub issuer: DeviceId,
    pub recipient: DeviceId,
    pub recipient_pub: [u8; 32],
    pub ephemeral_pub: [u8; 32],
    pub key_commitment: [u8; 32],
    pub nonce: [u8; 24],
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceKeyWrapManifest {
    pub header: WorkspaceKeyWrapHeader,
    pub ciphertext_digest: [u8; 32],
    pub ciphertext_len: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceKeyEnvelope {
    manifest: WorkspaceKeyWrapManifest,
    #[serde(with = "byte_string")]
    signature: Vec<u8>,
    #[serde(with = "byte_string")]
    ciphertext: Vec<u8>,
}

impl WorkspaceKeyEnvelope {
    pub fn seal(
        policy: &PolicyStore,
        workspace_id: &str,
        issuer: &DeviceIdentity,
        recipient: &DeviceId,
        key: &EpochKey,
    ) -> Result<Self> {
        let (epoch, key_commitment) = current_workspace(policy, workspace_id)?;
        match_identity(
            issuer,
            policy.authorize_workspace(
                workspace_id,
                epoch,
                issuer.id(),
                WorkspaceCapability::Owner,
            )?,
        )?;
        let record = policy.authorize_workspace(
            workspace_id,
            epoch,
            recipient,
            WorkspaceCapability::Read,
        )?;
        match_commitment(key, &key_commitment)?;
        let ephemeral = StaticSecret::from(*random_secret::<32>()?);
        let ephemeral_pub = PublicKey::from(&ephemeral).to_bytes();
        let recipient_pub = record.public_keys.recipient_pub;
        let shared = ephemeral.diffie_hellman(&PublicKey::from(recipient_pub));
        if !shared.was_contributory() {
            return Err(CryptoError::Authentication);
        }
        let header = WorkspaceKeyWrapHeader {
            version: FORMAT_VERSION,
            trust_domain_id: policy.current()?.trust_domain_id.clone(),
            workspace_id: workspace_id.to_owned(),
            epoch,
            policy_head: policy.head_digest()?,
            issuer: issuer.id().clone(),
            recipient: recipient.clone(),
            recipient_pub,
            ephemeral_pub,
            key_commitment,
            nonce: random_bytes()?,
        };
        let wrap_key = derive_wrap_key(shared.as_bytes(), &header)?;
        let ciphertext = encrypt(
            &wrap_key,
            &header.nonce,
            &cbor::signing_bytes(WRAP_AAD, &header)?,
            key.0.as_ref(),
        )?;
        let manifest = WorkspaceKeyWrapManifest {
            ciphertext_digest: cbor::domain_hash(WRAP_CIPHERTEXT, &ciphertext),
            ciphertext_len: ciphertext.len() as u64,
            header,
        };
        let signature = issuer.sign(&cbor::signing_bytes(WRAP_MANIFEST, &manifest)?);
        Ok(Self {
            manifest,
            signature,
            ciphertext,
        })
    }

    pub fn manifest(&self) -> &WorkspaceKeyWrapManifest {
        &self.manifest
    }

    pub fn open(
        &self,
        policy: &PolicyStore,
        workspace_id: &str,
        recipient: &DeviceIdentity,
    ) -> Result<EpochKey> {
        self.validate_wire()?;
        let header = &self.manifest.header;
        verify_scope(
            policy,
            workspace_id,
            &header.trust_domain_id,
            &header.workspace_id,
        )?;
        if header.policy_head != policy.head_digest()? {
            return Err(CryptoError::Unauthorized);
        }
        if &header.recipient != recipient.id() {
            return Err(CryptoError::Unauthorized);
        }
        let issuer = policy.authorize_workspace(
            workspace_id,
            header.epoch,
            &header.issuer,
            WorkspaceCapability::Owner,
        )?;
        let reader = policy.authorize_workspace(
            workspace_id,
            header.epoch,
            recipient.id(),
            WorkspaceCapability::Read,
        )?;
        match_identity(recipient, reader)?;
        let (_, key_commitment) = current_workspace(policy, workspace_id)?;
        if header.recipient_pub != reader.public_keys.recipient_pub
            || header.key_commitment != key_commitment
        {
            return Err(CryptoError::Authentication);
        }
        verify_signed_ciphertext(
            issuer,
            WRAP_MANIFEST,
            &self.manifest,
            &self.signature,
            WRAP_CIPHERTEXT,
            &self.manifest.ciphertext_digest,
            &self.ciphertext,
        )?;
        let shared = recipient.shared_secret(&header.ephemeral_pub)?;
        let wrap_key = derive_wrap_key(&shared, header)?;
        let plaintext = decrypt(
            &wrap_key,
            &header.nonce,
            &cbor::signing_bytes(WRAP_AAD, header)?,
            &self.ciphertext,
        )?;
        let mut key = EpochKey(Zeroizing::new([0; 32]));
        key.0.copy_from_slice(&plaintext);
        match_commitment(&key, &key_commitment)?;
        Ok(key)
    }

    pub fn to_cbor(&self) -> Result<Vec<u8>> {
        self.validate_wire()?;
        cbor::to_vec(self)
    }

    pub fn from_cbor(bytes: &[u8]) -> Result<Self> {
        let envelope: Self = decode_limited(bytes, 4096)?;
        envelope.validate_wire()?;
        Ok(envelope)
    }

    fn validate_wire(&self) -> Result<()> {
        check_version(self.manifest.header.version)?;
        validate_ciphertext(
            &self.signature,
            &self.ciphertext,
            self.manifest.ciphertext_len,
            32 + AEAD_TAG_BYTES,
            32 + AEAD_TAG_BYTES,
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSecretKind {
    EnvironmentField,
    McpServiceKey,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ProjectSecretScope {
    pub project_id: String,
    pub purpose: String,
    pub field: String,
    pub kind: ProjectSecretKind,
}

pub struct ProjectSecretGrant {
    trust_domain_id: String,
    scope: ProjectSecretScope,
    revision: u64,
    issuer: DeviceId,
    recipients: BTreeMap<DeviceId, age::x25519::Recipient>,
    recipient_pubkeys: BTreeSet<[u8; 32]>,
}

#[derive(Serialize)]
struct ProjectSecretGrantBinding<'a> {
    trust_domain_id: &'a str,
    scope: &'a ProjectSecretScope,
    revision: u64,
    issuer: &'a DeviceId,
    recipients: BTreeMap<&'a DeviceId, String>,
}

impl ProjectSecretGrant {
    pub fn authorize(
        policy: &PolicyStore,
        scope: ProjectSecretScope,
        revision: u64,
        issuer: DeviceId,
        recipients: BTreeMap<DeviceId, age::x25519::Recipient>,
    ) -> Result<Self> {
        if revision == 0
            || recipients.is_empty()
            || recipients.len() > MAX_AGE_RECIPIENTS
            || !valid_identifier(&scope.project_id)
            || !valid_identifier(&scope.purpose)
            || !valid_identifier(&scope.field)
        {
            return Err(CryptoError::InvalidInput);
        }
        SecretFirewall::inspect_project_field(&scope.field)
            .map_err(|_| CryptoError::Unauthorized)?;
        let recipient_pubkeys = recipients
            .values()
            .map(checked_age_public_key)
            .collect::<Result<BTreeSet<_>>>()?;
        if recipient_pubkeys.len() != recipients.len() {
            return Err(CryptoError::Conflict);
        }
        let grant = Self {
            trust_domain_id: policy.current()?.trust_domain_id.clone(),
            scope,
            revision,
            issuer,
            recipients,
            recipient_pubkeys,
        };
        grant.verify_current(policy)?;
        Ok(grant)
    }

    fn digest(&self) -> Result<[u8; 32]> {
        cbor::digest(
            SECRET_GRANT,
            &ProjectSecretGrantBinding {
                trust_domain_id: &self.trust_domain_id,
                scope: &self.scope,
                revision: self.revision,
                issuer: &self.issuer,
                recipients: self
                    .recipients
                    .iter()
                    .map(|(device, key)| (device, key.to_string()))
                    .collect(),
            },
        )
    }

    fn verify_current<'a>(&self, policy: &'a PolicyStore) -> Result<&'a DevicePolicyRecord> {
        let current = policy.current()?;
        let overlaps = |sign_pub: &[u8; 32], recipient_pub: &[u8; 32]| {
            self.recipient_pubkeys.contains(sign_pub)
                || self.recipient_pubkeys.contains(recipient_pub)
        };
        let device_key_overlap = current
            .devices
            .values()
            .chain(
                current
                    .revoked_devices
                    .values()
                    .map(|record| &record.device),
            )
            .any(|device| {
                overlaps(
                    &device.public_keys.sign_pub,
                    &device.public_keys.recipient_pub,
                )
            });
        if current.trust_domain_id != self.trust_domain_id
            || overlaps(&current.root.sign_pub, &current.root.recipient_pub)
            || device_key_overlap
        {
            return Err(CryptoError::Unauthorized);
        }
        let issuer = policy.authorize_device(&self.issuer)?;
        for device in self.recipients.keys() {
            policy.authorize_device(device)?;
        }
        Ok(issuer)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ProjectSecretManifest {
    version: u16,
    trust_domain_id: String,
    issuer: DeviceId,
    grant_digest: [u8; 32],
    ciphertext_digest: [u8; 32],
    ciphertext_len: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSecretEnvelope {
    manifest: ProjectSecretManifest,
    #[serde(with = "byte_string")]
    signature: Vec<u8>,
    #[serde(with = "byte_string")]
    ciphertext: Vec<u8>,
}

impl ProjectSecretEnvelope {
    pub fn seal(
        policy: &PolicyStore,
        grant: &ProjectSecretGrant,
        issuer: &DeviceIdentity,
        secret: &[u8],
    ) -> Result<Self> {
        let issuer_record = grant.verify_current(policy)?;
        if issuer.id() != &grant.issuer {
            return Err(CryptoError::Unauthorized);
        }
        match_identity(issuer, issuer_record)?;
        validate_project_secret(grant, secret)?;
        let encryptor = age::Encryptor::with_recipients(
            grant
                .recipients
                .values()
                .map(|key| key as &dyn age::Recipient),
        )
        .map_err(|_| CryptoError::InvalidInput)?;
        let mut ciphertext = Vec::new();
        let mut writer = encryptor
            .wrap_output(&mut ciphertext)
            .map_err(|_| CryptoError::Storage)?;
        writer.write_all(secret).map_err(|_| CryptoError::Storage)?;
        writer.finish().map_err(|_| CryptoError::Storage)?;
        let manifest = ProjectSecretManifest {
            version: FORMAT_VERSION,
            trust_domain_id: grant.trust_domain_id.clone(),
            issuer: issuer.id().clone(),
            grant_digest: grant.digest()?,
            ciphertext_digest: cbor::domain_hash(SECRET_CIPHERTEXT, &ciphertext),
            ciphertext_len: ciphertext.len() as u64,
        };
        let signature = issuer.sign(&cbor::signing_bytes(SECRET_MANIFEST, &manifest)?);
        Ok(Self {
            manifest,
            signature,
            ciphertext,
        })
    }

    pub fn open(
        &self,
        policy: &PolicyStore,
        grant: &ProjectSecretGrant,
        recipient: &DeviceIdentity,
        age_identity: &age::x25519::Identity,
    ) -> Result<Zeroizing<Vec<u8>>> {
        self.validate_wire()?;
        let issuer = grant.verify_current(policy)?;
        if self.manifest.trust_domain_id != grant.trust_domain_id
            || self.manifest.issuer != grant.issuer
            || self.manifest.grant_digest != grant.digest()?
        {
            return Err(CryptoError::Unauthorized);
        }
        let Some(expected_key) = grant.recipients.get(recipient.id()) else {
            return Err(CryptoError::Unauthorized);
        };
        match_identity(recipient, policy.authorize_device(recipient.id())?)?;
        if &age_identity.to_public() != expected_key {
            return Err(CryptoError::Unauthorized);
        }
        verify_signed_ciphertext(
            issuer,
            SECRET_MANIFEST,
            &self.manifest,
            &self.signature,
            SECRET_CIPHERTEXT,
            &self.manifest.ciphertext_digest,
            &self.ciphertext,
        )?;
        let decryptor = age::Decryptor::new_buffered(self.ciphertext.as_slice())
            .map_err(|_| CryptoError::Authentication)?;
        if decryptor.is_scrypt() {
            return Err(CryptoError::Unsupported);
        }
        let capacity = (MAX_PROJECT_SECRET_BYTES + 1).min(self.ciphertext.len());
        let mut plaintext = Zeroizing::new(Vec::with_capacity(capacity));
        decryptor
            .decrypt(std::iter::once(age_identity as &dyn age::Identity))
            .map_err(|_| CryptoError::Authentication)?
            .take(MAX_PROJECT_SECRET_BYTES as u64 + 1)
            .read_to_end(&mut plaintext)
            .map_err(|_| CryptoError::Authentication)?;
        validate_project_secret(grant, &plaintext)?;
        Ok(plaintext)
    }

    pub fn to_cbor(&self) -> Result<Vec<u8>> {
        self.validate_wire()?;
        cbor::to_vec(self)
    }

    pub fn from_cbor(bytes: &[u8]) -> Result<Self> {
        let envelope: Self = decode_limited(bytes, MAX_AGE_CIPHERTEXT_BYTES + 4096)?;
        envelope.validate_wire()?;
        Ok(envelope)
    }

    fn validate_wire(&self) -> Result<()> {
        check_version(self.manifest.version)?;
        validate_ciphertext(
            &self.signature,
            &self.ciphertext,
            self.manifest.ciphertext_len,
            1,
            MAX_AGE_CIPHERTEXT_BYTES,
        )
    }
}

fn verify_scope(
    policy: &PolicyStore,
    workspace_id: &str,
    wire_domain: &str,
    wire_workspace: &str,
) -> Result<()> {
    if wire_domain != policy.current()?.trust_domain_id || workspace_id != wire_workspace {
        return Err(CryptoError::Unauthorized);
    }
    Ok(())
}

fn current_workspace(policy: &PolicyStore, workspace_id: &str) -> Result<(u64, [u8; 32])> {
    let workspace = policy
        .current()?
        .workspaces
        .get(workspace_id)
        .ok_or(CryptoError::Unauthorized)?;
    Ok((workspace.epoch, workspace.key_commitment))
}

fn match_identity(identity: &DeviceIdentity, record: &DevicePolicyRecord) -> Result<()> {
    if identity.public_keys() != &record.public_keys {
        return Err(CryptoError::Unauthorized);
    }
    Ok(())
}

fn match_commitment(key: &EpochKey, commitment: &[u8; 32]) -> Result<()> {
    if &key.commitment() != commitment {
        return Err(CryptoError::Authentication);
    }
    Ok(())
}

fn validate_descriptor(descriptor: &ObjectDescriptor) -> Result<()> {
    if !valid_identifier(&descriptor.kind)
        || descriptor.schema_version == 0
        || descriptor.causal_parents.len() > MAX_PARENTS
        || descriptor
            .causal_parents
            .iter()
            .collect::<BTreeSet<_>>()
            .len()
            != descriptor.causal_parents.len()
    {
        return Err(CryptoError::InvalidInput);
    }
    Ok(())
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn checked_age_public_key(recipient: &age::x25519::Recipient) -> Result<[u8; 32]> {
    let (prefix, words, variant) =
        bech32::decode(&recipient.to_string()).map_err(|_| CryptoError::InvalidEncoding)?;
    if prefix != "age" || variant != Variant::Bech32 {
        return Err(CryptoError::InvalidEncoding);
    }
    let key: [u8; 32] = Vec::from_base32(&words)
        .map_err(|_| CryptoError::InvalidEncoding)?
        .try_into()
        .map_err(|_| CryptoError::InvalidEncoding)?;
    validate_recipient_pub(&key)?;
    Ok(key)
}

fn validate_project_secret(grant: &ProjectSecretGrant, secret: &[u8]) -> Result<()> {
    if secret.len() > MAX_PROJECT_SECRET_BYTES {
        return Err(CryptoError::InvalidInput);
    }
    SecretFirewall::inspect_project_secret(&grant.scope.field, secret)
        .map_err(|_| CryptoError::Unauthorized)
}

fn validate_ciphertext(
    signature: &[u8],
    ciphertext: &[u8],
    declared: u64,
    min: usize,
    max: usize,
) -> Result<()> {
    if signature.len() != 64
        || !(min..=max).contains(&ciphertext.len())
        || declared != ciphertext.len() as u64
    {
        return Err(CryptoError::InvalidEncoding);
    }
    Ok(())
}

fn verify_signed_ciphertext<T: Serialize>(
    issuer: &DevicePolicyRecord,
    domain: &[u8],
    manifest: &T,
    signature: &[u8],
    ciphertext_domain: &[u8],
    expected_digest: &[u8; 32],
    ciphertext: &[u8],
) -> Result<()> {
    verify_signature(
        &issuer.public_keys.sign_pub,
        &cbor::signing_bytes(domain, manifest)?,
        signature,
    )?;
    if &cbor::domain_hash(ciphertext_domain, ciphertext) != expected_digest {
        return Err(CryptoError::Authentication);
    }
    Ok(())
}

fn decode_limited<T: DeserializeOwned + Serialize>(bytes: &[u8], max: usize) -> Result<T> {
    if bytes.len() > max {
        return Err(CryptoError::InvalidEncoding);
    }
    cbor::from_slice_exact(bytes)
}

fn check_version(version: u16) -> Result<()> {
    if version == FORMAT_VERSION {
        Ok(())
    } else {
        Err(CryptoError::Unsupported)
    }
}

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| CryptoError::Entropy)?;
    Ok(bytes)
}

fn random_secret<const N: usize>() -> Result<Zeroizing<[u8; N]>> {
    let mut bytes = Zeroizing::new([0; N]);
    OsRng
        .try_fill_bytes(bytes.as_mut())
        .map_err(|_| CryptoError::Entropy)?;
    Ok(bytes)
}

fn derive_wrap_key(
    shared: &[u8; 32],
    header: &WorkspaceKeyWrapHeader,
) -> Result<Zeroizing<[u8; 32]>> {
    let mut key = Zeroizing::new([0; 32]);
    Hkdf::<Sha256>::new(Some(WRAP_HKDF_SALT), shared)
        .expand(&cbor::signing_bytes(WRAP_HKDF_INFO, header)?, key.as_mut())
        .map_err(|_| CryptoError::InvalidInput)?;
    Ok(key)
}

fn encrypt(key: &[u8; 32], nonce: &[u8; 24], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    XChaCha20Poly1305::new(key.into())
        .encrypt(
            nonce.into(),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| CryptoError::Authentication)
}

fn decrypt(
    key: &[u8; 32],
    nonce: &[u8; 24],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    XChaCha20Poly1305::new(key.into())
        .decrypt(
            nonce.into(),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| CryptoError::Authentication)
}

mod byte_string {
    use serde::de::{Error, Visitor};
    use serde::{Deserializer, Serializer};
    use std::fmt;

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(bytes)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        struct Bytes;
        impl Visitor<'_> for Bytes {
            type Value = Vec<u8>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("byte string")
            }

            fn visit_bytes<E: Error>(self, bytes: &[u8]) -> Result<Self::Value, E> {
                Ok(bytes.to_vec())
            }

            fn visit_byte_buf<E: Error>(self, bytes: Vec<u8>) -> Result<Self::Value, E> {
                Ok(bytes)
            }
        }
        deserializer.deserialize_byte_buf(Bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{
        AdminPolicy, SignedPolicy, WorkspaceRole, test_store, test_store_with_root,
    };

    const WORKSPACE: &str = "fictional-workspace";

    fn descriptor() -> ObjectDescriptor {
        ObjectDescriptor {
            kind: "checkpoint".to_owned(),
            schema_version: 1,
            causal_parents: vec![[7; 32], [8; 32]],
        }
    }

    fn fixture() -> (
        DeviceIdentity,
        DeviceIdentity,
        DeviceIdentity,
        EpochKey,
        PolicyStore,
    ) {
        let owner = DeviceIdentity::generate().unwrap();
        let member = DeviceIdentity::generate().unwrap();
        let viewer = DeviceIdentity::generate().unwrap();
        let key = EpochKey::generate().unwrap();
        let store = test_store(
            &[
                (&owner, WorkspaceRole::Owner),
                (&member, WorkspaceRole::Member),
                (&viewer, WorkspaceRole::Viewer),
            ],
            WORKSPACE,
            1,
            key.commitment(),
        );
        (owner, member, viewer, key, store)
    }

    #[test]
    fn object_is_signed_bound_to_aad_and_current_authority() {
        let (owner, member, viewer, key, policy) = fixture();
        let mut stored = WorkspaceObjectEnvelope::seal(
            &policy,
            WORKSPACE,
            &member,
            &key,
            descriptor(),
            b"synthetic checkpoint",
        )
        .unwrap();
        let other = WorkspaceObjectEnvelope::seal(
            &policy,
            WORKSPACE,
            &member,
            &key,
            descriptor(),
            b"synthetic checkpoint",
        )
        .unwrap();
        assert_ne!(
            stored.manifest().context.nonce,
            other.manifest().context.nonce
        );
        let id = stored.object_id().unwrap();
        assert_ne!(other.object_id().unwrap(), id);
        let decoded = WorkspaceObjectEnvelope::from_cbor(&stored.to_cbor().unwrap()).unwrap();
        assert_eq!(decoded.object_id().unwrap(), id);
        assert_eq!(
            decoded
                .open(&policy, WORKSPACE, &viewer, &key)
                .unwrap()
                .as_slice(),
            b"synthetic checkpoint"
        );
        assert!(
            decoded
                .open(
                    &policy,
                    WORKSPACE,
                    &DeviceIdentity::generate().unwrap(),
                    &key
                )
                .is_err()
        );
        assert!(
            decoded
                .open(&policy, WORKSPACE, &owner, &EpochKey::generate().unwrap())
                .is_err()
        );
        assert!(
            decoded
                .open(&policy, "not-this-workspace", &viewer, &key)
                .is_err()
        );
        assert!(
            WorkspaceObjectEnvelope::seal(
                &policy,
                WORKSPACE,
                &viewer,
                &key,
                descriptor(),
                b"no viewer writes"
            )
            .is_err()
        );

        stored.manifest.context.descriptor.schema_version += 1;
        assert!(stored.verify_provenance(&policy, WORKSPACE).is_err());
        stored.signature =
            member.sign(&cbor::signing_bytes(OBJECT_MANIFEST, &stored.manifest).unwrap());
        assert!(stored.verify_provenance(&policy, WORKSPACE).is_ok());
        assert_eq!(
            stored.open(&policy, WORKSPACE, &viewer, &key),
            Err(CryptoError::Authentication)
        );
        stored.ciphertext[0] ^= 1;
        assert!(stored.verify_provenance(&policy, WORKSPACE).is_err());
    }

    #[test]
    fn policy_transition_preserves_valid_object_basis_but_enforces_revocation_and_epoch() {
        let owner = DeviceIdentity::generate().unwrap();
        let writer = DeviceIdentity::generate().unwrap();
        let viewer = DeviceIdentity::generate().unwrap();
        let key = EpochKey::generate().unwrap();
        let (mut policy, root) = test_store_with_root(
            &[
                (&owner, WorkspaceRole::Owner),
                (&writer, WorkspaceRole::Member),
                (&viewer, WorkspaceRole::Viewer),
            ],
            WORKSPACE,
            1,
            key.commitment(),
        );
        let stored = WorkspaceObjectEnvelope::seal(
            &policy,
            WORKSPACE,
            &writer,
            &key,
            descriptor(),
            b"old epoch",
        )
        .unwrap();
        let wrap =
            WorkspaceKeyEnvelope::seal(&policy, WORKSPACE, &owner, writer.id(), &key).unwrap();
        let writer_age = age::x25519::Identity::generate();
        let age_grant = ProjectSecretGrant::authorize(
            &policy,
            scope("FICTIONAL_SERVICE_KEY"),
            1,
            owner.id().clone(),
            BTreeMap::from([(writer.id().clone(), writer_age.to_public())]),
        )
        .unwrap();
        let project_secret =
            ProjectSecretEnvelope::seal(&policy, &age_grant, &owner, b"synthetic-project-value")
                .unwrap();

        let previous = policy.evidence(&policy.head_digest().unwrap()).unwrap();
        let mut next = AdminPolicy::successor(previous).unwrap();
        next.vault.revision += 1;
        next.vault.digest = [99; 32];
        let successor =
            SignedPolicy::sign_successor(next, BTreeMap::new(), None, &root, &owner, &[]).unwrap();
        policy.admit(successor, &BTreeSet::new()).unwrap();
        assert_eq!(
            stored
                .open(&policy, WORKSPACE, &viewer, &key)
                .unwrap()
                .as_slice(),
            b"old epoch"
        );
        assert!(wrap.open(&policy, WORKSPACE, &writer).is_err());

        let next_key = EpochKey::generate().unwrap();
        let previous = policy.evidence(&policy.head_digest().unwrap()).unwrap();
        let mut next = AdminPolicy::successor(previous).unwrap();
        next.revoked_devices.insert(
            writer.id().clone(),
            previous.policy.revocation_record(writer.id()).unwrap(),
        );
        next.devices.remove(writer.id());
        let next_workspace = next.workspaces.get_mut(WORKSPACE).unwrap();
        next_workspace.members.remove(writer.id());
        next_workspace.epoch += 1;
        next_workspace.key_commitment = next_key.commitment();
        next_workspace.acceptance_cutoff = Some(next.seq);
        let successor =
            SignedPolicy::sign_successor(next, BTreeMap::new(), None, &root, &owner, &[&owner])
                .unwrap();
        policy.admit(successor, &BTreeSet::new()).unwrap();
        assert!(stored.verify_provenance(&policy, WORKSPACE).is_err());
        assert!(
            WorkspaceObjectEnvelope::seal(
                &policy,
                WORKSPACE,
                &writer,
                &next_key,
                descriptor(),
                b"revoked issuer"
            )
            .is_err()
        );
        assert!(
            WorkspaceKeyEnvelope::seal(&policy, WORKSPACE, &owner, writer.id(), &next_key).is_err()
        );
        assert!(
            ProjectSecretEnvelope::seal(&policy, &age_grant, &owner, b"synthetic-project-value")
                .is_err()
        );
        assert!(
            project_secret
                .open(&policy, &age_grant, &writer, &writer_age)
                .is_err()
        );
        assert!(WorkspaceKeyEnvelope::seal(&policy, WORKSPACE, &owner, viewer.id(), &key).is_err());
        let fresh_wrap =
            WorkspaceKeyEnvelope::seal(&policy, WORKSPACE, &owner, viewer.id(), &next_key).unwrap();
        assert_eq!(
            fresh_wrap
                .open(&policy, WORKSPACE, &viewer)
                .unwrap()
                .commitment(),
            next_key.commitment()
        );
    }

    #[test]
    fn key_wrap_is_owner_signed_and_device_specific() {
        let (owner, member, viewer, key, policy) = fixture();
        let unregistered = DeviceIdentity::generate().unwrap();
        let mut sealed =
            WorkspaceKeyEnvelope::seal(&policy, WORKSPACE, &owner, viewer.id(), &key).unwrap();
        let decoded = WorkspaceKeyEnvelope::from_cbor(&sealed.to_cbor().unwrap()).unwrap();
        let transferred = decoded.open(&policy, WORKSPACE, &viewer).unwrap();
        assert_eq!(transferred.commitment(), key.commitment());
        assert!(decoded.open(&policy, WORKSPACE, &member).is_err());
        assert!(
            WorkspaceKeyEnvelope::seal(&policy, WORKSPACE, &member, viewer.id(), &key).is_err()
        );
        assert!(
            WorkspaceKeyEnvelope::seal(&policy, WORKSPACE, &owner, unregistered.id(), &key)
                .is_err()
        );
        assert!(
            WorkspaceKeyEnvelope::seal(
                &policy,
                WORKSPACE,
                &owner,
                viewer.id(),
                &EpochKey::generate().unwrap()
            )
            .is_err()
        );

        sealed.manifest.header.nonce[0] ^= 1;
        assert!(sealed.open(&policy, WORKSPACE, &viewer).is_err());
        sealed.signature =
            owner.sign(&cbor::signing_bytes(WRAP_MANIFEST, &sealed.manifest).unwrap());
        assert!(matches!(
            sealed.open(&policy, WORKSPACE, &viewer),
            Err(CryptoError::Authentication)
        ));
        sealed.manifest.header.version += 1;
        assert!(matches!(
            sealed.open(&policy, WORKSPACE, &viewer),
            Err(CryptoError::Unsupported)
        ));
    }

    fn scope(field: &str) -> ProjectSecretScope {
        ProjectSecretScope {
            project_id: "fictional-project".to_owned(),
            purpose: "local-helper".to_owned(),
            field: field.to_owned(),
            kind: ProjectSecretKind::EnvironmentField,
        }
    }

    #[test]
    fn age_grants_reject_low_order_and_reused_device_keys() {
        use bech32::ToBase32;
        let (owner, _, _, _, policy) = fixture();
        for public_key in [[0; 32], owner.public_keys().recipient_pub] {
            let encoded = bech32::encode("age", public_key.to_base32(), Variant::Bech32).unwrap();
            let recipient = encoded.parse::<age::x25519::Recipient>().unwrap();
            let recipients = BTreeMap::from([(owner.id().clone(), recipient)]);
            assert!(
                ProjectSecretGrant::authorize(
                    &policy,
                    scope("FICTIONAL_SERVICE_KEY"),
                    1,
                    owner.id().clone(),
                    recipients
                )
                .is_err()
            );
        }
    }

    #[test]
    fn only_current_explicit_age_recipients_receive_project_values() {
        let (owner, member, viewer, _, policy) = fixture();
        let owner_age = age::x25519::Identity::generate();
        let member_age = age::x25519::Identity::generate();
        let outsider_age = age::x25519::Identity::generate();
        let recipients = BTreeMap::from([
            (owner.id().clone(), owner_age.to_public()),
            (member.id().clone(), member_age.to_public()),
        ]);
        let grant = ProjectSecretGrant::authorize(
            &policy,
            scope("FICTIONAL_SERVICE_KEY"),
            1,
            owner.id().clone(),
            recipients.clone(),
        )
        .unwrap();
        let value = b"synthetic-project-value";
        let mut sealed = ProjectSecretEnvelope::seal(&policy, &grant, &owner, value).unwrap();
        let decoded = ProjectSecretEnvelope::from_cbor(&sealed.to_cbor().unwrap()).unwrap();
        assert_eq!(
            decoded
                .open(&policy, &grant, &owner, &owner_age)
                .unwrap()
                .as_slice(),
            value
        );
        assert_eq!(
            decoded
                .open(&policy, &grant, &member, &member_age)
                .unwrap()
                .as_slice(),
            value
        );
        assert!(decoded.open(&policy, &grant, &viewer, &owner_age).is_err());
        assert!(
            decoded
                .open(&policy, &grant, &owner, &outsider_age)
                .is_err()
        );
        assert!(ProjectSecretEnvelope::seal(&policy, &grant, &member, value).is_err());
        assert!(
            ProjectSecretEnvelope::seal(&policy, &grant, &owner, b"Bearer fictional-token-example")
                .is_err()
        );
        assert!(
            ProjectSecretGrant::authorize(
                &policy,
                scope("PLATFORM_LOGIN_TOKEN"),
                1,
                owner.id().clone(),
                recipients.clone()
            )
            .is_err()
        );
        assert!(
            ProjectSecretGrant::authorize(
                &policy,
                scope("FICTIONAL_SERVICE_KEY"),
                1,
                owner.id().clone(),
                BTreeMap::new()
            )
            .is_err()
        );
        assert!(
            ProjectSecretGrant::authorize(
                &policy,
                scope("FICTIONAL_SERVICE_KEY"),
                1,
                owner.id().clone(),
                BTreeMap::from([
                    (owner.id().clone(), owner_age.to_public()),
                    (member.id().clone(), owner_age.to_public())
                ])
            )
            .is_err()
        );
        let new_grant = ProjectSecretGrant::authorize(
            &policy,
            scope("FICTIONAL_SERVICE_KEY"),
            2,
            owner.id().clone(),
            BTreeMap::from([(owner.id().clone(), owner_age.to_public())]),
        )
        .unwrap();
        assert!(
            decoded
                .open(&policy, &new_grant, &owner, &owner_age)
                .is_err()
        );
        let new_envelope = ProjectSecretEnvelope::seal(&policy, &new_grant, &owner, value).unwrap();
        assert!(
            new_envelope
                .open(&policy, &new_grant, &member, &member_age)
                .is_err()
        );

        let deny_value = b"-----BEGIN PRIVATE KEY-----";
        let encryptor = age::Encryptor::with_recipients(
            grant
                .recipients
                .values()
                .map(|key| key as &dyn age::Recipient),
        )
        .unwrap();
        sealed.ciphertext.clear();
        let mut writer = encryptor.wrap_output(&mut sealed.ciphertext).unwrap();
        writer.write_all(deny_value).unwrap();
        writer.finish().unwrap();
        sealed.manifest.ciphertext_len = sealed.ciphertext.len() as u64;
        sealed.manifest.ciphertext_digest =
            cbor::domain_hash(SECRET_CIPHERTEXT, &sealed.ciphertext);
        sealed.signature =
            owner.sign(&cbor::signing_bytes(SECRET_MANIFEST, &sealed.manifest).unwrap());
        assert!(matches!(
            sealed.open(&policy, &grant, &owner, &owner_age),
            Err(CryptoError::Unauthorized)
        ));
    }
}
