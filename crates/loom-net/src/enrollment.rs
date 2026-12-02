use crate::{
    control::{ControlNetwork, read_frame, timed, tls_peer, write_frame},
    error::{NetError, Result},
    pairing::{
        PAIRING_TLS_EXPORTER_LABEL, PairingConfirmationTag, PairingOffer, PairingResume,
        PairingSessionId, PairingWindow, QrInvitation, QrRedemption, SpakeInviterHello,
        SpakeJoinerFinish, SpakeJoinerHello,
    },
    provider::{EndpointHint, TransportProtocol},
    tls::{self, SpkiPin, TlsIdentity},
};
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, TlsConnector, TlsStream};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const MESSAGE_TIMEOUT: Duration = Duration::from_secs(30);
const PROTOCOL: TransportProtocol = TransportProtocol::EnrollmentTcp;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum EnrollmentMessage {
    Offer(PairingOffer),
    RedeemQr(QrRedemption),
    QrConfirmation(PairingConfirmationTag),
    SpakeHello(SpakeJoinerHello),
    SpakeChallenge(SpakeInviterHello),
    SpakeFinish(SpakeJoinerFinish),
    Resume(PairingResume),
}

pub struct EnrollmentListener {
    listener: TcpListener,
    identity: TlsIdentity,
    network: ControlNetwork,
}

impl EnrollmentListener {
    pub async fn bind(
        address: SocketAddr,
        identity: TlsIdentity,
        network: ControlNetwork,
    ) -> Result<Self> {
        if !network.allows_listener(address, PROTOCOL) {
            return Err(NetError::PolicyDenied);
        }
        Ok(Self {
            listener: TcpListener::bind(address).await?,
            identity,
            network,
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.listener.local_addr()?)
    }

    pub async fn accept(&self, window: &PairingWindow) -> Result<EnrollmentChannel> {
        if !window.accepts_enrollment() || window.offer().inviter_pin() != self.identity.pin() {
            return Err(NetError::Unavailable);
        }
        let (socket, _) = timed(HANDSHAKE_TIMEOUT, async {
            Ok(self.listener.accept().await?)
        })
        .await?;
        self.network.accepts_socket(&socket, PROTOCOL)?;
        let acceptor = TlsAcceptor::from(Arc::new(self.identity.enrollment_server_config()?));
        let stream = timed(HANDSHAKE_TIMEOUT, async {
            acceptor
                .accept(socket)
                .await
                .map_err(|_| NetError::Authentication)
        })
        .await?;
        if !window.accepts_enrollment() {
            return Err(NetError::Expired);
        }
        let connection = stream.get_ref().1;
        tls::validate_protocol(
            connection.protocol_version(),
            connection.alpn_protocol(),
            tls::ENROLLMENT_ALPN,
        )?;
        let spki = tls_peer(connection.peer_certificates())?;
        let session =
            connection.export_keying_material([0; 32], PAIRING_TLS_EXPORTER_LABEL, None)?;
        Ok(EnrollmentChannel {
            stream: Some(stream.into()),
            network: self.network.clone(),
            spki,
            session,
        })
    }
}

pub struct EnrollmentChannel {
    stream: Option<TlsStream<TcpStream>>,
    network: ControlNetwork,
    spki: SpkiPin,
    session: PairingSessionId,
}

impl EnrollmentChannel {
    pub async fn connect_qr(
        identity: &TlsIdentity,
        network: ControlNetwork,
        hint: &EndpointHint,
        invitation: &QrInvitation,
    ) -> Result<Self> {
        if chrono::Utc::now().timestamp_millis() >= invitation.offer.expires_at_unix_ms {
            return Err(NetError::Expired);
        }
        if !invitation
            .offer
            .endpoint_hints
            .iter()
            .any(|candidate| candidate.address == hint.address)
        {
            return Err(NetError::PolicyDenied);
        }
        Self::connect(
            identity,
            network,
            hint,
            Some(invitation.offer.inviter_pin()),
        )
        .await
    }

    pub async fn connect_short_code(
        identity: &TlsIdentity,
        network: ControlNetwork,
        hint: &EndpointHint,
    ) -> Result<Self> {
        Self::connect(identity, network, hint, None).await
    }

    async fn connect(
        identity: &TlsIdentity,
        network: ControlNetwork,
        hint: &EndpointHint,
        expected_pin: Option<SpkiPin>,
    ) -> Result<Self> {
        let socket = network.dial(hint, PROTOCOL).await?;
        let connector =
            TlsConnector::from(Arc::new(identity.enrollment_client_config(expected_pin)?));
        let stream = timed(HANDSHAKE_TIMEOUT, async {
            connector
                .connect(tls::server_name()?, socket)
                .await
                .map_err(|_| NetError::Authentication)
        })
        .await?;
        let connection = stream.get_ref().1;
        tls::validate_protocol(
            connection.protocol_version(),
            connection.alpn_protocol(),
            tls::ENROLLMENT_ALPN,
        )?;
        let spki = tls_peer(connection.peer_certificates())?;
        let session =
            connection.export_keying_material([0; 32], PAIRING_TLS_EXPORTER_LABEL, None)?;
        Ok(Self {
            stream: Some(stream.into()),
            network,
            spki,
            session,
        })
    }

    pub fn peer_spki_pin(&self) -> SpkiPin {
        self.spki
    }

    pub fn session_binding(&self) -> PairingSessionId {
        self.session
    }

    pub async fn send(&mut self, message: &EnrollmentMessage) -> Result<()> {
        let mut stream = self.take_permitted_stream()?;
        timed(MESSAGE_TIMEOUT, write_frame(&mut stream, message)).await?;
        self.stream = Some(stream);
        Ok(())
    }

    pub async fn receive(&mut self) -> Result<EnrollmentMessage> {
        let mut stream = self.take_permitted_stream()?;
        let message = timed(MESSAGE_TIMEOUT, read_frame(&mut stream)).await?;
        self.stream = Some(stream);
        Ok(message)
    }

    fn take_permitted_stream(&mut self) -> Result<TlsStream<TcpStream>> {
        let stream = self.stream.take().ok_or(NetError::Unavailable)?;
        let socket = stream.get_ref().0;
        if !self
            .network
            .route_permitted(socket.local_addr()?, socket.peer_addr()?)
        {
            return Err(NetError::PolicyDenied);
        }
        Ok(stream)
    }
}
