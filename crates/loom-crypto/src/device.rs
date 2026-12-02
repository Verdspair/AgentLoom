use crate::{CryptoError, Result, cbor};
use curve25519_dalek::{
    edwards::{CompressedEdwardsY, EdwardsPoint},
    montgomery::MontgomeryPoint,
    scalar::{Scalar, clamp_integer},
    traits::IsIdentity,
};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Deserializer, Serialize, de};
use sha2::{Digest, Sha512};
use std::{fmt, str::FromStr};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::{ZeroizeOnDrop, Zeroizing};

const ID_DOMAIN: &[u8] = b"agentloom/device-id/v1";
const CHALLENGE_DOMAIN: &[u8] = b"agentloom/device-prove/signing/v1";
const RECIPIENT_PROOF_DOMAIN: &[u8] = b"agentloom/device-prove/recipient/v1";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct DeviceId(String);

impl DeviceId {
    pub fn from_public_keys(keys: &DevicePublicKeys) -> Self {
        let mut public_keys = [0; 64];
        public_keys[..32].copy_from_slice(&keys.sign_pub);
        public_keys[32..].copy_from_slice(&keys.recipient_pub);
        Self(format!(
            "dev-{}",
            hex::encode(cbor::domain_hash(ID_DOMAIN, &public_keys))
        ))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for DeviceId {
    type Err = CryptoError;

    fn from_str(value: &str) -> Result<Self> {
        let digest = value
            .strip_prefix("dev-")
            .ok_or(CryptoError::InvalidInput)?;
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(CryptoError::InvalidInput);
        }
        Ok(Self(value.to_owned()))
    }
}

impl<'de> Deserialize<'de> for DeviceId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DevicePublicKeys {
    pub sign_pub: [u8; 32],
    pub recipient_pub: [u8; 32],
}

impl DevicePublicKeys {
    pub fn id(&self) -> DeviceId {
        DeviceId::from_public_keys(self)
    }

    pub fn validate(&self) -> Result<()> {
        signing_key(&self.sign_pub)?;
        validate_recipient_pub(&self.recipient_pub)?;
        if self.sign_pub == self.recipient_pub {
            return Err(CryptoError::Authentication);
        }
        Ok(())
    }

    pub fn verify(&self) -> Result<()> {
        self.validate()
    }
}

#[derive(ZeroizeOnDrop)]
pub struct DeviceIdentity {
    signing: SigningKey,
    recipient: StaticSecret,
    #[zeroize(skip)]
    public: DevicePublicKeys,
    #[zeroize(skip)]
    id: DeviceId,
}

impl DeviceIdentity {
    pub fn generate() -> Result<Self> {
        let signing = random_secret()?;
        let recipient = random_secret()?;
        Self::from_secret_seeds(&signing, &recipient)
    }

    pub fn from_secret_seeds(signing: &[u8; 32], recipient: &[u8; 32]) -> Result<Self> {
        if signing == recipient {
            return Err(CryptoError::InvalidInput);
        }
        let signing = SigningKey::from_bytes(signing);
        let recipient = StaticSecret::from(*recipient);
        let public = public_keys(&signing, &recipient);
        public.validate()?;
        let id = public.id();
        Ok(Self {
            signing,
            recipient,
            public,
            id,
        })
    }

    pub fn id(&self) -> &DeviceId {
        &self.id
    }

    pub fn public_keys(&self) -> &DevicePublicKeys {
        &self.public
    }

    pub fn sign(&self, bytes: &[u8]) -> Vec<u8> {
        self.signing.sign(bytes).to_bytes().to_vec()
    }

    pub fn prove(&self, challenge: &DeviceChallenge) -> Result<DeviceProof> {
        prove(challenge, &self.signing, &self.recipient)
    }

    pub(crate) fn shared_secret(&self, public_key: &[u8; 32]) -> Result<Zeroizing<[u8; 32]>> {
        validate_recipient_pub(public_key)?;
        let shared_secret = self.recipient.diffie_hellman(&PublicKey::from(*public_key));
        if !shared_secret.was_contributory() {
            return Err(CryptoError::Authentication);
        }
        Ok(Zeroizing::new(shared_secret.to_bytes()))
    }
}

fn public_keys(signing: &SigningKey, recipient: &StaticSecret) -> DevicePublicKeys {
    DevicePublicKeys {
        sign_pub: signing.verifying_key().to_bytes(),
        recipient_pub: PublicKey::from(recipient).to_bytes(),
    }
}

fn signing_key(public_key: &[u8; 32]) -> Result<VerifyingKey> {
    let point = CompressedEdwardsY(*public_key)
        .decompress()
        .ok_or(CryptoError::Authentication)?;
    if point.compress().as_bytes() != public_key || point.is_identity() || !point.is_torsion_free()
    {
        return Err(CryptoError::Authentication);
    }
    VerifyingKey::from_bytes(public_key).map_err(|_| CryptoError::Authentication)
}

fn recipient_point(public_key: &[u8; 32], sign: u8) -> Result<EdwardsPoint> {
    if sign > 1 {
        return Err(CryptoError::Authentication);
    }
    let point = MontgomeryPoint(*public_key)
        .to_edwards(sign)
        .ok_or(CryptoError::Authentication)?;
    if point.to_montgomery().as_bytes() != public_key
        || point.is_identity()
        || !point.is_torsion_free()
    {
        return Err(CryptoError::Authentication);
    }
    Ok(point)
}

pub(crate) fn validate_recipient_pub(public_key: &[u8; 32]) -> Result<()> {
    recipient_point(public_key, 0).map(|_| ())
}

pub fn verify_signature(public_key: &[u8; 32], bytes: &[u8], signature: &[u8]) -> Result<()> {
    let signature = Signature::from_slice(signature).map_err(|_| CryptoError::Authentication)?;
    signing_key(public_key)?
        .verify_strict(bytes, &signature)
        .map_err(|_| CryptoError::Authentication)
}

fn random_secret<const N: usize>() -> Result<Zeroizing<[u8; N]>> {
    let mut bytes = Zeroizing::new([0; N]);
    OsRng
        .try_fill_bytes(&mut *bytes)
        .map_err(|_| CryptoError::Entropy)?;
    Ok(bytes)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeviceChallenge {
    pub version: u8,
    pub trust_domain_id: String,
    pub device_id: DeviceId,
    pub purpose: String,
    pub role: String,
    pub policy_head: [u8; 32],
    pub nonce: [u8; 32],
}

impl DeviceChallenge {
    pub fn random(
        trust_domain_id: &str,
        device_id: DeviceId,
        purpose: &str,
        role: &str,
        policy_head: [u8; 32],
    ) -> Result<Self> {
        let challenge = Self {
            version: 1,
            trust_domain_id: trust_domain_id.to_owned(),
            device_id,
            purpose: purpose.to_owned(),
            role: role.to_owned(),
            policy_head,
            nonce: *random_secret()?,
        };
        challenge.validate()?;
        Ok(challenge)
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != 1 {
            return Err(CryptoError::Unsupported);
        }
        if self.nonce == [0; 32]
            || [&self.trust_domain_id, &self.purpose, &self.role]
                .iter()
                .any(|field| {
                    field.is_empty() || field.len() > 256 || field.chars().any(char::is_control)
                })
        {
            return Err(CryptoError::InvalidInput);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeviceProof {
    signature: Vec<u8>,
    recipient_sign: u8,
    commitment: [u8; 32],
    response: [u8; 32],
}

impl DeviceProof {
    pub fn verify(&self, challenge: &DeviceChallenge, keys: &DevicePublicKeys) -> Result<()> {
        challenge.validate()?;
        if keys.id() != challenge.device_id || keys.sign_pub == keys.recipient_pub {
            return Err(CryptoError::Authentication);
        }
        let payload = cbor::signing_bytes(CHALLENGE_DOMAIN, &(challenge, keys))?;
        verify_signature(&keys.sign_pub, &payload, &self.signature)?;
        let public = recipient_point(&keys.recipient_pub, self.recipient_sign)?;
        let commitment = CompressedEdwardsY(self.commitment)
            .decompress()
            .ok_or(CryptoError::Authentication)?;
        if commitment.compress().to_bytes() != self.commitment
            || commitment.is_identity()
            || !commitment.is_torsion_free()
        {
            return Err(CryptoError::Authentication);
        }
        let response = Option::<Scalar>::from(Scalar::from_canonical_bytes(self.response))
            .ok_or(CryptoError::Authentication)?;
        let challenge =
            recipient_challenge(challenge, keys, self.recipient_sign, &self.commitment)?;
        if EdwardsPoint::mul_base(&response) != commitment + challenge * public {
            return Err(CryptoError::Authentication);
        }
        Ok(())
    }
}

pub(crate) fn prove_secret_keys(
    challenge: &DeviceChallenge,
    signing_seed: &[u8; 32],
    recipient_seed: &[u8; 32],
) -> Result<DeviceProof> {
    prove(
        challenge,
        &SigningKey::from_bytes(signing_seed),
        &StaticSecret::from(*recipient_seed),
    )
}

fn prove(
    challenge: &DeviceChallenge,
    signing: &SigningKey,
    recipient: &StaticSecret,
) -> Result<DeviceProof> {
    let keys = public_keys(signing, recipient);
    challenge.validate()?;
    if challenge.device_id != keys.id() {
        return Err(CryptoError::Authentication);
    }
    let signing_data = cbor::signing_bytes(CHALLENGE_DOMAIN, &(challenge, &keys))?;
    let signature = signing.sign(&signing_data).to_bytes().to_vec();
    let scalar = Zeroizing::new(Scalar::from_bytes_mod_order(clamp_integer(
        *recipient.as_bytes(),
    )));
    let public = EdwardsPoint::mul_base(&scalar);
    let recipient_sign = public.compress().as_bytes()[31] >> 7;
    let entropy = random_secret()?;
    let nonce = Zeroizing::new(Scalar::from_bytes_mod_order_wide(&entropy));
    if *nonce == Scalar::ZERO {
        return Err(CryptoError::Entropy);
    }
    let commitment = EdwardsPoint::mul_base(&nonce).compress().to_bytes();
    let challenge = recipient_challenge(challenge, &keys, recipient_sign, &commitment)?;
    let product = Zeroizing::new(std::ops::Mul::mul(&challenge, &*scalar));
    let response = std::ops::Add::add(&*nonce, &*product).to_bytes();
    Ok(DeviceProof {
        signature,
        recipient_sign,
        commitment,
        response,
    })
}

fn recipient_challenge(
    challenge: &DeviceChallenge,
    keys: &DevicePublicKeys,
    recipient_sign: u8,
    commitment: &[u8; 32],
) -> Result<Scalar> {
    let bytes = cbor::signing_bytes(
        RECIPIENT_PROOF_DOMAIN,
        &(challenge, keys, recipient_sign, commitment),
    )?;
    Ok(Scalar::from_bytes_mod_order_wide(
        &Sha512::digest(bytes).into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> DeviceIdentity {
        DeviceIdentity::from_secret_seeds(&[11; 32], &[29; 32]).unwrap()
    }

    #[test]
    fn stable_id_and_separate_keys() {
        let device = device();
        assert_eq!(device.id(), &device.public_keys().id());
        assert_eq!(
            device.id().as_str().parse::<DeviceId>().unwrap(),
            *device.id()
        );
        assert_eq!(
            cbor::from_slice_exact::<DeviceId>(&cbor::to_vec(device.id()).unwrap()).unwrap(),
            *device.id()
        );
        for other in [
            DeviceIdentity::from_secret_seeds(&[12; 32], &[29; 32]).unwrap(),
            DeviceIdentity::from_secret_seeds(&[11; 32], &[30; 32]).unwrap(),
        ] {
            assert_ne!(device.id(), other.id());
        }
        assert!("dev-AA".parse::<DeviceId>().is_err());
        assert!(DeviceIdentity::from_secret_seeds(&[11; 32], &[11; 32]).is_err());
    }

    #[test]
    fn verifies_device_signature_and_checks_weak_keys() {
        let device = device();
        let signature = device.sign(b"synthetic packet");
        assert_eq!(
            verify_signature(&device.public.sign_pub, b"synthetic packet", &signature),
            Ok(())
        );
        assert_eq!(
            verify_signature(&device.public.sign_pub, b"different packet", &signature),
            Err(CryptoError::Authentication)
        );
        assert_eq!(
            verify_signature(&[0; 32], b"synthetic packet", &signature),
            Err(CryptoError::Authentication)
        );
        assert_eq!(
            verify_signature(
                &device.public.sign_pub,
                b"synthetic packet",
                &signature[..63]
            ),
            Err(CryptoError::Authentication)
        );
        assert_eq!(
            device.shared_secret(&[0; 32]).unwrap_err(),
            CryptoError::Authentication
        );
    }

    #[test]
    fn proof_binds_both_keys_and_entire_challenge() {
        let device = device();
        let challenge = DeviceChallenge::random(
            "domain-demo",
            device.id().clone(),
            "enroll",
            "member",
            [23; 32],
        )
        .unwrap();
        let proof = device.prove(&challenge).unwrap();
        assert_eq!(proof.verify(&challenge, device.public_keys()), Ok(()));
        assert_eq!(
            proof.verify(
                &DeviceChallenge::random(
                    "domain-demo",
                    device.id().clone(),
                    "enroll",
                    "member",
                    [23; 32]
                )
                .unwrap(),
                device.public_keys()
            ),
            Err(CryptoError::Authentication)
        );
        let mut modified = challenge.clone();
        modified.role = "owner".to_owned();
        assert_eq!(
            proof.verify(&modified, device.public_keys()),
            Err(CryptoError::Authentication)
        );
        let another = DeviceIdentity::generate().unwrap();
        assert_eq!(
            proof.verify(&challenge, another.public_keys()),
            Err(CryptoError::Authentication)
        );
        let mut forged = proof.clone();
        forged.response[0] ^= 1;
        assert_eq!(
            forged.verify(&challenge, device.public_keys()),
            Err(CryptoError::Authentication)
        );
        forged = proof.clone();
        forged.recipient_sign ^= 1;
        assert_eq!(
            forged.verify(&challenge, device.public_keys()),
            Err(CryptoError::Authentication)
        );
        assert_eq!(
            cbor::from_slice_exact::<DeviceProof>(&cbor::to_vec(&proof).unwrap()).unwrap(),
            proof
        );
        assert_eq!(
            device
                .shared_secret(&another.public.recipient_pub)
                .unwrap()
                .as_slice(),
            another
                .shared_secret(&device.public.recipient_pub)
                .unwrap()
                .as_slice()
        );
    }
}
