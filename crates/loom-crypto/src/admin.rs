use std::{borrow::Cow, ops::Deref, sync::Mutex};

use argon2::{Algorithm, Argon2, Block, Params, Version};
use bip39::{Language, Mnemonic};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use ed25519_dalek::{Signer, SigningKey};
use hkdf::Hkdf;
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{
    CryptoError, cbor,
    device::{DeviceChallenge, DeviceId, DeviceProof, prove_secret_keys},
    policy::PolicyStore,
};

const ROOT_DERIVATION_SALT: &[u8] = b"agentloom/admin-root/v1";
const ROOT_SIGN_INFO: &[u8] = b"root-sign/ed25519/v1";
const ROOT_RECIPIENT_INFO: &[u8] = b"root-recipient/x25519/v1";
const ROOT_FINGERPRINT_DOMAIN: &[u8] = b"agentloom/admin-root-fingerprint/v1";
const VAULT_AAD_DOMAIN: &[u8] = b"agentloom/admin-vault-aad/v1";
const VAULT_DIGEST_DOMAIN: &[u8] = b"agentloom/admin-vault-digest/v1";
const MAX_ENVELOPE_SIZE: usize = 1024;
const MAX_TRUST_DOMAIN_SIZE: usize = 256;
const MAX_PASSWORD_SIZE: usize = 4096;
const MAX_MNEMONIC_SIZE: usize = 1024;
const ROOT_PAYLOAD_SIZE: usize = 64;
const VAULT_CIPHERTEXT_SIZE: usize = ROOT_PAYLOAD_SIZE + 16;
const VAULT_VERSION: u8 = 1;
const KDF_PROFILE: u8 = 1;
const KDF_VERSION: u8 = 0x13;
const KDF_MEMORY_KIB: u32 = 65536;
const KDF_TIME_COST: u32 = 3;
const KDF_PARALLELISM: u32 = 4;
static KDF_GATE: Mutex<()> = Mutex::new(());

#[derive(Zeroize, ZeroizeOnDrop)]
pub struct AdminRoot {
    signing_seed: [u8; 32],
    recipient_seed: [u8; 32],
}

pub struct RecoveryMnemonic(Mnemonic);

impl RecoveryMnemonic {
    pub fn phrase(&self) -> Zeroizing<String> {
        let mut phrase = Zeroizing::new(String::with_capacity(
            23 + self.0.words().map(str::len).sum::<usize>(),
        ));
        for (index, word) in self.0.words().enumerate() {
            if index != 0 {
                phrase.push(' ');
            }
            phrase.push_str(word);
        }
        phrase
    }
}

impl AdminRoot {
    pub fn generate() -> Result<(Self, RecoveryMnemonic), CryptoError> {
        let mut entropy = Zeroizing::new([0; 32]);
        fill_random(&mut *entropy)?;
        let mnemonic = Mnemonic::from_entropy(&*entropy).map_err(|_| CryptoError::InvalidInput)?;
        Ok((Self::from_bip39(&mnemonic)?, RecoveryMnemonic(mnemonic)))
    }

    pub fn from_entropy(entropy: &[u8; 32]) -> Result<Self, CryptoError> {
        let mnemonic = Mnemonic::from_entropy(entropy).map_err(|_| CryptoError::InvalidInput)?;
        Self::from_bip39(&mnemonic)
    }

    pub fn from_mnemonic(phrase: &str) -> Result<Self, CryptoError> {
        if phrase.len() > MAX_MNEMONIC_SIZE {
            return Err(CryptoError::InvalidInput);
        }
        let mut normalized = Cow::Borrowed(phrase);
        Mnemonic::normalize_utf8_cow(&mut normalized);
        let mnemonic = Mnemonic::parse_in_normalized(Language::English, normalized.as_ref());
        if let Cow::Owned(text) = &mut normalized {
            text.zeroize();
        }
        Self::from_bip39(&mnemonic.map_err(|_| CryptoError::InvalidInput)?)
    }

    fn from_bip39(mnemonic: &Mnemonic) -> Result<Self, CryptoError> {
        if mnemonic.word_count() != 24 {
            return Err(CryptoError::InvalidInput);
        }
        let seed = Zeroizing::new(mnemonic.to_seed_normalized(""));
        let hkdf = Hkdf::<Sha256>::new(Some(ROOT_DERIVATION_SALT), seed.as_ref());
        let mut root = Self {
            signing_seed: [0; 32],
            recipient_seed: [0; 32],
        };
        hkdf.expand(ROOT_SIGN_INFO, &mut root.signing_seed)
            .map_err(|_| CryptoError::InvalidInput)?;
        hkdf.expand(ROOT_RECIPIENT_INFO, &mut root.recipient_seed)
            .map_err(|_| CryptoError::InvalidInput)?;
        Ok(root)
    }

    pub fn signing_public_key(&self) -> [u8; 32] {
        SigningKey::from_bytes(&self.signing_seed)
            .verifying_key()
            .to_bytes()
    }

    pub fn recipient_public_key(&self) -> [u8; 32] {
        PublicKey::from(&StaticSecret::from(self.recipient_seed)).to_bytes()
    }

    pub fn root_fingerprint(&self) -> String {
        root_fingerprint(&self.signing_public_key(), &self.recipient_public_key())
    }

    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        SigningKey::from_bytes(&self.signing_seed)
            .sign(message)
            .to_bytes()
            .to_vec()
    }

    pub(crate) fn prove(&self, challenge: &DeviceChallenge) -> Result<DeviceProof, CryptoError> {
        prove_secret_keys(challenge, &self.signing_seed, &self.recipient_seed)
    }
}

pub fn root_fingerprint(signing_public_key: &[u8; 32], recipient_public_key: &[u8; 32]) -> String {
    let mut keys = [0; 64];
    keys[..32].copy_from_slice(signing_public_key);
    keys[32..].copy_from_slice(recipient_public_key);
    format!(
        "sha256:{}",
        hex::encode(cbor::domain_hash(ROOT_FINGERPRINT_DOMAIN, &keys))
    )
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VaultKdf {
    profile: u8,
    algorithm: String,
    version: u8,
    memory_kib: u32,
    time_cost: u32,
    parallelism: u32,
}

impl VaultKdf {
    fn v1() -> Self {
        Self {
            profile: KDF_PROFILE,
            algorithm: "argon2id".into(),
            version: KDF_VERSION,
            memory_kib: KDF_MEMORY_KIB,
            time_cost: KDF_TIME_COST,
            parallelism: KDF_PARALLELISM,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VaultHeader {
    version: u8,
    kdf: VaultKdf,
    #[serde(with = "fixed_bytes")]
    salt: [u8; 16],
    #[serde(with = "fixed_bytes")]
    nonce: [u8; 24],
    trust_domain_id: String,
    root_generation: u64,
    root_fingerprint: String,
    vault_revision: u64,
}

impl VaultHeader {
    fn validate(&self) -> Result<(), CryptoError> {
        if self.version != VAULT_VERSION || self.kdf != VaultKdf::v1() {
            return Err(CryptoError::Unsupported);
        }
        let fingerprint_valid = self
            .root_fingerprint
            .strip_prefix("sha256:")
            .is_some_and(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            });
        if !valid_trust_domain(&self.trust_domain_id)
            || self.root_generation == 0
            || self.vault_revision == 0
            || !fingerprint_valid
        {
            return Err(CryptoError::InvalidEncoding);
        }
        Ok(())
    }

    fn aad(&self) -> Result<Vec<u8>, CryptoError> {
        cbor::signing_bytes(VAULT_AAD_DOMAIN, self)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VaultWire {
    header: VaultHeader,
    #[serde(with = "fixed_bytes")]
    ciphertext: [u8; VAULT_CIPHERTEXT_SIZE],
}

pub struct AdminVaultEnvelope(VaultWire);

pub struct AdminUnlockAuthorization<'a> {
    pub(crate) trust_domain_id: &'a str,
    pub(crate) device_id: &'a DeviceId,
    pub(crate) vault_revision: u64,
    pub(crate) vault_digest: [u8; 32],
    root_generation: u64,
    sign_pub: [u8; 32],
    recipient_pub: [u8; 32],
    policy: Option<PolicyGate<'a>>,
}

struct PolicyGate<'a> {
    store: &'a PolicyStore,
    head: [u8; 32],
}

impl<'a> AdminUnlockAuthorization<'a> {
    pub(crate) fn new(
        trust_domain_id: &'a str,
        root_generation: u64,
        vault_revision: u64,
        vault_digest: [u8; 32],
        sign_pub: [u8; 32],
        recipient_pub: [u8; 32],
        device_id: &'a DeviceId,
    ) -> Self {
        Self {
            trust_domain_id,
            device_id,
            vault_revision,
            vault_digest,
            root_generation,
            sign_pub,
            recipient_pub,
            policy: None,
        }
    }

    pub(crate) fn bind_policy(mut self, store: &'a PolicyStore, expected_head: [u8; 32]) -> Self {
        self.policy = Some(PolicyGate {
            store,
            head: expected_head,
        });
        self
    }

    pub(crate) fn check_fresh(&self) -> Result<(), CryptoError> {
        match &self.policy {
            Some(policy) => policy
                .store
                .check_admin_unlock_head(&policy.head, self.device_id),
            None if cfg!(test) => Ok(()),
            None => Err(CryptoError::Locked),
        }
    }

    pub(crate) fn head(&self) -> Option<[u8; 32]> {
        self.policy.as_ref().map(|policy| policy.head)
    }
}

pub struct VaultCacheEnrollment<'a> {
    pub(crate) trust_domain_id: &'a str,
    pub(crate) device_id: &'a DeviceId,
    pub(crate) vault_revision: u64,
    pub(crate) vault_digest: [u8; 32],
    pub(crate) key: VaultDerivedKey,
    pub(crate) policy_head: Option<[u8; 32]>,
}

#[derive(Zeroize, ZeroizeOnDrop)]
pub(crate) struct VaultDerivedKey([u8; 32]);

impl VaultDerivedKey {
    pub(crate) fn copy_from_slice(bytes: &[u8]) -> Result<Self, CryptoError> {
        if bytes.len() != 32 {
            return Err(CryptoError::Locked);
        }
        let mut key = Self([0; 32]);
        key.0.copy_from_slice(bytes);
        Ok(key)
    }
}

impl Deref for VaultDerivedKey {
    type Target = [u8; 32];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AdminVaultEnvelope {
    pub fn seal(
        root: &AdminRoot,
        password: &str,
        trust_domain_id: &str,
        root_generation: u64,
        vault_revision: u64,
    ) -> Result<Self, CryptoError> {
        if !valid_trust_domain(trust_domain_id) || root_generation == 0 || vault_revision == 0 {
            return Err(CryptoError::InvalidInput);
        }
        validate_password(password)?;
        let mut header = VaultHeader {
            version: VAULT_VERSION,
            kdf: VaultKdf::v1(),
            salt: [0; 16],
            nonce: [0; 24],
            trust_domain_id: trust_domain_id.to_owned(),
            root_generation,
            root_fingerprint: root.root_fingerprint(),
            vault_revision,
        };
        fill_random(&mut header.salt)?;
        fill_random(&mut header.nonce)?;
        let key = derive_key(&header.salt, password)?;
        let aad = header.aad()?;
        let mut plaintext = Zeroizing::new([0; ROOT_PAYLOAD_SIZE]);
        plaintext[..32].copy_from_slice(&root.signing_seed);
        plaintext[32..].copy_from_slice(&root.recipient_seed);
        let ciphertext = XChaCha20Poly1305::new((&*key).into())
            .encrypt(
                XNonce::from_slice(&header.nonce),
                Payload {
                    msg: &*plaintext,
                    aad: &aad,
                },
            )
            .map_err(|_| CryptoError::Authentication)?
            .try_into()
            .map_err(|_| CryptoError::InvalidEncoding)?;
        Ok(Self(VaultWire { header, ciphertext }))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CryptoError> {
        if bytes.len() > MAX_ENVELOPE_SIZE {
            return Err(CryptoError::InvalidEncoding);
        }
        let wire: VaultWire = cbor::from_slice_exact(bytes)?;
        wire.header.validate()?;
        Ok(Self(wire))
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, CryptoError> {
        cbor::to_vec(&self.0)
    }

    pub fn digest(&self) -> Result<[u8; 32], CryptoError> {
        cbor::digest(VAULT_DIGEST_DOMAIN, &self.0)
    }

    pub fn revision(&self) -> u64 {
        self.0.header.vault_revision
    }

    pub fn unlock(
        &self,
        authorization: &AdminUnlockAuthorization<'_>,
        password: &str,
    ) -> Result<AdminRoot, CryptoError> {
        self.check_authorization(authorization)?;
        let key = derive_key(&self.0.header.salt, password)?;
        self.decrypt(authorization, &key)
    }

    pub fn unlock_for_remembering<'a>(
        &self,
        authorization: &AdminUnlockAuthorization<'a>,
        password: &str,
    ) -> Result<(AdminRoot, VaultCacheEnrollment<'a>), CryptoError> {
        self.check_authorization(authorization)?;
        let key = derive_key(&self.0.header.salt, password)?;
        let root = self.decrypt(authorization, &key)?;
        Ok((
            root,
            VaultCacheEnrollment {
                trust_domain_id: authorization.trust_domain_id,
                device_id: authorization.device_id,
                vault_revision: authorization.vault_revision,
                vault_digest: authorization.vault_digest,
                key,
                policy_head: authorization.head(),
            },
        ))
    }

    pub fn rotate_password(
        &self,
        authorization: &AdminUnlockAuthorization<'_>,
        current_password: &str,
        new_password: &str,
    ) -> Result<Self, CryptoError> {
        validate_password(new_password)?;
        let revision = self
            .revision()
            .checked_add(1)
            .ok_or(CryptoError::InvalidInput)?;
        let root = self.unlock(authorization, current_password)?;
        let candidate = Self::seal(
            &root,
            new_password,
            authorization.trust_domain_id,
            authorization.root_generation,
            revision,
        )?;
        authorization.check_fresh()?;
        Ok(candidate)
    }

    pub(crate) fn check_authorization(
        &self,
        authorization: &AdminUnlockAuthorization<'_>,
    ) -> Result<(), CryptoError> {
        let header = &self.0.header;
        header.validate()?;
        if header.trust_domain_id != authorization.trust_domain_id
            || header.root_generation != authorization.root_generation
            || header.vault_revision != authorization.vault_revision
            || header.root_fingerprint
                != root_fingerprint(&authorization.sign_pub, &authorization.recipient_pub)
            || self.digest()? != authorization.vault_digest
        {
            return Err(CryptoError::Locked);
        }
        authorization.check_fresh()
    }

    pub(crate) fn unlock_cached(
        &self,
        authorization: &AdminUnlockAuthorization<'_>,
        key: &VaultDerivedKey,
    ) -> Result<AdminRoot, CryptoError> {
        self.check_authorization(authorization)?;
        self.decrypt(authorization, key)
            .map_err(|_| CryptoError::Locked)
    }

    fn decrypt(
        &self,
        authorization: &AdminUnlockAuthorization<'_>,
        key: &VaultDerivedKey,
    ) -> Result<AdminRoot, CryptoError> {
        let header = &self.0.header;
        let aad = header.aad()?;
        let plaintext = Zeroizing::new(
            XChaCha20Poly1305::new((&**key).into())
                .decrypt(
                    XNonce::from_slice(&header.nonce),
                    Payload {
                        msg: &self.0.ciphertext,
                        aad: &aad,
                    },
                )
                .map_err(|_| CryptoError::Authentication)?,
        );
        if plaintext.len() != ROOT_PAYLOAD_SIZE {
            return Err(CryptoError::Authentication);
        }
        let mut root = AdminRoot {
            signing_seed: [0; 32],
            recipient_seed: [0; 32],
        };
        root.signing_seed.copy_from_slice(&plaintext[..32]);
        root.recipient_seed.copy_from_slice(&plaintext[32..]);
        if root.signing_public_key() != authorization.sign_pub
            || root.recipient_public_key() != authorization.recipient_pub
        {
            return Err(CryptoError::Authentication);
        }
        authorization.check_fresh()?;
        Ok(root)
    }
}

fn valid_trust_domain(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_TRUST_DOMAIN_SIZE
        && !value.chars().any(char::is_control)
}

fn validate_password(password: &str) -> Result<(), CryptoError> {
    if password.is_empty() || password.len() > MAX_PASSWORD_SIZE {
        return Err(CryptoError::InvalidInput);
    }
    Ok(())
}

fn fill_random(output: &mut [u8]) -> Result<(), CryptoError> {
    OsRng
        .try_fill_bytes(output)
        .map_err(|_| CryptoError::Entropy)
}

fn derive_key(salt: &[u8; 16], password: &str) -> Result<VaultDerivedKey, CryptoError> {
    validate_password(password)?;
    let _permit = KDF_GATE.lock().map_err(|_| CryptoError::Locked)?;
    let params = Params::new(KDF_MEMORY_KIB, KDF_TIME_COST, KDF_PARALLELISM, Some(32))
        .map_err(|_| CryptoError::Unsupported)?;
    let block_count = params.block_count();
    let mut memory = Zeroizing::new(Vec::new());
    memory
        .try_reserve_exact(block_count)
        .map_err(|_| CryptoError::Storage)?;
    memory.resize(block_count, Block::default());
    let mut key = VaultDerivedKey([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into_with_memory(
            password.as_bytes(),
            salt,
            &mut key.0,
            memory.as_mut_slice(),
        )
        .map_err(|_| CryptoError::InvalidInput)?;
    Ok(key)
}

mod fixed_bytes {
    use serde::{
        Deserializer, Serializer,
        de::{Error, Visitor},
    };
    use std::fmt;

    pub(super) fn serialize<S: Serializer, const N: usize>(
        value: &[u8; N],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(value)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>, const N: usize>(
        deserializer: D,
    ) -> Result<[u8; N], D::Error> {
        struct FixedBytes<const N: usize>;

        impl<const N: usize> Visitor<'_> for FixedBytes<N> {
            type Value = [u8; N];

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, "exactly {N} bytes")
            }

            fn visit_bytes<E: Error>(self, bytes: &[u8]) -> Result<Self::Value, E> {
                bytes
                    .try_into()
                    .map_err(|_| E::invalid_length(bytes.len(), &self))
            }
        }

        deserializer.deserialize_bytes(FixedBytes::<N>)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::verify_signature;

    const DOMAIN: &str = "synthetic-trust-domain";
    const PASSWORD: &str = " café fixture ";
    const NEW_PASSWORD: &str = "synthetic new vault password";

    fn device() -> DeviceId {
        format!("dev-{}", "cd".repeat(32)).parse().unwrap()
    }

    fn authorization<'a>(
        envelope: &AdminVaultEnvelope,
        root: &AdminRoot,
        device: &'a DeviceId,
    ) -> AdminUnlockAuthorization<'a> {
        AdminUnlockAuthorization::new(
            DOMAIN,
            1,
            envelope.revision(),
            envelope.digest().unwrap(),
            root.signing_public_key(),
            root.recipient_public_key(),
            device,
        )
    }

    #[test]
    fn root_derivation_matches_independent_bip39_and_hkdf_vector() {
        let phrase = format!("{}art", "abandon ".repeat(23));
        let root = AdminRoot::from_entropy(&[0; 32]).unwrap();
        assert_eq!(
            root.root_fingerprint(),
            "sha256:75c4badd58b8ce1e3cdfc0b6964441b84b9b3040e6d96cb731f4fcb64cc7054b"
        );
        assert_eq!(
            hex::encode(root.signing_public_key()),
            "996268673a506c7602e6de68afb3facbcbc98c67f409423d16ce6dcc828ef38a"
        );
        assert_eq!(
            hex::encode(root.recipient_public_key()),
            "db1c3968c4067ef32bc9f9b647240eebc396c1bfc8236428aa9e3c4d7bd7ff00"
        );
        let restored = AdminRoot::from_mnemonic(&phrase).unwrap();
        assert_eq!(root.root_fingerprint(), restored.root_fingerprint());
        let compatible_word = phrase.replacen("abandon", "ａｂａｎｄｏｎ", 1);
        assert_eq!(
            root.root_fingerprint(),
            AdminRoot::from_mnemonic(&compatible_word)
                .unwrap()
                .root_fingerprint()
        );
        assert_ne!(
            root.root_fingerprint(),
            root_fingerprint(&root.signing_public_key(), &[17; 32])
        );
        assert_ne!(
            root.root_fingerprint(),
            root_fingerprint(&[18; 32], &root.recipient_public_key())
        );
        let message = b"synthetic signature input";
        verify_signature(&root.signing_public_key(), message, &restored.sign(message)).unwrap();
        assert_eq!(
            AdminRoot::from_mnemonic(&"abandon ".repeat(24)).err(),
            Some(CryptoError::InvalidInput)
        );
        assert_eq!(
            AdminRoot::from_mnemonic(&phrase.replace("art", "notaword")).err(),
            Some(CryptoError::InvalidInput)
        );
        assert_eq!(
            AdminRoot::from_mnemonic("abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about").err(),
            Some(CryptoError::InvalidInput)
        );
    }

    #[test]
    fn generated_recovery_phrase_has_24_words_and_restores_both_public_keys() {
        let (root, recovery) = AdminRoot::generate().unwrap();
        let phrase = recovery.phrase();
        assert_eq!(phrase.split(' ').count(), 24);
        let restored = AdminRoot::from_mnemonic(&phrase).unwrap();
        assert_eq!(root.signing_public_key(), restored.signing_public_key());
        assert_eq!(root.recipient_public_key(), restored.recipient_public_key());
    }

    #[test]
    fn vault_rotation_preserves_root_but_changes_salt_nonce_revision_and_digest() {
        let root = AdminRoot::from_entropy(&[7; 32]).unwrap();
        let sealed = AdminVaultEnvelope::seal(&root, PASSWORD, DOMAIN, 1, 1).unwrap();
        let serialized = sealed.to_bytes().unwrap();
        let parsed = AdminVaultEnvelope::from_bytes(&serialized).unwrap();
        assert_eq!(serialized, parsed.to_bytes().unwrap());
        assert_eq!(sealed.digest().unwrap(), parsed.digest().unwrap());
        let domain = device();
        let current = authorization(&parsed, &root, &domain);
        assert_eq!(
            parsed.unlock(&current, " cafe\u{301} fixture ").err(),
            Some(CryptoError::Authentication)
        );
        let rotated = parsed
            .rotate_password(&current, PASSWORD, NEW_PASSWORD)
            .unwrap();
        assert_eq!(rotated.revision(), 2);
        assert_ne!(parsed.0.header.salt, rotated.0.header.salt);
        assert_ne!(parsed.0.header.nonce, rotated.0.header.nonce);
        assert_ne!(parsed.digest().unwrap(), rotated.digest().unwrap());
        let next = authorization(&rotated, &root, &domain);
        assert_eq!(
            rotated.unlock(&current, NEW_PASSWORD).err(),
            Some(CryptoError::Locked)
        );
        assert_eq!(
            parsed.unlock(&next, PASSWORD).err(),
            Some(CryptoError::Locked)
        );
        assert_eq!(
            rotated.unlock(&next, PASSWORD).err(),
            Some(CryptoError::Authentication)
        );
        assert_eq!(
            rotated
                .unlock(&next, NEW_PASSWORD)
                .unwrap()
                .root_fingerprint(),
            root.root_fingerprint()
        );
    }

    #[test]
    fn malformed_and_unknown_envelopes_fail_before_key_derivation() {
        let root = AdminRoot::from_entropy(&[8; 32]).unwrap();
        let mut fixture = VaultWire {
            header: VaultHeader {
                version: 1,
                kdf: VaultKdf::v1(),
                salt: [1; 16],
                nonce: [2; 24],
                trust_domain_id: DOMAIN.to_owned(),
                root_generation: 1,
                root_fingerprint: root.root_fingerprint(),
                vault_revision: 1,
            },
            ciphertext: [3; VAULT_CIPHERTEXT_SIZE],
        };
        let bytes = cbor::to_vec(&fixture).unwrap();
        assert!(AdminVaultEnvelope::from_bytes(&bytes).is_ok());
        let invalid = |bytes: &[u8]| {
            assert_eq!(
                AdminVaultEnvelope::from_bytes(bytes).err(),
                Some(CryptoError::InvalidEncoding)
            )
        };
        invalid(&[0; MAX_ENVELOPE_SIZE + 1]);
        invalid(&bytes[..bytes.len() - 1]);
        invalid(&[&bytes[..], &[0]].concat());
        invalid(&[&[0xc0], &bytes[..]].concat());
        invalid(&[0xa2, 0x61, b'a', 0x01, 0x61, b'a', 0x02]);
        let mut salt_encoding = [1; 17];
        salt_encoding[0] = 0x50;
        let salt = bytes
            .windows(17)
            .position(|window| window == salt_encoding)
            .unwrap();
        let mut wrong_salt_type = bytes.clone();
        wrong_salt_type[salt] = 0x90;
        invalid(&wrong_salt_type);
        fixture.header.kdf.memory_kib = u32::MAX;
        let unsupported = |wire: &VaultWire| {
            assert_eq!(
                AdminVaultEnvelope::from_bytes(&cbor::to_vec(wire).unwrap()).err(),
                Some(CryptoError::Unsupported)
            )
        };
        unsupported(&fixture);
        fixture.header.kdf.memory_kib = KDF_MEMORY_KIB / 2;
        unsupported(&fixture);
        fixture.header.kdf = VaultKdf::v1();
        fixture.header.kdf.parallelism = 1;
        unsupported(&fixture);
        fixture.header.kdf = VaultKdf::v1();
        fixture.header.kdf.profile = 2;
        unsupported(&fixture);
        fixture.header.kdf = VaultKdf::v1();
        fixture.header.version = 2;
        unsupported(&fixture);
    }

    #[test]
    fn header_changes_fail_aead_even_if_the_changed_ciphertext_digest_is_expected() {
        let root = AdminRoot::from_entropy(&[9; 32]).unwrap();
        let sealed = AdminVaultEnvelope::seal(&root, PASSWORD, DOMAIN, 1, 1).unwrap();
        let device = device();
        let current = authorization(&sealed, &root, &device);
        let (_, enrollment) = sealed.unlock_for_remembering(&current, PASSWORD).unwrap();
        let bytes = sealed.to_bytes().unwrap();
        let original_aad = sealed.0.header.aad().unwrap();
        for index in 0..6 {
            let mut changed = AdminVaultEnvelope::from_bytes(&bytes).unwrap();
            let header = &mut changed.0.header;
            match index {
                0 => header.salt[0] ^= 1,
                1 => header.nonce[0] ^= 1,
                2 => header.trust_domain_id.push('x'),
                3 => header.root_generation += 1,
                4 => header.vault_revision += 1,
                5 => header.root_fingerprint = root_fingerprint(&[15; 32], &[16; 32]),
                _ => unreachable!(),
            }
            let header = &changed.0.header;
            assert_ne!(header.aad().unwrap(), original_aad);
            let (sign_pub, recipient_pub) = if index == 5 {
                ([15; 32], [16; 32])
            } else {
                (root.signing_public_key(), root.recipient_public_key())
            };
            let authorization = AdminUnlockAuthorization::new(
                &header.trust_domain_id,
                header.root_generation,
                header.vault_revision,
                changed.digest().unwrap(),
                sign_pub,
                recipient_pub,
                &device,
            );
            assert_eq!(
                changed.unlock_cached(&authorization, &enrollment.key).err(),
                Some(CryptoError::Locked)
            );
        }
        let mut changed = AdminVaultEnvelope::from_bytes(&bytes).unwrap();
        changed.0.ciphertext[0] ^= 1;
        assert_eq!(
            changed.check_authorization(&current).err(),
            Some(CryptoError::Locked)
        );
        let matching_digest = authorization(&changed, &root, &device);
        assert_eq!(
            changed
                .unlock_cached(&matching_digest, &enrollment.key)
                .err(),
            Some(CryptoError::Locked)
        );
    }
}
