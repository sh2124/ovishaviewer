//! The QUIC link: one connection, one bidirectional stream of [`Message`]s.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use bytes::BytesMut;
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::{ClientConfig, Connection, Endpoint, RecvStream, SendStream, ServerConfig, TransportConfig};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime};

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
pub struct MsgWriter(SendStream);

impl MsgWriter {
    pub async fn send(&mut self, msg: &Message) -> Result<()> {
        self.0.write_all(&msg.encode()).await.map_err(|e| NetError::Closed(e.to_string()))
    }
}

/// Receives messages from the link's stream.
pub struct MsgReader(RecvStream);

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

// ring builds everywhere without cmake or nasm (aws-lc-rs needs both on Windows). It lacks
// post-quantum key exchange; the Noise layer in sprint 3 is where the security decision lives.
#[allow(deprecated)]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Accepts viewers. Listens on UDP, all IPv4 interfaces.
pub struct Host {
    endpoint: Endpoint,
}

impl Host {
    /// Starts listening. Port 0 picks a free port.
    pub fn bind(port: u16) -> Result<Host> {
        let cert = rcgen::generate_simple_self_signed(vec!["ovishaviewer".into()])
            .map_err(|e| NetError::Tls(e.to_string()))?;
        let key = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
        let mut tls = rustls::ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| NetError::Tls(e.to_string()))?
            .with_no_client_auth()
            .with_single_cert(vec![cert.cert.der().clone()], key.into())
            .map_err(|e| NetError::Tls(e.to_string()))?;
        tls.alpn_protocols = vec![ALPN.to_vec()];
        let quic = QuicServerConfig::try_from(tls).map_err(|e| NetError::Tls(e.to_string()))?;
        let mut config = ServerConfig::with_crypto(Arc::new(quic));
        config.transport_config(transport());
        let endpoint = Endpoint::server(config, SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?;
        Ok(Host { endpoint })
    }

    pub fn local_port(&self) -> Result<u16> {
        Ok(self.endpoint.local_addr()?.port())
    }

    /// Waits for the next viewer, reads its `Hello` and answers `Welcome`.
    pub async fn accept(&self, name: &str, width: u32, height: u32) -> Result<Session> {
        let incoming =
            self.endpoint.accept().await.ok_or_else(|| NetError::Closed("listener stopped".into()))?;
        let conn = incoming.await.map_err(|e| NetError::Connect(e.to_string()))?;
        let (send, recv) = conn.accept_bi().await.map_err(|e| NetError::Closed(e.to_string()))?;
        let (mut writer, mut reader) = (MsgWriter(send), MsgReader(recv));
        let peer_name = match tokio::time::timeout(Duration::from_secs(5), reader.recv()).await {
            Ok(Ok(Message::Hello { name })) => name,
            Ok(Ok(other)) => return Err(NetError::Protocol(format!("expected Hello, got {other:?}"))),
            Ok(Err(e)) => return Err(e),
            Err(_) => return Err(NetError::Protocol("viewer sent no Hello".into())),
        };
        writer.send(&Message::Welcome { name: name.into(), width, height }).await?;
        Ok(Session { conn, writer, reader, peer_name, width: 0, height: 0, _endpoint: self.endpoint.clone() })
    }
}

/// Connects to a host, says `Hello` and waits for `Welcome`.
pub async fn connect(addr: SocketAddr, name: &str) -> Result<Session> {
    let mut tls = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| NetError::Tls(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyCert(provider())))
        .with_no_client_auth();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let quic = QuicClientConfig::try_from(tls).map_err(|e| NetError::Tls(e.to_string()))?;
    let mut config = ClientConfig::new(Arc::new(quic));
    config.transport_config(transport());

    let bind: SocketAddr =
        if addr.is_ipv6() { "[::]:0".parse().expect("valid") } else { (Ipv4Addr::UNSPECIFIED, 0).into() };
    let mut endpoint = Endpoint::client(bind)?;
    endpoint.set_default_client_config(config);

    let connecting = endpoint.connect(addr, "ovishaviewer").map_err(|e| NetError::Connect(e.to_string()))?;
    let conn = tokio::time::timeout(Duration::from_secs(5), connecting)
        .await
        .map_err(|_| NetError::Connect(format!("no answer from {addr} within 5 s")))?
        .map_err(|e| NetError::Connect(e.to_string()))?;
    let (send, recv) = conn.open_bi().await.map_err(|e| NetError::Closed(e.to_string()))?;
    let (mut writer, mut reader) = (MsgWriter(send), MsgReader(recv));
    writer.send(&Message::Hello { name: name.into() }).await?;
    match tokio::time::timeout(Duration::from_secs(5), reader.recv()).await {
        Ok(Ok(Message::Welcome { name, width, height })) => {
            Ok(Session { conn, writer, reader, peer_name: name, width, height, _endpoint: endpoint })
        }
        Ok(Ok(other)) => Err(NetError::Protocol(format!("expected Welcome, got {other:?}"))),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(NetError::Protocol("host sent no Welcome".into())),
    }
}

/// Accepts any server certificate. Only for sprint 2 on a trusted LAN: sprint 3 puts
/// the Noise handshake with pinned device keys on top, which is what proves identity.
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
            let mut s = host.accept("host-pc", 1280, 720).await.unwrap();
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
        let mut v = connect(addr, "viewer-pc").await.unwrap();
        assert_eq!((v.peer_name.as_str(), v.width, v.height), ("host-pc", 1280, 720));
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
    async fn connecting_to_nothing_fails_quickly() {
        // Nothing listens on this port: the attempt must end with an error, not hang.
        let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let started = std::time::Instant::now();
        assert!(connect(free, "viewer").await.is_err());
        assert!(started.elapsed() < Duration::from_secs(8));
    }
}
