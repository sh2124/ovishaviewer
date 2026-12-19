//! The QUIC link: one connection, one bidirectional stream of [`Message`]s.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use bytes::BytesMut;
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::{ClientConfig, Connection, Endpoint, RecvStream, SendStream, ServerConfig, TransportConfig};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime};

use std::sync::atomic::{AtomicU32, Ordering};

use crate::auth;
use crate::{ALPN, MAX_MESSAGE, Message, NetError, Result};

/// One end of a live link.
pub struct Session {
    pub conn: Connection,
    pub writer: MsgWriter,
    pub reader: MsgReader,
    /// The other side's display name.
    pub peer_name: String,
    /// Host screen size, as the host announced it (zero on the host side).
    pub width: u32,
    pub height: u32,
    /// Whether the host accepts mouse and keyboard input in this session.
    pub control: bool,
    _endpoint: Endpoint,
}

impl Session {
    pub fn remote_address(&self) -> SocketAddr {
        self.conn.remote_address()
    }

    /// QUIC's own round-trip estimate.
    pub fn rtt(&self) -> Duration {
        self.conn.rtt()
    }
}

/// Sends messages on the link's stream.
pub struct MsgWriter(pub(crate) SendStream);

impl MsgWriter {
    pub async fn send(&mut self, msg: &Message) -> Result<()> {
        self.0.write_all(&msg.encode()).await.map_err(|e| NetError::Closed(e.to_string()))
    }
}

/// Receives messages from the link's stream.
pub struct MsgReader(pub(crate) RecvStream);

impl MsgReader {
    pub async fn recv(&mut self) -> Result<Message> {
        let mut len = [0u8; 4];
        self.0.read_exact(&mut len).await.map_err(|e| NetError::Closed(e.to_string()))?;
        let len = u32::from_be_bytes(len) as usize;
        if len == 0 || len > MAX_MESSAGE {
            return Err(NetError::Protocol(format!("message length {len} out of range")));
        }
        let mut body = BytesMut::zeroed(len);
        self.0.read_exact(&mut body).await.map_err(|e| NetError::Closed(e.to_string()))?;
        Message::decode(body.freeze())
    }
}

fn transport() -> Arc<TransportConfig> {
    let mut t = TransportConfig::default();
    t.keep_alive_interval(Some(Duration::from_secs(2)));
    t.max_idle_timeout(Some(Duration::from_secs(10).try_into().expect("10 s fits")));
    // Room for a few keyframes in flight on a fast LAN.
    t.stream_receive_window((8u32 * 1024 * 1024).into());
    t.receive_window((16u32 * 1024 * 1024).into());
    t.send_window(16 * 1024 * 1024);
    Arc::new(t)
}

pub(crate) fn server_config(alpn: &[u8]) -> Result<ServerConfig> {
    let cert = rcgen::generate_simple_self_signed(vec!["ovishaviewer".into()])
        .map_err(|e| NetError::Tls(e.to_string()))?;
    let key = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
    let mut tls = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| NetError::Tls(e.to_string()))?
        .with_no_client_auth()
        .with_single_cert(vec![cert.cert.der().clone()], key.into())
        .map_err(|e| NetError::Tls(e.to_string()))?;
    tls.alpn_protocols = vec![alpn.to_vec()];
    let quic = QuicServerConfig::try_from(tls).map_err(|e| NetError::Tls(e.to_string()))?;
    let mut config = ServerConfig::with_crypto(Arc::new(quic));
    config.transport_config(transport());
    Ok(config)
}

pub(crate) fn client_config(alpn: &[u8]) -> Result<ClientConfig> {
    let mut tls = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| NetError::Tls(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyCert(provider())))
        .with_no_client_auth();
    tls.alpn_protocols = vec![alpn.to_vec()];
    let quic = QuicClientConfig::try_from(tls).map_err(|e| NetError::Tls(e.to_string()))?;
    let mut config = ClientConfig::new(Arc::new(quic));
    config.transport_config(transport());
    Ok(config)
}

/// A UDP endpoint for a viewer. Use one endpoint for both the ID server and the host,
/// so the hole the router opens for one also fits the other.
pub fn client_endpoint(ipv6: bool) -> Result<Endpoint> {
    let bind: SocketAddr =
        if ipv6 { "[::]:0".parse().expect("valid") } else { (Ipv4Addr::UNSPECIFIED, 0).into() };
    let mut endpoint = Endpoint::client(bind)?;
    endpoint.set_default_client_config(client_config(ALPN)?);
    Ok(endpoint)
}

// ring builds everywhere without cmake or nasm (aws-lc-rs needs both on Windows). It lacks
// post-quantum key exchange; the Noise layer in sprint 3 is where the security decision lives.
#[allow(deprecated)]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Accepts viewers. Listens on UDP, all IPv4 interfaces.
pub struct Host {
    endpoint: Endpoint,
    failures: AtomicU32,
}

impl Host {
    /// Starts listening. Port 0 picks a free port.
    pub fn bind(port: u16) -> Result<Host> {
        let mut endpoint =
            Endpoint::server(server_config(ALPN)?, SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?;
        // The same socket also dials out (ID server, hole punching), so the address the
        // ID server sees is the one viewers can reach.
        endpoint.set_default_client_config(client_config(ALPN)?);
        Ok(Host { endpoint, failures: AtomicU32::new(0) })
    }

    /// The UDP endpoint, for talking to the ID server from the same port.
    pub fn endpoint(&self) -> Endpoint {
        self.endpoint.clone()
    }

    pub fn local_port(&self) -> Result<u16> {
        Ok(self.endpoint.local_addr()?.port())
    }

    /// Waits for the next viewer and checks its password proof. A good viewer gets
    /// `Welcome`; a wrong one gets `Denied` and this returns [`NetError::Denied`].
    /// Each wrong attempt makes the next one wait a little longer (up to 10 s).
    pub async fn accept(
        &self,
        name: &str,
        width: u32,
        height: u32,
        password: &str,
        control: bool,
    ) -> Result<Session> {
        let incoming =
            self.endpoint.accept().await.ok_or_else(|| NetError::Closed("listener stopped".into()))?;
        let conn = incoming.await.map_err(|e| NetError::Connect(e.to_string()))?;
        let (send, recv) = conn.accept_bi().await.map_err(|e| NetError::Closed(e.to_string()))?;
        let (mut writer, mut reader) = (MsgWriter(send), MsgReader(recv));
        let (peer_name, viewer_proof) =
            match tokio::time::timeout(Duration::from_secs(5), reader.recv()).await {
                Ok(Ok(Message::Hello { name, proof })) => (name, proof),
                Ok(Ok(other)) => return Err(NetError::Protocol(format!("expected Hello, got {other:?}"))),
                Ok(Err(e)) => return Err(e),
                Err(_) => return Err(NetError::Protocol("viewer sent no Hello".into())),
            };
        let exporter = exporter(&conn)?;
        if !auth::verify(password, auth::VIEWER, &exporter, &viewer_proof) {
            let n = self.failures.fetch_add(1, Ordering::Relaxed) + 1;
            tokio::time::sleep(Duration::from_secs(u64::from(n.min(10)))).await;
            let _ = writer.send(&Message::Denied { reason: "wrong password".into() }).await;
            let _ = writer.0.finish();
            // Give the refusal a moment to arrive before the connection is dropped.
            tokio::time::sleep(Duration::from_millis(200)).await;
            return Err(NetError::Denied(format!("\"{peer_name}\" gave a wrong password")));
        }
        self.failures.store(0, Ordering::Relaxed);
        let proof = auth::proof(password, auth::HOST, &exporter);
        writer.send(&Message::Welcome { name: name.into(), width, height, control, proof }).await?;
        Ok(Session {
            conn,
            writer,
            reader,
            peer_name,
            width: 0,
            height: 0,
            control,
            _endpoint: self.endpoint.clone(),
        })
    }
}

impl Host {
    /// Answers the next connection attempt with `Denied { reason }`, for example while
    /// another viewer is already connected. No password is checked or needed.
    pub async fn refuse_next(&self, reason: &str) -> Result<()> {
        let incoming =
            self.endpoint.accept().await.ok_or_else(|| NetError::Closed("listener stopped".into()))?;
        let conn = incoming.await.map_err(|e| NetError::Connect(e.to_string()))?;
        let (send, recv) = conn.accept_bi().await.map_err(|e| NetError::Closed(e.to_string()))?;
        let (mut writer, mut reader) = (MsgWriter(send), MsgReader(recv));
        let _ = tokio::time::timeout(Duration::from_secs(5), reader.recv()).await;
        writer.send(&Message::Denied { reason: reason.into() }).await?;
        let _ = writer.0.finish();
        tokio::time::sleep(Duration::from_millis(200)).await;
        Ok(())
    }
}

/// Connects to a host, proves the password and checks the host's proof.
pub async fn connect(addr: SocketAddr, name: &str, password: &str) -> Result<Session> {
    connect_with(client_endpoint(addr.is_ipv6())?, addr, name, password, Duration::from_secs(5)).await
}

/// Like [`connect`], from an existing endpoint, waiting up to `wait` for the host to answer
/// (longer when a router hole is still being punched).
pub async fn connect_with(
    endpoint: Endpoint,
    addr: SocketAddr,
    name: &str,
    password: &str,
    wait: Duration,
) -> Result<Session> {
    let connecting = endpoint.connect(addr, "ovishaviewer").map_err(|e| NetError::Connect(e.to_string()))?;
    let conn = tokio::time::timeout(wait, connecting)
        .await
        .map_err(|_| NetError::Connect(format!("no answer from {addr} within {} s", wait.as_secs())))?
        .map_err(|e| NetError::Connect(e.to_string()))?;
    let (send, recv) = conn.open_bi().await.map_err(|e| NetError::Closed(e.to_string()))?;
    let (mut writer, mut reader) = (MsgWriter(send), MsgReader(recv));
    let exporter = exporter(&conn)?;
    let proof = auth::proof(password, auth::VIEWER, &exporter);
    writer.send(&Message::Hello { name: name.into(), proof }).await?;
    // Wrong passwords are answered slowly on purpose, so allow for that.
    match tokio::time::timeout(Duration::from_secs(15), reader.recv()).await {
        Ok(Ok(Message::Welcome { name, width, height, control, proof })) => {
            if !auth::verify(password, auth::HOST, &exporter, &proof) {
                conn.close(1u32.into(), b"host not verified");
                return Err(NetError::HostNotVerified);
            }
            Ok(Session { conn, writer, reader, peer_name: name, width, height, control, _endpoint: endpoint })
        }
        Ok(Ok(Message::Denied { reason })) => Err(NetError::Denied(reason)),
        Ok(Ok(other)) => Err(NetError::Protocol(format!("expected Welcome, got {other:?}"))),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(NetError::Protocol("host sent no Welcome".into())),
    }
}

fn exporter(conn: &Connection) -> Result<[u8; 32]> {
    let mut out = [0u8; 32];
    conn.export_keying_material(&mut out, auth::EXPORTER_LABEL, b"")
        .map_err(|_| NetError::Tls("could not derive session keys".into()))?;
    Ok(out)
}

/// Accepts any server certificate: the certificate is throwaway, and identity is proved
/// by the password exchange bound to this TLS session (see [`crate::auth`]).
#[derive(Debug)]
struct AcceptAnyCert(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AcceptAnyCert {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;

    #[tokio::test]
    async fn host_and_viewer_exchange_frames_over_loopback() {
        let host = Host::bind(0).unwrap();
        let port = host.local_port().unwrap();
        let server = tokio::spawn(async move {
            let mut s = host.accept("host-pc", 1280, 720, "abc-def-ghj", true).await.unwrap();
            assert_eq!(s.peer_name, "viewer-pc");
            for seq in 0..20u64 {
                let data = Bytes::from(vec![seq as u8; 50_000]);
                s.writer
                    .send(&Message::Frame { seq, captured_us: seq, keyframe: seq == 0, data })
                    .await
                    .unwrap();
            }
            // Answer one ping, then wait for the viewer to hang up.
            match s.reader.recv().await.unwrap() {
                Message::Ping { t_us } => s.writer.send(&Message::Pong { t_us, peer_us: 5 }).await.unwrap(),
                m => panic!("unexpected {m:?}"),
            }
            s.conn.closed().await;
        });

        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut v = connect(addr, "viewer-pc", "ABC DEF GHJ").await.unwrap();
        assert_eq!((v.peer_name.as_str(), v.width, v.height, v.control), ("host-pc", 1280, 720, true));
        for want in 0..20u64 {
            match v.reader.recv().await.unwrap() {
                Message::Frame { seq, data, .. } => {
                    assert_eq!(seq, want);
                    assert_eq!(data.len(), 50_000);
                    assert!(data.iter().all(|&b| b == want as u8));
                }
                m => panic!("unexpected {m:?}"),
            }
        }
        v.writer.send(&Message::Ping { t_us: 77 }).await.unwrap();
        assert_eq!(v.reader.recv().await.unwrap(), Message::Pong { t_us: 77, peer_us: 5 });
        v.conn.close(0u32.into(), b"done");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn wrong_password_is_refused() {
        let host = Host::bind(0).unwrap();
        let port = host.local_port().unwrap();
        let server = tokio::spawn(async move { host.accept("host-pc", 1, 1, "right-one", true).await });
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        match connect(addr, "viewer-pc", "wrong-one").await {
            Err(NetError::Denied(reason)) => assert_eq!(reason, "wrong password"),
            Err(e) => panic!("expected Denied, got {e}"),
            Ok(_) => panic!("a wrong password was accepted"),
        }
        assert!(matches!(server.await.unwrap(), Err(NetError::Denied(_))));
    }

    #[tokio::test]
    async fn connecting_to_nothing_fails_quickly() {
        // Nothing listens on this port: the attempt must end with an error, not hang.
        let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let started = std::time::Instant::now();
        assert!(connect(free, "viewer", "x").await.is_err());
        assert!(started.elapsed() < Duration::from_secs(8));
    }
}
