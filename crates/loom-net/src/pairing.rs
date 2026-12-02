use crate::{
    error::{NetError, Result},
    provider::EndpointHint,
    syncthing::SyncthingDeviceId,
    tls::{SpkiPin, TlsKeyBinding},
};
use curve25519_dalek::{edwards::CompressedEdwardsY, traits::IsIdentity};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use loom_crypto::{
    cbor,
    device::{DeviceId, DeviceIdentity, DevicePublicKeys, verify_signature},
};
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::{
    collections::BTreeSet,
    fmt,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use zeroize::{ZeroizeOnDrop, Zeroizing};

pub const PAIRING_VERSION: u8 = 1;
pub const MIN_PAIRING_DURATION: Duration = Duration::from_secs(120);
pub const MAX_PAIRING_DURATION: Duration = Duration::from_secs(300);
pub const MAX_PAIRING_ATTEMPTS: u8 = 5;
pub const MAX_PAIRING_RESUMES: u32 = 8;
pub const PAIRING_TLS_EXPORTER_LABEL: &[u8] = b"EXPORTER-AgentLoom-Pairing-v1";
const MAX_HINTS: usize = 16;
const SHORT_CODE_LIMIT: u32 = 100_000_000;
const ENROLLMENT_DOMAIN: &[u8] = b"agentloom/pairing/enrollment/v1";
const CONTEXT_DOMAIN: &[u8] = b"agentloom/pairing/context/v1";
const SPAKE_DOMAIN: &[u8] = b"agentloom/pairing/spake2-0.4-edwards25519-legacy/v1";
const QR_DOMAIN: &[u8] = b"agentloom/pairing/qr/v1";
const CONFIRMATION_DOMAIN: &[u8] = b"agentloom/pairing/key-confirmation/v1";
const RESUME_DOMAIN: &[u8] = b"agentloom/pairing/resume/v1";
const SYNCTHING_DOMAIN: &[u8] = b"agentloom/syncthing/device-binding/v1";

type HmacSha256 = Hmac<Sha256>;
pub type InvitationId = [u8; 16];
pub type PairingSessionId = [u8; 32];
pub type PairingConfirmationTag = [u8; 32];

pub use loom_crypto::policy::WorkspaceRole as PairingRole;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairingScope {
    pub workspace_id: String,
    pub role: PairingRole,
}

impl PairingScope {
    fn validate(&self) -> Result<()> {
        validate_label(&self.workspace_id, "pairing workspace")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairingPeer {
    pub public_keys: DevicePublicKeys,
    pub tls_binding: TlsKeyBinding,
}

impl PairingPeer {
    pub fn new(identity: &DeviceIdentity, tls_binding: TlsKeyBinding) -> Result<Self> {
        let peer = Self {
            public_keys: *identity.public_keys(),
            tls_binding,
        };
        peer.validate()?;
        Ok(peer)
    }

    pub fn device_id(&self) -> &DeviceId {
        &self.tls_binding.device_id
    }

    fn validate(&self) -> Result<()> {
        self.tls_binding.verify(&self.public_keys)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairingOffer {
    pub version: u8,
    pub invitation_id: InvitationId,
    pub expires_at_unix_ms: i64,
    pub inviter: PairingPeer,
    pub scope: PairingScope,
    pub endpoint_hints: Vec<EndpointHint>,
}

impl PairingOffer {
    fn validate(&self) -> Result<()> {
        if self.version != PAIRING_VERSION
            || self.invitation_id == [0; 16]
            || self.expires_at_unix_ms <= 0
            || self.endpoint_hints.len() > MAX_HINTS
            || self.endpoint_hints.iter().any(|hint| {
                let address = hint.address;
                address.port() == 0 || address.ip().is_unspecified() || address.ip().is_multicast()
            })
        {
            return Err(NetError::Invalid("pairing offer"));
        }
        self.scope.validate()?;
        self.inviter.validate()
    }

    pub fn inviter_pin(&self) -> SpkiPin {
        self.inviter.tls_binding.pin
    }
}

#[derive(Serialize, Deserialize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub struct QrInvitation {
    #[zeroize(skip)]
    pub offer: PairingOffer,
    capability: [u8; 16],
}

impl fmt::Debug for QrInvitation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("QrInvitation")
            .field("offer", &self.offer)
            .finish_non_exhaustive()
    }
}

impl QrInvitation {
    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        Ok(Zeroizing::new(cbor::to_vec(self)?))
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > 4096 {
            return Err(NetError::Invalid("pairing QR"));
        }
        let invitation: Self = cbor::from_slice_exact(bytes)?;
        invitation.offer.validate()?;
        if invitation.capability == [0; 16] {
            return Err(NetError::Invalid("pairing QR capability"));
        }
        Ok(invitation)
    }

    pub fn begin(
        &self,
        session: PairingSessionId,
        observed_inviter_pin: SpkiPin,
        joiner: PairingPeer,
        identity: &DeviceIdentity,
    ) -> Result<(QrJoiner, QrRedemption)> {
        let context = PairingContext::new(&self.offer, session, joiner)?;
        if observed_inviter_pin != self.offer.inviter_pin() {
            return Err(NetError::Authentication);
        }
        let enrollment = EnrollmentProof::sign(&context, identity)?;
        let binding = context.binding(QR_DOMAIN)?;
        let qr = ConfirmationKeys::derive(&self.capability, &binding)?;
        let tag = qr.tag(ProtocolRole::Joiner, &binding)?;
        Ok((QrJoiner { context, qr }, QrRedemption { enrollment, tag }))
    }
}

#[derive(ZeroizeOnDrop)]
pub struct ShortCode([u8; 8]);

impl ShortCode {
    fn random() -> Result<Self> {
        let ceiling = u32::MAX - u32::MAX % SHORT_CODE_LIMIT;
        let mut entropy = Zeroizing::new([0; 4]);
        let mut remainder = loop {
            OsRng
                .try_fill_bytes(entropy.as_mut())
                .map_err(|_| NetError::Unavailable)?;
            let candidate = u32::from_le_bytes(*entropy);
            if candidate < ceiling {
                break candidate % SHORT_CODE_LIMIT;
            }
        };
        let mut digits = [b'0'; 8];
        for digit in digits.iter_mut().rev() {
            *digit += (remainder % 10) as u8;
            remainder /= 10;
        }
        Ok(Self(digits))
    }

    pub fn parse(code: &str) -> Result<Self> {
        let digits: [u8; 8] = code
            .as_bytes()
            .try_into()
            .map_err(|_| NetError::Invalid("pairing short code"))?;
        if !digits.iter().all(u8::is_ascii_digit) {
            return Err(NetError::Invalid("pairing short code"));
        }
        Ok(Self(digits))
    }

    pub fn expose(&self) -> &str {
        std::str::from_utf8(&self.0).expect("short code contains only ASCII digits")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairingContext {
    pub version: u8,
    pub invitation_id: InvitationId,
    pub initial_session: PairingSessionId,
    pub expires_at_unix_ms: i64,
    pub inviter: PairingPeer,
    pub joiner: PairingPeer,
    pub scope: PairingScope,
}

impl PairingContext {
    fn new(offer: &PairingOffer, session: PairingSessionId, joiner: PairingPeer) -> Result<Self> {
        offer.validate()?;
        joiner.validate()?;
        if session == [0; 32]
            || joiner.device_id() == offer.inviter.device_id()
            || joiner.tls_binding.pin == offer.inviter_pin()
        {
            return Err(NetError::Authentication);
        }
        Ok(Self {
            version: offer.version,
            invitation_id: offer.invitation_id,
            initial_session: session,
            expires_at_unix_ms: offer.expires_at_unix_ms,
            inviter: offer.inviter.clone(),
            joiner,
            scope: offer.scope.clone(),
        })
    }

    fn binding(&self, protocol: &[u8]) -> Result<[u8; 32]> {
        Ok(cbor::digest(CONTEXT_DOMAIN, &(protocol, self))?)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentProof {
    pub joiner: PairingPeer,
    signature: Vec<u8>,
}

impl EnrollmentProof {
    fn sign(context: &PairingContext, identity: &DeviceIdentity) -> Result<Self> {
        if identity.public_keys() != &context.joiner.public_keys {
            return Err(NetError::Authentication);
        }
        let signature = identity.sign(&cbor::signing_bytes(ENROLLMENT_DOMAIN, context)?);
        Ok(Self {
            joiner: context.joiner.clone(),
            signature,
        })
    }

    fn verify(&self, context: &PairingContext, observed_joiner_pin: SpkiPin) -> Result<()> {
        if self.joiner != context.joiner || observed_joiner_pin != self.joiner.tls_binding.pin {
            return Err(NetError::Authentication);
        }
        verify_signature(
            &self.joiner.public_keys.sign_pub,
            &cbor::signing_bytes(ENROLLMENT_DOMAIN, context)?,
            &self.signature,
        )
        .map_err(|_| NetError::Authentication)
    }
}

#[derive(Clone, Copy)]
enum ProtocolRole {
    Inviter,
    Joiner,
}

impl ProtocolRole {
    fn label(self) -> &'static [u8] {
        match self {
            Self::Inviter => b"inviter",
            Self::Joiner => b"joiner",
        }
    }

    fn spake_prefix(self) -> u8 {
        match self {
            Self::Inviter => b'A',
            Self::Joiner => b'B',
        }
    }
}

struct ConfirmationKeys {
    inviter: Zeroizing<[u8; 32]>,
    joiner: Zeroizing<[u8; 32]>,
}

impl ConfirmationKeys {
    fn derive(secret: &[u8], binding: &[u8; 32]) -> Result<Self> {
        let hkdf = Hkdf::<Sha256>::new(Some(binding), secret);
        let mut keys = Self {
            inviter: Zeroizing::new([0; 32]),
            joiner: Zeroizing::new([0; 32]),
        };
        for (role, key) in [
            (ProtocolRole::Inviter, &mut keys.inviter),
            (ProtocolRole::Joiner, &mut keys.joiner),
        ] {
            let info = cbor::signing_bytes(CONFIRMATION_DOMAIN, &(role.label(), binding))?;
            hkdf.expand(&info, key.as_mut())
                .map_err(|_| NetError::Unavailable)?;
        }
        Ok(keys)
    }

    fn mac(&self, role: ProtocolRole, binding: &[u8; 32]) -> Result<HmacSha256> {
        let key = match role {
            ProtocolRole::Inviter => &self.inviter,
            ProtocolRole::Joiner => &self.joiner,
        };
        let mut mac =
            HmacSha256::new_from_slice(key.as_ref()).map_err(|_| NetError::Unavailable)?;
        mac.update(&cbor::signing_bytes(
            CONFIRMATION_DOMAIN,
            &(role.label(), binding),
        )?);
        Ok(mac)
    }

    fn tag(&self, role: ProtocolRole, binding: &[u8; 32]) -> Result<PairingConfirmationTag> {
        Ok(self.mac(role, binding)?.finalize().into_bytes().into())
    }

    fn verify(
        &self,
        role: ProtocolRole,
        binding: &[u8; 32],
        received: &PairingConfirmationTag,
    ) -> Result<()> {
        self.mac(role, binding)?
            .verify_slice(received)
            .map_err(|_| NetError::Authentication)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QrRedemption {
    pub enrollment: EnrollmentProof,
    pub tag: PairingConfirmationTag,
}

pub struct QrJoiner {
    context: PairingContext,
    qr: ConfirmationKeys,
}

impl QrJoiner {
    pub fn finish(self, inviter_tag: PairingConfirmationTag) -> Result<PairingReview> {
        let binding = self.context.binding(QR_DOMAIN)?;
        self.qr
            .verify(ProtocolRole::Inviter, &binding, &inviter_tag)?;
        Ok(PairingReview::new(self.context, PairingMethod::Qr))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpakeJoinerHello {
    pub enrollment: EnrollmentProof,
    pub element: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpakeInviterHello {
    pub element: [u8; 32],
    pub tag: PairingConfirmationTag,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpakeJoinerFinish {
    pub tag: PairingConfirmationTag,
}

pub struct SpakeJoiner {
    context: PairingContext,
    state: Spake2<Ed25519Group>,
    element: [u8; 32],
}

impl SpakeJoiner {
    pub fn begin(
        offer: &PairingOffer,
        session: PairingSessionId,
        observed_inviter_pin: SpkiPin,
        joiner: PairingPeer,
        identity: &DeviceIdentity,
        code: &ShortCode,
    ) -> Result<(Self, SpakeJoinerHello)> {
        let context = PairingContext::new(offer, session, joiner)?;
        if context.inviter.tls_binding.pin != observed_inviter_pin {
            return Err(NetError::Authentication);
        }
        let enrollment = EnrollmentProof::sign(&context, identity)?;
        let (state, element) = start_spake(ProtocolRole::Joiner, &context, code)?;
        Ok((
            Self {
                context,
                state,
                element,
            },
            SpakeJoinerHello {
                enrollment,
                element,
            },
        ))
    }

    pub fn finish(self, inviter: &SpakeInviterHello) -> Result<(SpakeJoinerFinish, PairingReview)> {
        let binding = spake_binding(&self.context, &inviter.element, &self.element)?;
        let keys = finish_spake(
            self.state,
            ProtocolRole::Inviter,
            &inviter.element,
            &binding,
        )?;
        keys.verify(ProtocolRole::Inviter, &binding, &inviter.tag)?;
        let tag = keys.tag(ProtocolRole::Joiner, &binding)?;
        Ok((
            SpakeJoinerFinish { tag },
            PairingReview::new(self.context, PairingMethod::Spake2Legacy),
        ))
    }
}

fn start_spake(
    role: ProtocolRole,
    context: &PairingContext,
    code: &ShortCode,
) -> Result<(Spake2<Ed25519Group>, [u8; 32])> {
    let binding = context.binding(SPAKE_DOMAIN)?;
    let id_a = Identity::new(&cbor::signing_bytes(
        SPAKE_DOMAIN,
        &(ProtocolRole::Inviter.label(), binding),
    )?);
    let id_b = Identity::new(&cbor::signing_bytes(
        SPAKE_DOMAIN,
        &(ProtocolRole::Joiner.label(), binding),
    )?);
    let password = Password::new(code.0.as_slice());
    let (state, message) = match role {
        ProtocolRole::Inviter => Spake2::start_a(&password, &id_a, &id_b),
        ProtocolRole::Joiner => Spake2::start_b(&password, &id_a, &id_b),
    };
    let element = message[1..].try_into().map_err(|_| NetError::Unavailable)?;
    Ok((state, element))
}

fn spake_binding(
    context: &PairingContext,
    inviter: &[u8; 32],
    joiner: &[u8; 32],
) -> Result<[u8; 32]> {
    Ok(cbor::digest(SPAKE_DOMAIN, &(context, inviter, joiner))?)
}

fn finish_spake(
    state: Spake2<Ed25519Group>,
    peer: ProtocolRole,
    element: &[u8; 32],
    binding: &[u8; 32],
) -> Result<ConfirmationKeys> {
    let point = CompressedEdwardsY(*element)
        .decompress()
        .ok_or(NetError::Authentication)?;
    if point.compress().as_bytes() != element || point.is_identity() || !point.is_torsion_free() {
        return Err(NetError::Authentication);
    }
    let mut message = [0; 33];
    message[0] = peer.spake_prefix();
    message[1..].copy_from_slice(element);
    let secret = Zeroizing::new(
        state
            .finish(&message)
            .map_err(|_| NetError::Authentication)?,
    );
    ConfirmationKeys::derive(secret.as_ref(), binding)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingMethod {
    Qr,
    Spake2Legacy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairingReview {
    pub context: PairingContext,
    pub method: PairingMethod,
    pub active_session: PairingSessionId,
    pub generation: u32,
}

impl PairingReview {
    fn new(context: PairingContext, method: PairingMethod) -> Self {
        Self {
            active_session: context.initial_session,
            generation: 0,
            context,
            method,
        }
    }

    fn resumed(&self, new_session: PairingSessionId) -> Result<Self> {
        if new_session == [0; 32]
            || new_session == self.active_session
            || new_session == self.context.initial_session
        {
            return Err(NetError::Replay);
        }
        if self.generation >= MAX_PAIRING_RESUMES {
            return Err(NetError::RateLimited);
        }
        let generation = self.generation + 1;
        Ok(Self {
            active_session: new_session,
            generation,
            ..self.clone()
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairingResume {
    pub new_session: PairingSessionId,
    signature: Vec<u8>,
}

impl PairingResume {
    pub fn sign(
        previous_review: &PairingReview,
        new_session: PairingSessionId,
        observed_inviter_pin: SpkiPin,
        identity: &DeviceIdentity,
    ) -> Result<(PairingReview, Self)> {
        let context = &previous_review.context;
        if identity.public_keys() != &context.joiner.public_keys
            || observed_inviter_pin != context.inviter.tls_binding.pin
        {
            return Err(NetError::Authentication);
        }
        let next = previous_review.resumed(new_session)?;
        let signature = identity.sign(&Self::signing_bytes(previous_review, &new_session)?);
        Ok((
            next,
            Self {
                new_session,
                signature,
            },
        ))
    }

    fn signing_bytes(
        previous_review: &PairingReview,
        new_session: &PairingSessionId,
    ) -> Result<Vec<u8>> {
        Ok(cbor::signing_bytes(
            RESUME_DOMAIN,
            &(previous_review, new_session),
        )?)
    }
}

pub struct PairingApproval {
    review: PairingReview,
}

impl PairingApproval {
    pub fn review(&self) -> &PairingReview {
        &self.review
    }
}

struct SpakeAttempt {
    context: PairingContext,
    binding: [u8; 32],
    confirmation: ConfirmationKeys,
}

struct OpenWindow {
    capability: Zeroizing<[u8; 16]>,
    code: Option<ShortCode>,
    attempts: u8,
    active_spake: Option<SpakeAttempt>,
}

struct PendingWindow {
    review: PairingReview,
    sessions: BTreeSet<PairingSessionId>,
}

enum WindowState {
    Open(Box<OpenWindow>),
    Pending(Box<PendingWindow>),
    Closed,
}

pub struct PairingWindow {
    offer: PairingOffer,
    deadline: Instant,
    state: WindowState,
}

impl PairingWindow {
    pub fn new(
        inviter: PairingPeer,
        scope: PairingScope,
        endpoint_hints: Vec<EndpointHint>,
        duration: Duration,
    ) -> Result<Self> {
        if !(MIN_PAIRING_DURATION..=MAX_PAIRING_DURATION).contains(&duration) {
            return Err(NetError::Invalid("pairing window duration"));
        }
        let now = Instant::now();
        let duration_ms = i64::try_from(duration.as_millis())
            .map_err(|_| NetError::Invalid("pairing window duration"))?;
        let expires_at_unix_ms = chrono::Utc::now()
            .timestamp_millis()
            .checked_add(duration_ms)
            .ok_or(NetError::Unavailable)?;
        let offer = PairingOffer {
            version: PAIRING_VERSION,
            invitation_id: *random_128()?,
            expires_at_unix_ms,
            inviter,
            scope,
            endpoint_hints,
        };
        offer.validate()?;
        Ok(Self {
            offer,
            deadline: now.checked_add(duration).ok_or(NetError::Unavailable)?,
            state: WindowState::Open(Box::new(OpenWindow {
                capability: random_128()?,
                code: None,
                attempts: 0,
                active_spake: None,
            })),
        })
    }

    pub fn offer(&self) -> &PairingOffer {
        &self.offer
    }

    pub(crate) fn accepts_enrollment(&self) -> bool {
        Instant::now() < self.deadline && !matches!(self.state, WindowState::Closed)
    }

    pub fn qr_invitation(&mut self) -> Result<QrInvitation> {
        let capability = *self.open()?.capability;
        Ok(QrInvitation {
            offer: self.offer.clone(),
            capability,
        })
    }

    pub fn enable_short_code(&mut self) -> Result<&ShortCode> {
        let code = &mut self.open()?.code;
        if code.is_none() {
            *code = Some(ShortCode::random()?);
        }
        code.as_ref().ok_or(NetError::Unavailable)
    }

    pub fn redeem_qr(
        &mut self,
        session: PairingSessionId,
        observed_joiner_pin: SpkiPin,
        redemption: &QrRedemption,
    ) -> Result<(PairingReview, PairingConfirmationTag)> {
        self.take_attempt()?;
        let context =
            self.enrollment_context(session, observed_joiner_pin, &redemption.enrollment)?;
        let binding = context.binding(QR_DOMAIN)?;
        let qr = ConfirmationKeys::derive(self.open()?.capability.as_ref(), &binding)?;
        qr.verify(ProtocolRole::Joiner, &binding, &redemption.tag)?;
        let tag = qr.tag(ProtocolRole::Inviter, &binding)?;
        Ok((self.set_pending(context, PairingMethod::Qr)?, tag))
    }

    pub fn begin_spake(
        &mut self,
        session: PairingSessionId,
        observed_joiner_pin: SpkiPin,
        joiner: &SpakeJoinerHello,
    ) -> Result<SpakeInviterHello> {
        if self.open()?.code.is_none() {
            return Err(NetError::PolicyDenied);
        }
        self.take_attempt()?;
        let context = self.enrollment_context(session, observed_joiner_pin, &joiner.enrollment)?;
        let open = self.open()?;
        let code = open.code.as_ref().ok_or(NetError::PolicyDenied)?;
        let (state, element) = start_spake(ProtocolRole::Inviter, &context, code)?;
        let binding = spake_binding(&context, &element, &joiner.element)?;
        let confirmation = finish_spake(state, ProtocolRole::Joiner, &joiner.element, &binding)?;
        let tag = confirmation.tag(ProtocolRole::Inviter, &binding)?;
        self.open()?.active_spake = Some(SpakeAttempt {
            context,
            binding,
            confirmation,
        });
        Ok(SpakeInviterHello { element, tag })
    }

    pub fn finish_spake(
        &mut self,
        session: PairingSessionId,
        observed_joiner_pin: SpkiPin,
        joiner: &SpakeJoinerFinish,
    ) -> Result<PairingReview> {
        let open = self.open()?;
        let attempt = open.active_spake.as_ref().ok_or(NetError::Replay)?;
        if attempt.context.initial_session != session
            || attempt.context.joiner.tls_binding.pin != observed_joiner_pin
        {
            return Err(NetError::Authentication);
        }
        let attempt = open.active_spake.take().ok_or(NetError::Replay)?;
        attempt
            .confirmation
            .verify(ProtocolRole::Joiner, &attempt.binding, &joiner.tag)?;
        self.set_pending(attempt.context, PairingMethod::Spake2Legacy)
    }

    pub fn resume(
        &mut self,
        new_session: PairingSessionId,
        observed_joiner_pin: SpkiPin,
        request: &PairingResume,
    ) -> Result<PairingReview> {
        let pending = self.pending()?;
        let review = &pending.review;
        if request.new_session != new_session
            || observed_joiner_pin != review.context.joiner.tls_binding.pin
        {
            return Err(NetError::Authentication);
        }
        if pending.sessions.contains(&new_session) {
            return Err(NetError::Replay);
        }
        let next = review.resumed(new_session)?;
        verify_signature(
            &review.context.joiner.public_keys.sign_pub,
            &PairingResume::signing_bytes(review, &new_session)?,
            &request.signature,
        )
        .map_err(|_| NetError::Authentication)?;
        let pending = self.pending()?;
        pending.sessions.insert(new_session);
        pending.review = next.clone();
        Ok(next)
    }

    pub fn approve(&mut self, reviewed: &PairingReview) -> Result<PairingApproval> {
        self.match_review(reviewed)?;
        let WindowState::Pending(pending) = std::mem::replace(&mut self.state, WindowState::Closed)
        else {
            return Err(NetError::Replay);
        };
        Ok(PairingApproval {
            review: pending.review,
        })
    }

    pub fn reject(&mut self, reviewed: &PairingReview) -> Result<()> {
        self.match_review(reviewed)?;
        self.state = WindowState::Closed;
        Ok(())
    }

    pub fn cancel(&mut self) {
        self.state = WindowState::Closed;
    }

    fn enrollment_context(
        &self,
        session: PairingSessionId,
        observed_joiner_pin: SpkiPin,
        proof: &EnrollmentProof,
    ) -> Result<PairingContext> {
        let context = PairingContext::new(&self.offer, session, proof.joiner.clone())?;
        proof.verify(&context, observed_joiner_pin)?;
        Ok(context)
    }

    fn set_pending(
        &mut self,
        context: PairingContext,
        method: PairingMethod,
    ) -> Result<PairingReview> {
        self.check_deadline()?;
        let review = PairingReview::new(context, method);
        self.state = WindowState::Pending(Box::new(PendingWindow {
            sessions: BTreeSet::from([review.active_session]),
            review: review.clone(),
        }));
        Ok(review)
    }

    fn match_review(&mut self, reviewed: &PairingReview) -> Result<()> {
        if &self.pending()?.review != reviewed {
            return Err(NetError::Authentication);
        }
        Ok(())
    }

    fn take_attempt(&mut self) -> Result<()> {
        let open = self.open()?;
        if open.attempts >= MAX_PAIRING_ATTEMPTS {
            return Err(NetError::RateLimited);
        }
        open.attempts += 1;
        Ok(())
    }

    fn pending(&mut self) -> Result<&mut PendingWindow> {
        self.check_deadline()?;
        match &mut self.state {
            WindowState::Pending(review) => Ok(review),
            WindowState::Open(_) => Err(NetError::Conflict),
            WindowState::Closed => Err(NetError::Replay),
        }
    }

    fn open(&mut self) -> Result<&mut OpenWindow> {
        self.check_deadline()?;
        match &mut self.state {
            WindowState::Open(open) => Ok(open),
            WindowState::Pending(_) | WindowState::Closed => Err(NetError::Replay),
        }
    }

    fn check_deadline(&mut self) -> Result<()> {
        if Instant::now() >= self.deadline {
            self.state = WindowState::Closed;
            return Err(NetError::Expired);
        }
        Ok(())
    }
}

fn random_128() -> Result<Zeroizing<[u8; 16]>> {
    let mut value = Zeroizing::new([0; 16]);
    OsRng
        .try_fill_bytes(value.as_mut())
        .map_err(|_| NetError::Unavailable)?;
    if bool::from(value.ct_eq(&[0; 16])) {
        return Err(NetError::Unavailable);
    }
    Ok(value)
}

fn validate_label(value: &str, name: &'static str) -> Result<()> {
    if value.is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        return Err(NetError::Invalid(name));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncthingDeviceBinding {
    pub device_id: DeviceId,
    pub syncthing_device_id: String,
    pub key_epoch: u64,
    pub workspaces: BTreeSet<String>,
    pub signature: Vec<u8>,
}

impl SyncthingDeviceBinding {
    pub fn sign(
        identity: &DeviceIdentity,
        syncthing_device_id: &SyncthingDeviceId,
        key_epoch: u64,
        workspaces: BTreeSet<String>,
    ) -> Result<Self> {
        let mut binding = Self {
            device_id: identity.id().clone(),
            syncthing_device_id: syncthing_device_id.as_str().to_owned(),
            key_epoch,
            workspaces,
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

    pub fn verify_workspace(
        &self,
        authorized_keys: &DevicePublicKeys,
        workspace: &str,
    ) -> Result<()> {
        self.verify(authorized_keys)?;
        if !self.workspaces.contains(workspace) {
            return Err(NetError::PolicyDenied);
        }
        Ok(())
    }

    fn signing_bytes(&self) -> Result<Vec<u8>> {
        SyncthingDeviceId::parse(&self.syncthing_device_id)?;
        if self.key_epoch == 0 || self.workspaces.is_empty() || self.workspaces.len() > 128 {
            return Err(NetError::Invalid("Syncthing device binding"));
        }
        for workspace in &self.workspaces {
            validate_label(workspace, "Syncthing binding workspace")?;
        }
        Ok(cbor::signing_bytes(
            SYNCTHING_DOMAIN,
            &(
                &self.device_id,
                &self.syncthing_device_id,
                self.key_epoch,
                &self.workspaces,
            ),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::DiscoveryKind;

    const INITIAL: PairingSessionId = [31; 32];
    const RESUMED: PairingSessionId = [32; 32];
    const THIRD: PairingSessionId = [33; 32];
    const INVITER_PIN: SpkiPin = [71; 32];
    const JOINER_PIN: SpkiPin = [72; 32];

    fn peers() -> (DeviceIdentity, DeviceIdentity) {
        (
            DeviceIdentity::from_secret_seeds(&[11; 32], &[12; 32]).unwrap(),
            DeviceIdentity::from_secret_seeds(&[21; 32], &[22; 32]).unwrap(),
        )
    }

    fn peer(identity: &DeviceIdentity, pin: SpkiPin) -> PairingPeer {
        PairingPeer::new(identity, TlsKeyBinding::sign(identity, pin, 1).unwrap()).unwrap()
    }

    fn scope() -> PairingScope {
        PairingScope {
            workspace_id: "synthetic-workspace".into(),
            role: PairingRole::Viewer,
        }
    }

    fn window(identity: &DeviceIdentity) -> PairingWindow {
        PairingWindow::new(
            peer(identity, INVITER_PIN),
            scope(),
            vec![EndpointHint {
                address: "192.0.2.5:47123".parse().unwrap(),
                source: DiscoveryKind::Static,
                interface: "192.0.2.6".parse().unwrap(),
                expires_at: None,
                capability_bits: 0,
            }],
            MIN_PAIRING_DURATION,
        )
        .unwrap()
    }

    fn redeemed(window: &mut PairingWindow, joiner: &DeviceIdentity) -> PairingReview {
        let qr = window.qr_invitation().unwrap();
        let (joiner_state, request) = qr
            .begin(INITIAL, INVITER_PIN, peer(joiner, JOINER_PIN), joiner)
            .unwrap();
        let (review, tag) = window.redeem_qr(INITIAL, JOINER_PIN, &request).unwrap();
        assert_eq!(joiner_state.finish(tag).unwrap(), review);
        review
    }

    #[test]
    fn window_duration_and_expiry() {
        let (inviter, joiner) = peers();
        for seconds in [0, 119, 301] {
            assert!(matches!(
                PairingWindow::new(
                    peer(&inviter, INVITER_PIN),
                    scope(),
                    vec![],
                    Duration::from_secs(seconds)
                ),
                Err(NetError::Invalid(_))
            ));
        }
        for seconds in [120, 300] {
            assert!(
                PairingWindow::new(
                    peer(&inviter, INVITER_PIN),
                    scope(),
                    vec![],
                    Duration::from_secs(seconds)
                )
                .is_ok()
            );
        }
        let mut active = window(&inviter);
        let review = redeemed(&mut active, &joiner);
        active.deadline = Instant::now();
        let (_, resume) = PairingResume::sign(&review, RESUMED, INVITER_PIN, &joiner).unwrap();
        assert!(matches!(active.approve(&review), Err(NetError::Expired)));
        assert!(matches!(
            active.resume(RESUMED, JOINER_PIN, &resume),
            Err(NetError::Expired)
        ));
        assert!(matches!(active.qr_invitation(), Err(NetError::Expired)));
    }

    #[test]
    fn qr_requires_pin_scoped_proof_and_exact_human_review() {
        let (inviter, joiner) = peers();
        let mut window = window(&inviter);
        let qr = window.qr_invitation().unwrap();
        let bytes = qr.encode().unwrap();
        let qr = QrInvitation::decode(&bytes).unwrap();
        assert_eq!(qr.offer, *window.offer());
        assert!(matches!(
            qr.begin(INITIAL, JOINER_PIN, peer(&joiner, JOINER_PIN), &joiner),
            Err(NetError::Authentication)
        ));
        let (state, request) = qr
            .begin(INITIAL, INVITER_PIN, peer(&joiner, JOINER_PIN), &joiner)
            .unwrap();
        assert!(matches!(
            window.redeem_qr(RESUMED, JOINER_PIN, &request),
            Err(NetError::Authentication)
        ));
        assert!(matches!(
            window.redeem_qr(INITIAL, INVITER_PIN, &request),
            Err(NetError::Authentication)
        ));
        let mut forged = request.clone();
        forged.tag[0] ^= 1;
        assert!(matches!(
            window.redeem_qr(INITIAL, JOINER_PIN, &forged),
            Err(NetError::Authentication)
        ));
        let (review, reply) = window.redeem_qr(INITIAL, JOINER_PIN, &request).unwrap();
        assert_eq!(state.finish(reply).unwrap(), review);
        assert!(matches!(
            window.redeem_qr(INITIAL, JOINER_PIN, &request),
            Err(NetError::Replay)
        ));
        assert!(matches!(window.qr_invitation(), Err(NetError::Replay)));
        let mut wrong = review.clone();
        wrong.context.scope.role = PairingRole::Owner;
        assert!(matches!(
            window.approve(&wrong),
            Err(NetError::Authentication)
        ));
        let mut wrong = review.clone();
        wrong.context.joiner = peer(&inviter, JOINER_PIN);
        assert!(matches!(
            window.approve(&wrong),
            Err(NetError::Authentication)
        ));
        let mut wrong = review.clone();
        wrong.context.inviter = peer(&joiner, INVITER_PIN);
        assert!(matches!(
            window.approve(&wrong),
            Err(NetError::Authentication)
        ));
        assert_eq!(window.approve(&review).unwrap().review(), &review);
        assert!(matches!(window.approve(&review), Err(NetError::Replay)));
    }

    #[test]
    fn resume_requires_fresh_transport_and_joiner_proof() {
        let (inviter, joiner) = peers();
        let mut window = window(&inviter);
        let original = redeemed(&mut window, &joiner);
        assert!(matches!(
            PairingResume::sign(&original, INITIAL, INVITER_PIN, &joiner),
            Err(NetError::Replay)
        ));
        assert!(matches!(
            PairingResume::sign(&original, RESUMED, INVITER_PIN, &inviter),
            Err(NetError::Authentication)
        ));
        let (second, request) =
            PairingResume::sign(&original, RESUMED, INVITER_PIN, &joiner).unwrap();
        assert!(matches!(
            window.resume(THIRD, JOINER_PIN, &request),
            Err(NetError::Authentication)
        ));
        assert!(matches!(
            window.resume(RESUMED, INVITER_PIN, &request),
            Err(NetError::Authentication)
        ));
        let mut forged = request.clone();
        forged.signature[0] ^= 1;
        assert!(matches!(
            window.resume(RESUMED, JOINER_PIN, &forged),
            Err(NetError::Authentication)
        ));
        assert_eq!(
            window.resume(RESUMED, JOINER_PIN, &request).unwrap(),
            second
        );
        assert!(matches!(
            window.resume(RESUMED, JOINER_PIN, &request),
            Err(NetError::Replay)
        ));
        assert!(matches!(
            window.approve(&original),
            Err(NetError::Authentication)
        ));
        let (_, stale) = PairingResume::sign(&original, THIRD, INVITER_PIN, &joiner).unwrap();
        assert!(matches!(
            window.resume(THIRD, JOINER_PIN, &stale),
            Err(NetError::Authentication)
        ));
        let (third, request) = PairingResume::sign(&second, THIRD, INVITER_PIN, &joiner).unwrap();
        assert_eq!(window.resume(THIRD, JOINER_PIN, &request).unwrap(), third);
        assert_eq!(window.approve(&third).unwrap().review(), &third);
        assert!(matches!(
            window.resume(THIRD, JOINER_PIN, &request),
            Err(NetError::Replay)
        ));
    }

    #[test]
    fn spake_requires_both_role_specific_confirmations() {
        let (inviter, joiner) = peers();
        let mut window = window(&inviter);
        let code = ShortCode::parse(window.enable_short_code().unwrap().expose()).unwrap();
        let (joiner_state, request) = SpakeJoiner::begin(
            window.offer(),
            INITIAL,
            INVITER_PIN,
            peer(&joiner, JOINER_PIN),
            &joiner,
            &code,
        )
        .unwrap();
        let reply = window.begin_spake(INITIAL, JOINER_PIN, &request).unwrap();
        let (joiner_tag, review) = joiner_state.finish(&reply).unwrap();
        assert_ne!(joiner_tag.tag, reply.tag);
        assert!(matches!(window.approve(&review), Err(NetError::Conflict)));
        assert!(matches!(
            window.finish_spake(INITIAL, JOINER_PIN, &SpakeJoinerFinish { tag: reply.tag }),
            Err(NetError::Authentication)
        ));
        assert!(matches!(
            window.finish_spake(INITIAL, JOINER_PIN, &joiner_tag),
            Err(NetError::Replay)
        ));
        let (joiner_state, request) = SpakeJoiner::begin(
            window.offer(),
            INITIAL,
            INVITER_PIN,
            peer(&joiner, JOINER_PIN),
            &joiner,
            &code,
        )
        .unwrap();
        let reply = window.begin_spake(INITIAL, JOINER_PIN, &request).unwrap();
        let (joiner_tag, review) = joiner_state.finish(&reply).unwrap();
        assert!(matches!(
            window.finish_spake(RESUMED, JOINER_PIN, &joiner_tag),
            Err(NetError::Authentication)
        ));
        assert_eq!(
            window
                .finish_spake(INITIAL, JOINER_PIN, &joiner_tag)
                .unwrap(),
            review
        );
        assert!(matches!(
            window.finish_spake(INITIAL, JOINER_PIN, &joiner_tag),
            Err(NetError::Replay)
        ));
        assert_eq!(window.approve(&review).unwrap().review(), &review);
    }

    #[test]
    fn spake_limits_wrong_codes_and_rejects_bad_points() {
        let (inviter, joiner) = peers();
        let mut window = window(&inviter);
        let actual = ShortCode::parse(window.enable_short_code().unwrap().expose()).unwrap();
        let wrong = ShortCode::parse(if actual.expose() == "00000000" {
            "00000001"
        } else {
            "00000000"
        })
        .unwrap();
        for bad_point in [[0; 32], [255; 32], {
            let mut bytes = [0; 32];
            bytes[0] = 1;
            bytes
        }] {
            let (_, mut request) = SpakeJoiner::begin(
                window.offer(),
                INITIAL,
                INVITER_PIN,
                peer(&joiner, JOINER_PIN),
                &joiner,
                &actual,
            )
            .unwrap();
            request.element = bad_point;
            assert!(matches!(
                window.begin_spake(INITIAL, JOINER_PIN, &request),
                Err(NetError::Authentication)
            ));
        }
        for _ in 3..MAX_PAIRING_ATTEMPTS {
            let (joiner_state, request) = SpakeJoiner::begin(
                window.offer(),
                INITIAL,
                INVITER_PIN,
                peer(&joiner, JOINER_PIN),
                &joiner,
                &wrong,
            )
            .unwrap();
            let reply = window.begin_spake(INITIAL, JOINER_PIN, &request).unwrap();
            assert!(matches!(
                joiner_state.finish(&reply),
                Err(NetError::Authentication)
            ));
        }
        let (_, request) = SpakeJoiner::begin(
            window.offer(),
            INITIAL,
            INVITER_PIN,
            peer(&joiner, JOINER_PIN),
            &joiner,
            &actual,
        )
        .unwrap();
        assert!(matches!(
            window.begin_spake(INITIAL, JOINER_PIN, &request),
            Err(NetError::RateLimited)
        ));
        let qr = window.qr_invitation().unwrap();
        let (_, request) = qr
            .begin(INITIAL, INVITER_PIN, peer(&joiner, JOINER_PIN), &joiner)
            .unwrap();
        assert!(matches!(
            window.redeem_qr(INITIAL, JOINER_PIN, &request),
            Err(NetError::RateLimited)
        ));
    }

    #[test]
    fn syncthing_binding_authenticates_id_epoch_device_and_workspaces() {
        let (inviter, joiner) = peers();
        let syncthing = SyncthingDeviceId::parse(
            "UPYN6O5-N5EGFGQ-IINHZSS-QGTIVLR-CYJFJJO-TXG7R6H-HEK7QLP-XQKJYAG",
        )
        .unwrap();
        let binding = SyncthingDeviceBinding::sign(
            &inviter,
            &syncthing,
            3,
            BTreeSet::from([scope().workspace_id]),
        )
        .unwrap();
        binding
            .verify_workspace(inviter.public_keys(), &scope().workspace_id)
            .unwrap();
        assert!(matches!(
            binding.verify_workspace(inviter.public_keys(), "other-workspace"),
            Err(NetError::PolicyDenied)
        ));
        assert!(binding.verify(joiner.public_keys()).is_err());
        let mut altered = binding.clone();
        altered.key_epoch += 1;
        assert!(altered.verify(inviter.public_keys()).is_err());
        let mut altered = binding.clone();
        altered.workspaces.insert("other-workspace".into());
        assert!(altered.verify(inviter.public_keys()).is_err());
        let mut altered = binding;
        altered.syncthing_device_id.replace_range(..1, "A");
        assert!(altered.verify(inviter.public_keys()).is_err());
    }
}
