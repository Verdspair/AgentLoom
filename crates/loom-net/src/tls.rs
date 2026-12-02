use crate::error::{NetError, Result};
use chrono::{Datelike, Days, Utc};
use loom_crypto::{
    cbor,
    device::{DeviceId, DeviceIdentity, DevicePublicKeys, verify_signature},
    policy::PolicyStore,
};
use rcgen::{
    CertificateParams, DistinguishedName as CertificateName, DnType, ExtendedKeyUsagePurpose,
    KeyPair, KeyUsagePurpose, PKCS_ED25519, date_time_ymd,
};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error,
    ProtocolVersion, RootCertStore, ServerConfig, SignatureScheme,
    client::{
        Resumption,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        verify_server_cert_signed_by_trust_anchor, verify_server_name,
    },
    crypto::{CryptoProvider, ring, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    server::{
        ParsedCertificate, WebPkiClientVerifier,
        danger::{ClientCertVerified, ClientCertVerifier},
    },
    sign::{CertifiedKey, SingleCertAndKey},
    version::TLS13,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{Arc, RwLock},
};
use tokio::sync::watch;

pub type SpkiPin = [u8; 32];
const BINDING_DOMAIN: &[u8] = b"agentloom/tls/peer-control/spki-binding/v1";
pub(crate) const CONTROL_ALPN: &[u8] = b"agentloom-control/1";
pub(crate) const ENROLLMENT_ALPN: &[u8] = b"agentloom-enrollment/1";
const PEER_NAME: &str = "loom-peer.invalid";

#[derive(Clone)]
pub struct TlsIdentity {
    key: Arc<CertifiedKey>,
    pin: SpkiPin,
}

impl TlsIdentity {
    pub fn generate() -> Result<Self> {
        let key = KeyPair::generate_for(&PKCS_ED25519).map_err(|_| NetError::Unavailable)?;
        Self::generate_with_key(&key)
    }

    pub fn generate_with_key(key: &KeyPair) -> Result<Self> {
        let today = Utc::now().date_naive();
        let from = today.pred_opt().ok_or(NetError::Unavailable)?;
        let until = today
            .checked_add_days(Days::new(180))
            .ok_or(NetError::Unavailable)?;
        let mut params = CertificateParams::new(vec![PEER_NAME.to_owned()])
            .map_err(|_| NetError::Invalid("TLS certificate parameters"))?;
        let mut subject = CertificateName::new();
        subject.push(DnType::CommonName, "AgentLoom Device");
        params.distinguished_name = subject;
        params.not_before = date_time_ymd(from.year(), from.month() as u8, from.day() as u8);
        params.not_after = date_time_ymd(until.year(), until.month() as u8, until.day() as u8);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ClientAuth,
            ExtendedKeyUsagePurpose::ServerAuth,
        ];
        let cert = params
            .self_signed(key)
            .map_err(|_| NetError::Invalid("TLS certificate signing key"))?;
        Self::from_der(
            cert.der().clone(),
            PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )
    }

    pub fn from_der(cert: CertificateDer<'static>, key: PrivateKeyDer<'static>) -> Result<Self> {
        let pin = spki_pin(&cert)?;
        let certified = CertifiedKey::from_der(vec![cert], key, &ring::default_provider())?;
        Ok(Self {
            key: Arc::new(certified),
            pin,
        })
    }

    pub fn pin(&self) -> SpkiPin {
        self.pin
    }

    pub fn certificate(&self) -> &CertificateDer<'static> {
        &self.key.cert[0]
    }

    pub fn binding(&self, identity: &DeviceIdentity, key_epoch: u64) -> Result<TlsKeyBinding> {
        TlsKeyBinding::sign(identity, self.pin, key_epoch)
    }

    pub(crate) fn client_config(
        &self,
        registry: Arc<PinRegistry>,
        peer: DeviceId,
    ) -> Result<ClientConfig> {
        if registry.peer_pin(&peer).is_none() {
            return Err(NetError::Authentication);
        }
        self.build_client_config(ServerTrust::Paired { registry, peer }, CONTROL_ALPN)
    }

    pub(crate) fn enrollment_client_config(
        &self,
        expected_pin: Option<SpkiPin>,
    ) -> Result<ClientConfig> {
        self.build_client_config(ServerTrust::Enrollment(expected_pin), ENROLLMENT_ALPN)
    }

    fn build_client_config(&self, trust: ServerTrust, protocol: &[u8]) -> Result<ClientConfig> {
        let provider = Arc::new(ring::default_provider());
        let mut config = ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(PinnedServer { trust, provider }))
            .with_client_cert_resolver(Arc::new(SingleCertAndKey::from(self.key.clone())));
        config.resumption = Resumption::disabled();
        config.enable_early_data = false;
        config.enable_sni = false;
        config.alpn_protocols = vec![protocol.to_vec()];
        Ok(config)
    }

    pub(crate) fn server_config(&self, registry: Arc<PinRegistry>) -> Result<ServerConfig> {
        self.build_server_config(Some(registry), CONTROL_ALPN)
    }

    pub(crate) fn enrollment_server_config(&self) -> Result<ServerConfig> {
        self.build_server_config(None, ENROLLMENT_ALPN)
    }

    fn build_server_config(
        &self,
        registry: Option<Arc<PinRegistry>>,
        protocol: &[u8],
    ) -> Result<ServerConfig> {
        let provider = Arc::new(ring::default_provider());
        let mut config = ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&TLS13])?
            .with_client_cert_verifier(Arc::new(PinnedClient { registry, provider }))
            .with_cert_resolver(Arc::new(SingleCertAndKey::from(self.key.clone())));
        config.max_early_data_size = 0;
        config.send_tls13_tickets = 0;
        config.alpn_protocols = vec![protocol.to_vec()];
        Ok(config)
    }
}

pub fn spki_pin(certificate: &CertificateDer<'_>) -> Result<SpkiPin> {
    Ok(cert_pin(&ParsedCertificate::try_from(certificate)?))
}

fn cert_pin(parsed: &ParsedCertificate<'_>) -> SpkiPin {
    Sha256::digest(parsed.subject_public_key_info().as_ref()).into()
}

pub(crate) fn server_name() -> Result<ServerName<'static>> {
    ServerName::try_from(PEER_NAME).map_err(|_| NetError::Invalid("TLS name"))
}

pub(crate) fn validate_protocol(
    version: Option<ProtocolVersion>,
    alpn: Option<&[u8]>,
    expected: &[u8],
) -> Result<()> {
    if version == Some(ProtocolVersion::TLSv1_3) && alpn == Some(expected) {
        Ok(())
    } else {
        Err(NetError::Authentication)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TlsKeyBinding {
    pub device_id: DeviceId,
    pub pin: SpkiPin,
    pub key_epoch: u64,
    pub signature: Vec<u8>,
}

impl TlsKeyBinding {
    pub fn sign(identity: &DeviceIdentity, pin: SpkiPin, key_epoch: u64) -> Result<Self> {
        let mut binding = Self {
            device_id: identity.id().clone(),
            pin,
            key_epoch,
            signature: Vec::new(),
        };
        binding.signature = identity.sign(&binding.signing_bytes()?);
        Ok(binding)
    }

    pub fn verify(&self, authorized_keys: &DevicePublicKeys) -> Result<()> {
        authorized_keys.validate()?;
        if self.device_id != authorized_keys.id() {
            return Err(NetError::Authentication);
        }
        verify_signature(
            &authorized_keys.sign_pub,
            &self.signing_bytes()?,
            &self.signature,
        )
        .map_err(|_| NetError::Authentication)
    }

    fn signing_bytes(&self) -> Result<Vec<u8>> {
        if self.key_epoch == 0 || self.pin == [0; 32] {
            return Err(NetError::Invalid("TLS key binding"));
        }
        Ok(cbor::signing_bytes(
            BINDING_DOMAIN,
            &(&self.device_id, self.pin, self.key_epoch),
        )?)
    }
}

#[derive(Clone, Copy, Debug)]
struct PinState {
    epoch: u64,
    pin: Option<SpkiPin>,
}

#[derive(Debug)]
pub struct PinRegistry {
    records: RwLock<BTreeMap<DeviceId, PinState>>,
    changes: watch::Sender<()>,
}

impl Default for PinRegistry {
    fn default() -> Self {
        Self {
            records: RwLock::default(),
            changes: watch::channel(()).0,
        }
    }
}

impl PinRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn authorize_policy(&self, binding: &TlsKeyBinding, policy: &PolicyStore) -> Result<()> {
        let record = policy
            .authorize_device(&binding.device_id)
            .map_err(|_| NetError::PolicyDenied)?;
        self.authorize(binding, &record.public_keys)
    }

    pub fn authorize(
        &self,
        binding: &TlsKeyBinding,
        authorized_keys: &DevicePublicKeys,
    ) -> Result<()> {
        binding.verify(authorized_keys)?;
        let mut records = self.records.write().map_err(|_| NetError::Unavailable)?;
        if let Some(record) = records.get(&binding.device_id) {
            if record.epoch == binding.key_epoch && record.pin == Some(binding.pin) {
                return Ok(());
            }
            if record.epoch >= binding.key_epoch {
                return Err(NetError::Replay);
            }
        }
        if records.iter().any(|(device_id, record)| {
            device_id != &binding.device_id && record.pin == Some(binding.pin)
        }) {
            return Err(NetError::Conflict);
        }
        records.insert(
            binding.device_id.clone(),
            PinState {
                epoch: binding.key_epoch,
                pin: Some(binding.pin),
            },
        );
        self.changes.send_replace(());
        Ok(())
    }

    pub fn revoke(&self, device_id: &DeviceId) -> Result<()> {
        let mut records = self.records.write().map_err(|_| NetError::Unavailable)?;
        let record = records.get_mut(device_id).ok_or(NetError::Authentication)?;
        if record.pin.take().is_some() {
            self.changes.send_replace(());
        }
        Ok(())
    }

    pub fn peer_pin(&self, peer: &DeviceId) -> Option<SpkiPin> {
        self.records.read().ok()?.get(peer)?.pin
    }

    pub(crate) fn peer_for_pin(&self, pin: &SpkiPin) -> Option<DeviceId> {
        self.records
            .read()
            .ok()?
            .iter()
            .find_map(|(device, record)| (record.pin.as_ref() == Some(pin)).then(|| device.clone()))
    }

    pub(crate) fn changes(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }
}

#[derive(Debug)]
enum ServerTrust {
    Paired {
        registry: Arc<PinRegistry>,
        peer: DeviceId,
    },
    Enrollment(Option<SpkiPin>),
}

impl ServerTrust {
    fn permits(&self, pin: SpkiPin) -> bool {
        match self {
            Self::Paired { registry, peer } => registry.peer_pin(peer) == Some(pin),
            Self::Enrollment(expected) => expected.is_none_or(|expected| expected == pin),
        }
    }
}

#[derive(Debug)]
struct PinnedServer {
    trust: ServerTrust,
    provider: Arc<CryptoProvider>,
}

#[derive(Debug)]
struct PinnedClient {
    registry: Option<Arc<PinRegistry>>,
    provider: Arc<CryptoProvider>,
}

fn certificate_anchor(
    cert: &CertificateDer<'_>,
    intermediates: &[CertificateDer<'_>],
) -> std::result::Result<RootCertStore, Error> {
    if !intermediates.is_empty() {
        return Err(Error::InvalidCertificate(CertificateError::UnknownIssuer));
    }
    let mut roots = RootCertStore::empty();
    roots.add(cert.clone())?;
    Ok(roots)
}

impl ServerCertVerifier for PinnedServer {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, Error> {
        let parsed = ParsedCertificate::try_from(cert)?;
        if !ocsp.is_empty() || !self.trust.permits(cert_pin(&parsed)) {
            return Err(Error::InvalidCertificate(CertificateError::UnknownIssuer));
        }
        let roots = certificate_anchor(cert, intermediates)?;
        verify_server_cert_signed_by_trust_anchor(
            &parsed,
            &roots,
            &[],
            now,
            self.provider.signature_verification_algorithms.all,
        )?;
        verify_server_name(&parsed, name)?;
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _sig: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        Err(Error::InvalidCertificate(CertificateError::BadSignature))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(
            message,
            cert,
            sig,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

impl ClientCertVerifier for PinnedClient {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        cert: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> std::result::Result<ClientCertVerified, Error> {
        let parsed = ParsedCertificate::try_from(cert)?;
        if self
            .registry
            .as_ref()
            .is_some_and(|registry| registry.peer_for_pin(&cert_pin(&parsed)).is_none())
        {
            return Err(Error::InvalidCertificate(CertificateError::UnknownIssuer));
        }
        let roots = certificate_anchor(cert, intermediates)?;
        WebPkiClientVerifier::builder_with_provider(Arc::new(roots), self.provider.clone())
            .build()
            .map_err(|_| Error::InvalidCertificate(CertificateError::UnknownIssuer))?
            .verify_client_cert(cert, &[], now)
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _sig: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        Err(Error::InvalidCertificate(CertificateError::BadSignature))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(
            message,
            cert,
            sig,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}
