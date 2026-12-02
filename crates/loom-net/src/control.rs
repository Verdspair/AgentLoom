pub use crate::journal::OperationJournal;
use crate::{
    error::{NetError, Result},
    journal::Reservation,
    provider::{
        AuthenticatedControl, ConnectivityPolicy, ControlProvider, EndpointHint, ProviderFuture,
        RouteVerifier, TransportProtocol,
    },
    tls::{self, PinRegistry, SpkiPin, TlsIdentity},
};
use loom_crypto::{cbor, device::DeviceId};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    future::Future,
    net::{SocketAddr, SocketAddrV6},
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpSocket, TcpStream},
    sync::oneshot,
    task::{JoinHandle, JoinSet},
    time::timeout,
};
use tokio_rustls::{TlsAcceptor, TlsConnector, client, server};
use uuid::Uuid;

pub const CONTROL_VERSION: u16 = 1;
pub const MAX_FRAME_BYTES: usize = 64 * 1024;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_CONNECTIONS: usize = 64;
const OPERATION_DOMAIN: &[u8] = b"agentloom/control/operation/v1";
const SESSION_LABEL: &[u8] = b"EXPORTER-AgentLoom-control-session-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationStatus {
    Applied,
    Denied,
    Pending,
    Conflict,
    Busy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ControlMessage {
    Hello {
        version: u16,
    },
    Presence {
        workspace: String,
        observed_at_millis: Option<i64>,
    },
    Ping {
        nonce: u64,
    },
    Pong {
        nonce: u64,
    },
    SyncWatermarks {
        operation_id: Uuid,
        workspace: String,
        watermarks: BTreeMap<DeviceId, u64>,
    },
    RequestObjects {
        operation_id: Uuid,
        workspace: String,
        manifests: Vec<[u8; 32]>,
    },
    PrepareHandoff {
        operation_id: Uuid,
        workspace: String,
        request: Vec<u8>,
    },
    ReleaseWrite {
        operation_id: Uuid,
        workspace: String,
        proof: Vec<u8>,
    },
    GrantWrite {
        operation_id: Uuid,
        workspace: String,
        grant: Vec<u8>,
    },
    PolicySync {
        operation_id: Uuid,
        trust_domain: String,
        signed_policy: Vec<u8>,
    },
    RevocationNotice {
        operation_id: Uuid,
        trust_domain: String,
        signed_revocation: Vec<u8>,
    },
    Ack {
        operation_id: Uuid,
        status: OperationStatus,
        receipt: Vec<u8>,
    },
}

impl ControlMessage {
    pub fn operation_id(&self) -> Option<Uuid> {
        match self {
            Self::SyncWatermarks { operation_id, .. }
            | Self::RequestObjects { operation_id, .. }
            | Self::PrepareHandoff { operation_id, .. }
            | Self::ReleaseWrite { operation_id, .. }
            | Self::GrantWrite { operation_id, .. }
            | Self::PolicySync { operation_id, .. }
            | Self::RevocationNotice { operation_id, .. }
            | Self::Ack { operation_id, .. } => Some(*operation_id),
            _ => None,
        }
    }

    pub fn workspace(&self) -> Option<&str> {
        match self {
            Self::Presence { workspace, .. }
            | Self::SyncWatermarks { workspace, .. }
            | Self::RequestObjects { workspace, .. }
            | Self::PrepareHandoff { workspace, .. }
            | Self::ReleaseWrite { workspace, .. }
            | Self::GrantWrite { workspace, .. } => Some(workspace),
            _ => None,
        }
    }

    pub fn trust_domain(&self) -> Option<&str> {
        match self {
            Self::PolicySync { trust_domain, .. } | Self::RevocationNotice { trust_domain, .. } => {
                Some(trust_domain)
            }
            _ => None,
        }
    }

    fn valid_request(&self) -> bool {
        !matches!(
            self,
            Self::Hello { .. }
                | Self::Pong { .. }
                | Self::Ack { .. }
                | Self::Presence {
                    observed_at_millis: Some(_),
                    ..
                }
        ) && self.operation_id().is_none_or(|id| !id.is_nil())
            && self
                .workspace()
                .or_else(|| self.trust_domain())
                .is_none_or(valid_scope)
    }

    fn accepts_reply(&self, response: &Self) -> bool {
        match (self, response) {
            (
                Self::Ping { nonce },
                Self::Pong {
                    nonce: response_nonce,
                },
            ) => nonce == response_nonce,
            (
                Self::Presence { workspace, .. },
                Self::Presence {
                    workspace: reply_workspace,
                    ..
                },
            ) => workspace == reply_workspace,
            (
                request,
                Self::Ack {
                    operation_id,
                    status,
                    receipt,
                },
            ) => {
                request.operation_id() == Some(*operation_id)
                    && (*status == OperationStatus::Applied || receipt.is_empty())
            }
            _ => false,
        }
    }

    pub(crate) fn operation_fingerprint(&self) -> Result<(Uuid, [u8; 32])> {
        if !self.valid_request() {
            return Err(NetError::Protocol);
        }
        let id = self.operation_id().ok_or(NetError::Protocol)?;
        Ok((id, cbor::digest(OPERATION_DOMAIN, self)?))
    }

    fn ack(operation_id: Uuid, status: OperationStatus) -> Self {
        Self::Ack {
            operation_id,
            status,
            receipt: Vec::new(),
        }
    }

    pub(crate) fn is_final_ack(&self, expected_id: Uuid) -> bool {
        matches!(self, Self::Ack { operation_id, status: OperationStatus::Applied, .. } if *operation_id == expected_id)
            || self == &Self::ack(expected_id, OperationStatus::Denied)
    }
}

fn valid_scope(scope: &str) -> bool {
    !scope.is_empty()
        && scope.len() <= 128
        && scope
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.:".contains(&byte))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlPeer {
    pub device_id: DeviceId,
    pub session_binding: [u8; 32],
    pub local_addr: SocketAddr,
    pub peer_addr: SocketAddr,
}

pub type ControlFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

pub trait ControlHandler: Send + Sync + 'static {
    fn authorize(&self, peer: &ControlPeer, message: &ControlMessage) -> Result<()>;
    fn handle<'a>(
        &'a self,
        peer: &'a ControlPeer,
        message: ControlMessage,
    ) -> ControlFuture<'a, ControlMessage>;
}

pub(crate) async fn write_frame(
    stream: &mut (impl AsyncWrite + Unpin),
    message: &impl Serialize,
) -> Result<()> {
    let frame = cbor::to_vec(message)?;
    if frame.is_empty() || frame.len() > MAX_FRAME_BYTES {
        return Err(NetError::Protocol);
    }
    stream
        .write_all(&(frame.len() as u32).to_be_bytes())
        .await?;
    stream.write_all(&frame).await?;
    stream.flush().await?;
    Ok(())
}

pub(crate) async fn read_frame<T: serde::de::DeserializeOwned + Serialize>(
    stream: &mut (impl AsyncRead + Unpin),
) -> Result<T> {
    let length = stream.read_u32().await? as usize;
    if length == 0 || length > MAX_FRAME_BYTES {
        return Err(NetError::Protocol);
    }
    let mut frame = vec![0; length];
    stream.read_exact(&mut frame).await?;
    cbor::from_slice_exact(&frame).map_err(|_| NetError::Protocol)
}

pub(crate) async fn timed<T>(
    duration: Duration,
    future: impl Future<Output = Result<T>>,
) -> Result<T> {
    timeout(duration, future)
        .await
        .map_err(|_| NetError::Timeout)?
}

pub(crate) fn tls_peer(
    certificates: Option<&[rustls::pki_types::CertificateDer<'_>]>,
) -> Result<SpkiPin> {
    match certificates {
        Some([cert]) => tls::spki_pin(cert),
        _ => Err(NetError::Authentication),
    }
}

#[derive(Clone)]
pub struct ControlNetwork {
    policy: Arc<ConnectivityPolicy>,
    route_verifier: Option<Arc<dyn RouteVerifier>>,
}

impl ControlNetwork {
    pub fn new(
        policy: Arc<ConnectivityPolicy>,
        route_verifier: Option<Arc<dyn RouteVerifier>>,
    ) -> Self {
        Self {
            policy,
            route_verifier,
        }
    }

    pub(crate) fn route_permitted(&self, source: SocketAddr, destination: SocketAddr) -> bool {
        self.route_verifier
            .as_ref()
            .map_or(!self.policy.strict_lan(), |verifier| {
                verifier.permits(source, destination)
            })
    }

    pub(crate) fn allows_listener(&self, address: SocketAddr, protocol: TransportProtocol) -> bool {
        self.policy.allows_listener(address, protocol)
    }

    pub(crate) fn accepts_socket(
        &self,
        socket: &TcpStream,
        protocol: TransportProtocol,
    ) -> Result<()> {
        let source = socket.local_addr()?;
        let peer = socket.peer_addr()?;
        if !self.policy.allows_incoming(source, peer, protocol)
            || !self.route_permitted(source, peer)
        {
            return Err(NetError::PolicyDenied);
        }
        Ok(())
    }

    pub(crate) async fn dial(
        &self,
        hint: &EndpointHint,
        protocol: TransportProtocol,
    ) -> Result<TcpStream> {
        let endpoint = hint.address;
        let source = match (SocketAddr::new(hint.interface, 0), endpoint) {
            (SocketAddr::V6(source), SocketAddr::V6(destination))
                if source.ip().is_unicast_link_local() =>
            {
                SocketAddr::V6(SocketAddrV6::new(
                    *source.ip(),
                    0,
                    0,
                    destination.scope_id(),
                ))
            }
            (source, _) => source,
        };
        if !self.policy.allows_endpoint(hint, protocol) || !self.route_permitted(source, endpoint) {
            return Err(NetError::PolicyDenied);
        }
        let socket = if endpoint.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        socket.bind(source)?;
        let socket = timed(HANDSHAKE_TIMEOUT, async {
            Ok(socket.connect(endpoint).await?)
        })
        .await?;
        socket.set_nodelay(true)?;
        let local_addr = socket.local_addr()?;
        let peer_addr = socket.peer_addr()?;
        if local_addr.ip() != hint.interface
            || peer_addr != endpoint
            || !self.route_permitted(local_addr, peer_addr)
        {
            return Err(NetError::PolicyDenied);
        }
        Ok(socket)
    }
}

pub struct PeerControlServer {
    local_addr: SocketAddr,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<Result<()>>>,
}

struct ControlServerState {
    network: ControlNetwork,
    acceptor: TlsAcceptor,
    pins: Arc<PinRegistry>,
    handler: Arc<dyn ControlHandler>,
    journal: Arc<OperationJournal>,
}

impl PeerControlServer {
    pub async fn bind(
        bind: SocketAddr,
        identity: &TlsIdentity,
        pins: Arc<PinRegistry>,
        handler: Arc<dyn ControlHandler>,
        journal: Arc<OperationJournal>,
        network: ControlNetwork,
    ) -> Result<Self> {
        if !network
            .policy
            .allows_listener(bind, TransportProtocol::ControlTcp)
        {
            return Err(NetError::PolicyDenied);
        }
        Self::from_listener(
            TcpListener::bind(bind).await?,
            identity,
            pins,
            handler,
            journal,
            network,
        )
    }

    pub fn from_listener(
        listener: TcpListener,
        identity: &TlsIdentity,
        pins: Arc<PinRegistry>,
        handler: Arc<dyn ControlHandler>,
        journal: Arc<OperationJournal>,
        network: ControlNetwork,
    ) -> Result<Self> {
        let local_addr = listener.local_addr()?;
        if !network
            .policy
            .allows_listener(local_addr, TransportProtocol::ControlTcp)
        {
            return Err(NetError::PolicyDenied);
        }
        let acceptor = TlsAcceptor::from(Arc::new(identity.server_config(pins.clone())?));
        let state = Arc::new(ControlServerState {
            network,
            acceptor,
            pins,
            handler,
            journal,
        });
        let (shutdown, received) = oneshot::channel();
        let task = tokio::spawn(run_listener(listener, state, received));
        Ok(Self {
            local_addr,
            shutdown: Some(shutdown),
            task: Some(task),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub async fn stop(mut self) -> Result<()> {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(task) = self.task.take() {
            return task.await.map_err(|_| NetError::Unavailable)?;
        }
        Ok(())
    }
}

impl Drop for PeerControlServer {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

async fn run_listener(
    listener: TcpListener,
    state: Arc<ControlServerState>,
    mut shutdown: oneshot::Receiver<()>,
) -> Result<()> {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => break,
            Some(_) = connections.join_next() => (),
            accepted = listener.accept() => {
                let (socket, _) = accepted?;
                if connections.len() < MAX_CONNECTIONS {
                    let state = state.clone();
                    connections.spawn(async move { let _ = accept_peer(socket, state).await; });
                }
            }
        }
    }
    connections.shutdown().await;
    Ok(())
}

async fn accept_peer(socket: TcpStream, state: Arc<ControlServerState>) -> Result<()> {
    socket.set_nodelay(true)?;
    let local_addr = socket.local_addr()?;
    let peer_addr = socket.peer_addr()?;
    state
        .network
        .accepts_socket(&socket, TransportProtocol::ControlTcp)?;
    let stream = timed(HANDSHAKE_TIMEOUT, async {
        state
            .acceptor
            .accept(socket)
            .await
            .map_err(|_| NetError::Authentication)
    })
    .await?;
    let connection = stream.get_ref().1;
    tls::validate_protocol(
        connection.protocol_version(),
        connection.alpn_protocol(),
        tls::CONTROL_ALPN,
    )?;
    let pin = tls_peer(connection.peer_certificates())?;
    let device_id = state
        .pins
        .peer_for_pin(&pin)
        .ok_or(NetError::Authentication)?;
    let session_binding = connection.export_keying_material([0; 32], SESSION_LABEL, None)?;
    let peer = ControlPeer {
        device_id,
        session_binding,
        local_addr,
        peer_addr,
    };
    tokio::select! {
        biased;
        () = wait_for_pin_change(&state.pins, &peer.device_id, pin) => Err(NetError::Authentication),
        result = serve_peer(stream, &state, &peer) => result,
    }
}

async fn wait_for_pin_change(pins: &PinRegistry, device: &DeviceId, pin: SpkiPin) {
    let mut changes = pins.changes();
    while pins.peer_pin(device) == Some(pin) {
        if changes.changed().await.is_err() {
            break;
        }
    }
}

async fn serve_peer(
    mut stream: server::TlsStream<TcpStream>,
    state: &ControlServerState,
    peer: &ControlPeer,
) -> Result<()> {
    let hello = ControlMessage::Hello {
        version: CONTROL_VERSION,
    };
    timed(HANDSHAKE_TIMEOUT, async {
        if read_frame::<ControlMessage>(&mut stream).await? != hello {
            return Err(NetError::Protocol);
        }
        write_frame(&mut stream, &hello).await
    })
    .await?;
    loop {
        let request = match timed(IDLE_TIMEOUT, read_frame::<ControlMessage>(&mut stream)).await {
            Ok(request) => request,
            Err(NetError::Io(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        if !request.valid_request() {
            return Err(NetError::Protocol);
        }
        if !state
            .network
            .route_permitted(peer.local_addr, peer.peer_addr)
        {
            return Err(NetError::PolicyDenied);
        }
        let response = dispatch(state, peer, request).await?;
        timed(REQUEST_TIMEOUT, write_frame(&mut stream, &response)).await?;
    }
}

async fn dispatch(
    state: &ControlServerState,
    peer: &ControlPeer,
    request: ControlMessage,
) -> Result<ControlMessage> {
    if let ControlMessage::Ping { nonce } = request {
        return Ok(ControlMessage::Pong { nonce });
    }
    if state.handler.authorize(peer, &request).is_err() {
        return request
            .operation_id()
            .map(|id| ControlMessage::ack(id, OperationStatus::Denied))
            .ok_or(NetError::PolicyDenied);
    }
    let Some(id) = request.operation_id() else {
        let reply = timed(REQUEST_TIMEOUT, state.handler.handle(peer, request.clone())).await?;
        return if request.accepts_reply(&reply) {
            Ok(reply)
        } else {
            Err(NetError::Protocol)
        };
    };
    let (_, fingerprint) = request.operation_fingerprint()?;
    let journal = state.journal.clone();
    let device = peer.device_id.clone();
    match tokio::task::spawn_blocking(move || journal.reserve(device, id, fingerprint))
        .await
        .map_err(|_| NetError::Unavailable)?
    {
        Ok(Reservation::Complete(reply)) => return Ok(reply),
        Ok(Reservation::Pending) => return Ok(ControlMessage::ack(id, OperationStatus::Pending)),
        Ok(Reservation::Conflict) => return Ok(ControlMessage::ack(id, OperationStatus::Conflict)),
        Ok(Reservation::New) => (),
        Err(NetError::RateLimited) => return Ok(ControlMessage::ack(id, OperationStatus::Busy)),
        Err(error) => return Err(error),
    }
    let reply = if state.handler.authorize(peer, &request).is_err() {
        ControlMessage::ack(id, OperationStatus::Denied)
    } else {
        match timed(REQUEST_TIMEOUT, state.handler.handle(peer, request)).await {
            Ok(reply)
                if reply.is_final_ack(id) && cbor::to_vec(&reply)?.len() <= MAX_FRAME_BYTES =>
            {
                reply
            }
            _ => return Ok(ControlMessage::ack(id, OperationStatus::Pending)),
        }
    };
    let journal = state.journal.clone();
    let device = peer.device_id.clone();
    let journal_reply = reply.clone();
    tokio::task::spawn_blocking(move || journal.complete(device, id, fingerprint, journal_reply))
        .await
        .map_err(|_| NetError::Unavailable)??;
    Ok(reply)
}

pub struct PeerControlClient {
    identity: TlsIdentity,
    pins: Arc<PinRegistry>,
    network: ControlNetwork,
}

impl PeerControlClient {
    pub fn new(identity: TlsIdentity, pins: Arc<PinRegistry>, network: ControlNetwork) -> Self {
        Self {
            identity,
            pins,
            network,
        }
    }

    pub async fn connect(&self, peer: &DeviceId, hint: &EndpointHint) -> Result<ControlSession> {
        let config = self
            .identity
            .client_config(self.pins.clone(), peer.clone())?;
        let socket = self
            .network
            .dial(hint, TransportProtocol::ControlTcp)
            .await?;
        let local_addr = socket.local_addr()?;
        let peer_addr = socket.peer_addr()?;
        let mut stream = timed(HANDSHAKE_TIMEOUT, async {
            TlsConnector::from(Arc::new(config))
                .connect(tls::server_name()?, socket)
                .await
                .map_err(|_| NetError::Authentication)
        })
        .await?;
        let connection = stream.get_ref().1;
        tls::validate_protocol(
            connection.protocol_version(),
            connection.alpn_protocol(),
            tls::CONTROL_ALPN,
        )?;
        let pin = tls_peer(connection.peer_certificates())?;
        if self.pins.peer_pin(peer) != Some(pin) {
            return Err(NetError::Authentication);
        }
        let session_binding = connection.export_keying_material([0; 32], SESSION_LABEL, None)?;
        let hello = ControlMessage::Hello {
            version: CONTROL_VERSION,
        };
        timed(HANDSHAKE_TIMEOUT, async {
            write_frame(&mut stream, &hello).await?;
            if read_frame::<ControlMessage>(&mut stream)
                .await
                .map_err(|_| NetError::Authentication)?
                != hello
            {
                return Err(NetError::Protocol);
            }
            Ok(())
        })
        .await?;
        if self.pins.peer_pin(peer) != Some(pin) {
            return Err(NetError::Authentication);
        }
        Ok(ControlSession {
            stream: Some(stream),
            peer: ControlPeer {
                device_id: peer.clone(),
                session_binding,
                local_addr,
                peer_addr,
            },
            pins: self.pins.clone(),
            network: self.network.clone(),
            pin,
        })
    }
}

impl ControlProvider for PeerControlClient {
    fn connect<'a>(
        &'a self,
        peer: &'a DeviceId,
        endpoint: &'a EndpointHint,
    ) -> ProviderFuture<'a, Box<dyn AuthenticatedControl>> {
        Box::pin(async move {
            Ok(
                Box::new(PeerControlClient::connect(self, peer, endpoint).await?)
                    as Box<dyn AuthenticatedControl>,
            )
        })
    }
}

pub struct ControlSession {
    network: ControlNetwork,
    stream: Option<client::TlsStream<TcpStream>>,
    peer: ControlPeer,
    pins: Arc<PinRegistry>,
    pin: SpkiPin,
}

impl ControlSession {
    pub fn peer(&self) -> &ControlPeer {
        &self.peer
    }

    pub async fn ping(&mut self, nonce: u64) -> Result<Duration> {
        let started = Instant::now();
        self.call(ControlMessage::Ping { nonce }).await?;
        Ok(started.elapsed())
    }

    pub async fn call(&mut self, message: ControlMessage) -> Result<ControlMessage> {
        if !message.valid_request() {
            return Err(NetError::Protocol);
        }
        let mut stream = self.stream.take().ok_or(NetError::Unavailable)?;
        if !self
            .network
            .route_permitted(self.peer.local_addr, self.peer.peer_addr)
        {
            return Err(NetError::PolicyDenied);
        }
        let response = tokio::select! {
            biased;
            () = wait_for_pin_change(&self.pins, &self.peer.device_id, self.pin) => return Err(NetError::Authentication),
            result = timed(REQUEST_TIMEOUT, async {
                write_frame(&mut stream, &message).await?;
                read_frame(&mut stream).await
            }) => result?,
        };
        if !message.accepts_reply(&response) {
            return Err(NetError::Protocol);
        }
        self.stream = Some(stream);
        Ok(response)
    }

    pub async fn close(mut self) -> Result<()> {
        if let Some(mut stream) = self.stream.take() {
            timed(HANDSHAKE_TIMEOUT, async { Ok(stream.shutdown().await?) }).await?;
        }
        Ok(())
    }
}

impl AuthenticatedControl for ControlSession {
    fn peer(&self) -> &ControlPeer {
        ControlSession::peer(self)
    }
    fn call(&mut self, message: ControlMessage) -> ProviderFuture<'_, ControlMessage> {
        Box::pin(ControlSession::call(self, message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loom_crypto::device::DeviceIdentity;
    use std::{
        net::{IpAddr, Ipv4Addr},
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct Handler {
        applied: AtomicUsize,
        last_session: std::sync::Mutex<Option<[u8; 32]>>,
    }

    impl Handler {
        fn new() -> Self {
            Self {
                applied: AtomicUsize::new(0),
                last_session: std::sync::Mutex::new(None),
            }
        }
    }

    impl ControlHandler for Handler {
        fn authorize(&self, _peer: &ControlPeer, message: &ControlMessage) -> Result<()> {
            match message.workspace() {
                Some("demo-space" | "other-demo") => Ok(()),
                _ => Err(NetError::PolicyDenied),
            }
        }

        fn handle<'a>(
            &'a self,
            peer: &'a ControlPeer,
            message: ControlMessage,
        ) -> ControlFuture<'a, ControlMessage> {
            Box::pin(async move {
                *self.last_session.lock().unwrap() = Some(peer.session_binding);
                if let ControlMessage::Presence { workspace, .. } = message {
                    return Ok(ControlMessage::Presence {
                        workspace,
                        observed_at_millis: Some(42),
                    });
                }
                if let Some(id) = message.operation_id() {
                    self.applied.fetch_add(1, Ordering::SeqCst);
                    return Ok(ControlMessage::Ack {
                        operation_id: id,
                        status: OperationStatus::Applied,
                        receipt: vec![42],
                    });
                }
                Err(NetError::Protocol)
            })
        }
    }

    fn synthetic_device(seed: u8) -> DeviceIdentity {
        DeviceIdentity::from_secret_seeds(&[seed; 32], &[seed + 20; 32]).unwrap()
    }

    fn authorize(registry: &PinRegistry, device: &DeviceIdentity, identity: &TlsIdentity) {
        registry
            .authorize(&identity.binding(device, 1).unwrap(), device.public_keys())
            .unwrap();
    }

    fn loopback() -> IpAddr {
        Ipv4Addr::LOCALHOST.into()
    }

    struct LoopbackRoutes;

    impl RouteVerifier for LoopbackRoutes {
        fn permits(&self, source: SocketAddr, destination: SocketAddr) -> bool {
            source.ip().is_loopback() && destination.ip().is_loopback()
        }
    }

    fn network(address: SocketAddr) -> ControlNetwork {
        let mut policy = ConnectivityPolicy::default();
        policy.approve_interface(loopback()).unwrap();
        policy.approve_static_endpoint(address).unwrap();
        policy
            .approve_port(TransportProtocol::ControlTcp, address.port())
            .unwrap();
        ControlNetwork::new(Arc::new(policy), Some(Arc::new(LoopbackRoutes)))
    }

    fn endpoint(address: SocketAddr) -> EndpointHint {
        EndpointHint {
            address,
            source: crate::provider::DiscoveryKind::Static,
            interface: loopback(),
            expires_at: None,
            capability_bits: 0,
        }
    }

    async fn start_server(
        identity: &TlsIdentity,
        pins: Arc<PinRegistry>,
        handler: Arc<Handler>,
        journal: Arc<OperationJournal>,
    ) -> PeerControlServer {
        let listener = TcpListener::bind(SocketAddr::new(loopback(), 0))
            .await
            .unwrap();
        let network = network(listener.local_addr().unwrap());
        PeerControlServer::from_listener(listener, identity, pins, handler, journal, network)
            .unwrap()
    }

    #[tokio::test]
    async fn tls13_wire_rpc_and_persistent_idempotence() {
        let server_device = synthetic_device(1);
        let client_device = synthetic_device(2);
        let server_tls = TlsIdentity::generate().unwrap();
        let client_tls = TlsIdentity::generate().unwrap();
        let server_pins = Arc::new(PinRegistry::new());
        let client_pins = Arc::new(PinRegistry::new());
        authorize(&server_pins, &client_device, &client_tls);
        authorize(&client_pins, &server_device, &server_tls);

        let handler = Arc::new(Handler::new());
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("operations.cbor");
        let server = start_server(
            &server_tls,
            server_pins.clone(),
            handler.clone(),
            Arc::new(OperationJournal::open(&path, 10).unwrap()),
        )
        .await;
        let client = PeerControlClient::new(
            client_tls.clone(),
            client_pins.clone(),
            network(server.local_addr()),
        );
        let mut session = client
            .connect(server_device.id(), &endpoint(server.local_addr()))
            .await
            .unwrap();
        assert_eq!(
            session
                .stream
                .as_ref()
                .unwrap()
                .get_ref()
                .1
                .protocol_version(),
            Some(rustls::ProtocolVersion::TLSv1_3)
        );
        assert_eq!(
            session
                .call(ControlMessage::Ping { nonce: 17 })
                .await
                .unwrap(),
            ControlMessage::Pong { nonce: 17 }
        );
        let id = Uuid::new_v4();
        let mutation = ControlMessage::RequestObjects {
            operation_id: id,
            workspace: "demo-space".to_owned(),
            manifests: vec![[7; 32]],
        };
        let reply = session.call(mutation.clone()).await.unwrap();
        assert_eq!(
            reply,
            ControlMessage::Ack {
                operation_id: id,
                status: OperationStatus::Applied,
                receipt: vec![42]
            }
        );
        assert_eq!(session.call(mutation.clone()).await.unwrap(), reply);
        assert_eq!(
            *handler.last_session.lock().unwrap(),
            Some(session.peer().session_binding)
        );
        assert_eq!(
            session
                .call(ControlMessage::RequestObjects {
                    operation_id: id,
                    workspace: "other-demo".to_owned(),
                    manifests: vec![[7; 32]]
                })
                .await
                .unwrap(),
            ControlMessage::ack(id, OperationStatus::Conflict)
        );
        assert_eq!(
            session
                .call(ControlMessage::RequestObjects {
                    operation_id: id,
                    workspace: "demo-space".to_owned(),
                    manifests: vec![[8; 32]]
                })
                .await
                .unwrap(),
            ControlMessage::ack(id, OperationStatus::Conflict)
        );
        assert_eq!(
            session
                .call(ControlMessage::RequestObjects {
                    operation_id: id,
                    workspace: "not-authorized".to_owned(),
                    manifests: vec![[7; 32]]
                })
                .await
                .unwrap(),
            ControlMessage::ack(id, OperationStatus::Denied)
        );
        assert_eq!(handler.applied.load(Ordering::SeqCst), 1);
        session.close().await.unwrap();
        server.stop().await.unwrap();
        let restarted = start_server(
            &server_tls,
            server_pins,
            handler.clone(),
            Arc::new(OperationJournal::open(&path, 10).unwrap()),
        )
        .await;
        let client =
            PeerControlClient::new(client_tls, client_pins, network(restarted.local_addr()));
        let mut session = client
            .connect(server_device.id(), &endpoint(restarted.local_addr()))
            .await
            .unwrap();
        assert_eq!(session.call(mutation).await.unwrap(), reply);
        assert_eq!(handler.applied.load(Ordering::SeqCst), 1);
        restarted.stop().await.unwrap();
    }

    #[tokio::test]
    async fn tcp_tls_rejects_both_unknown_pins_and_disconnects_revocation() {
        let server_device = synthetic_device(3);
        let client_device = synthetic_device(4);
        let server_tls = TlsIdentity::generate().unwrap();
        let client_tls = TlsIdentity::generate().unwrap();
        let wrong_tls = TlsIdentity::generate().unwrap();
        let server_pins = Arc::new(PinRegistry::new());
        let wrong_server_pins = Arc::new(PinRegistry::new());
        let client_pins = Arc::new(PinRegistry::new());
        authorize(&wrong_server_pins, &server_device, &wrong_tls);
        authorize(&client_pins, &server_device, &server_tls);
        let handler = Arc::new(Handler::new());
        let server = start_server(
            &server_tls,
            server_pins.clone(),
            handler,
            Arc::new(OperationJournal::in_memory(10).unwrap()),
        )
        .await;
        let wrong_pin_client = PeerControlClient::new(
            client_tls.clone(),
            wrong_server_pins,
            network(server.local_addr()),
        );
        let client = PeerControlClient::new(
            client_tls.clone(),
            client_pins,
            network(server.local_addr()),
        );
        assert!(matches!(
            wrong_pin_client
                .connect(server_device.id(), &endpoint(server.local_addr()))
                .await,
            Err(NetError::Authentication)
        ));
        assert!(matches!(
            client
                .connect(server_device.id(), &endpoint(server.local_addr()))
                .await,
            Err(NetError::Authentication)
        ));
        authorize(&server_pins, &client_device, &client_tls);
        let mut live = client
            .connect(server_device.id(), &endpoint(server.local_addr()))
            .await
            .unwrap();
        server_pins.revoke(client_device.id()).unwrap();
        assert!(live.ping(1).await.is_err());
        assert!(matches!(
            client
                .connect(server_device.id(), &endpoint(server.local_addr()))
                .await,
            Err(NetError::Authentication)
        ));
        assert!(matches!(
            server_pins.authorize(
                &client_tls.binding(&client_device, 1).unwrap(),
                client_device.public_keys()
            ),
            Err(NetError::Replay)
        ));
        server.stop().await.unwrap();
    }

    #[tokio::test]
    async fn rejects_tampered_certificate_even_with_same_spki_pin() {
        let server_device = synthetic_device(5);
        let client_device = synthetic_device(6);
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519).unwrap();
        let original = TlsIdentity::generate_with_key(&key).unwrap();
        let mut changed = original.certificate().as_ref().to_vec();
        *changed.last_mut().unwrap() ^= 1;
        let tampered = TlsIdentity::from_der(
            changed.into(),
            rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )
        .unwrap();
        assert_eq!(original.pin(), tampered.pin());
        let client_identity = TlsIdentity::generate().unwrap();
        let server_pins = Arc::new(PinRegistry::new());
        let client_pins = Arc::new(PinRegistry::new());
        authorize(&server_pins, &client_device, &client_identity);
        authorize(&client_pins, &server_device, &original);
        let server = start_server(
            &tampered,
            server_pins,
            Arc::new(Handler::new()),
            Arc::new(OperationJournal::in_memory(10).unwrap()),
        )
        .await;
        let client =
            PeerControlClient::new(client_identity, client_pins, network(server.local_addr()));
        assert!(matches!(
            client
                .connect(server_device.id(), &endpoint(server.local_addr()))
                .await,
            Err(NetError::Authentication)
        ));
        server.stop().await.unwrap();
    }

    #[tokio::test]
    async fn rejects_oversized_and_nondeterministic_frames() {
        let oversized = u32::try_from(MAX_FRAME_BYTES + 1).unwrap().to_be_bytes();
        assert!(matches!(
            read_frame::<ControlMessage>(&mut oversized.as_slice()).await,
            Err(NetError::Protocol)
        ));
        let mut wire: &[u8] = &[0, 0, 0, 2, 0x18, 1];
        assert!(matches!(
            read_frame::<ControlMessage>(&mut wire).await,
            Err(NetError::Protocol)
        ));
    }
}
