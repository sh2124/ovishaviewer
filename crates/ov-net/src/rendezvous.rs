//! The ID server ("rendezvous") and the two clients that use it.
//!
//! The server is tiny on purpose. It stores only, per device, the 9-digit ID and its
//! public key (so nobody else can take that ID), and while a device is online, the
//! address the internet sees it at. Screens, input, passwords and files never pass
//! through it: once a viewer has found a host, the two talk directly.
//!
//! Getting through home routers (NAT) works by "hole punching":
//!
//! 1. the host keeps a connection open to the server from the same UDP port it accepts
//!    viewers on, so its router keeps a mapping for that port;
//! 2. a viewer asks the server for an ID, from the UDP port it will connect from;
//! 3. the server tells the host the viewer's address (`Punch`) and the viewer the
//!    host's (`Found`);
//! 4. both send packets to each other at once. Each router sees its own computer
//!    sending first, so it lets the other side's packets in.
//!
//! This works with most home and mobile routers. Routers that pick a new port for each
//! destination ("symmetric NAT") need the relay, which is not built yet.

use std::collections::HashMap;
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use quinn::{Connection, Endpoint};
use tokio::sync::mpsc;

use crate::identity::{DeviceIdentity, id_from_public_key, verify_signature};
use crate::link::{client_config, server_config};
use crate::{Message, MsgReader, MsgWriter, NetError, Result};

/// UDP port the ID server listens on by default.
pub const DEFAULT_SERVER_PORT: u16 = 21116;

/// ALPN for the ID server, so it can share nothing by accident with a viewer link.
pub const RV_ALPN: &[u8] = b"ovishaviewer-rv/0";

const REGISTER_CONTEXT: &[u8] = b"ovishaviewer-register-v1";
/// How far a registration's clock may be from the server's.
const MAX_CLOCK_SKEW: u64 = 300;
/// Lookups allowed on one connection, so IDs can't be scanned quickly.
const MAX_LOOKUPS: u32 = 10;

/// The refusal reason when a different key already owns this ID.
pub const ID_TAKEN: &str = "this ID belongs to another device";

fn register_message(public_key: &[u8; 32], timestamp: u64) -> Vec<u8> {
    let mut m = Vec::with_capacity(REGISTER_CONTEXT.len() + 40);
    m.extend_from_slice(REGISTER_CONTEXT);
    m.extend_from_slice(public_key);
    m.extend_from_slice(&timestamp.to_be_bytes());
    m
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

async fn open(endpoint: &Endpoint, server: SocketAddr) -> Result<(Connection, MsgWriter, MsgReader)> {
    let connecting = endpoint
        .connect_with(client_config(RV_ALPN)?, server, "ovishaviewer-id")
        .map_err(|e| NetError::Connect(e.to_string()))?;
    let conn = tokio::time::timeout(Duration::from_secs(5), connecting)
        .await
        .map_err(|_| NetError::Connect(format!("ID server {server} did not answer within 5 s")))?
        .map_err(|e| NetError::Connect(format!("ID server {server}: {e}")))?;
    let (send, recv) = conn.open_bi().await.map_err(|e| NetError::Closed(e.to_string()))?;
    Ok((conn, MsgWriter(send), MsgReader(recv)))
}

async fn recv_within(reader: &mut MsgReader, secs: u64) -> Result<Message> {
    tokio::time::timeout(Duration::from_secs(secs), reader.recv())
        .await
        .map_err(|_| NetError::Protocol("the ID server did not reply".into()))?
}

// ---------------------------------------------------------------- host side

/// A host's open line to the ID server.
pub struct Presence {
    /// Our 9-digit ID.
    pub id: u32,
    /// Where the internet sees us (our router's public address and port).
    pub public_addr: SocketAddr,
    conn: Connection,
    reader: MsgReader,
    _writer: MsgWriter,
}

impl Presence {
    /// Registers this device as online. `endpoint` must be the one viewers connect to
    /// ([`crate::Host::endpoint`]), so the address the server sees is the right one.
    pub async fn register(
        endpoint: &Endpoint,
        server: SocketAddr,
        identity: &DeviceIdentity,
    ) -> Result<Presence> {
        let (conn, mut writer, mut reader) = open(endpoint, server).await?;
        let public_key = identity.public_key();
        let timestamp = now();
        let signature = identity.sign(&register_message(&public_key, timestamp));
        writer.send(&Message::Register { public_key, timestamp, signature }).await?;
        match recv_within(&mut reader, 10).await? {
            Message::Registered { id, public_addr } => {
                if id != identity.id() {
                    return Err(NetError::Protocol("the ID server gave back a different ID".into()));
                }
                Ok(Presence { id, public_addr, conn, reader, _writer: writer })
            }
            Message::Denied { reason } => Err(NetError::Denied(reason)),
            other => Err(NetError::Protocol(format!("expected Registered, got {other:?}"))),
        }
    }

    /// Waits until a viewer asks for us, and returns that viewer's public address.
    /// An error means the line to the server dropped: register again.
    pub async fn next_punch(&mut self) -> Result<SocketAddr> {
        loop {
            match self.reader.recv().await? {
                Message::Punch { addr } => return Ok(addr),
                Message::Ping { .. } | Message::Pong { .. } => {}
                other => return Err(NetError::Protocol(format!("unexpected {other:?} from the ID server"))),
            }
        }
    }

    pub fn close(&self) {
        self.conn.close(0u32.into(), b"bye");
    }
}

/// Sends a few packets from `endpoint` to `addr` so our router lets that address in.
/// The attempt itself is expected to fail; it is the outgoing packets that matter.
pub fn punch(endpoint: &Endpoint, addr: SocketAddr) {
    let Ok(config) = client_config(RV_ALPN) else { return };
    if let Ok(connecting) = endpoint.connect_with(config, addr, "ovishaviewer-punch") {
        tokio::spawn(async move {
            if let Ok(Ok(conn)) = tokio::time::timeout(Duration::from_secs(3), connecting).await {
                conn.close(0u32.into(), b"punch");
            }
        });
    }
}

// -------------------------------------------------------------- viewer side

/// A host the ID server knows is online.
#[derive(Debug, Clone, Copy)]
pub struct Found {
    pub addr: SocketAddr,
    pub public_key: [u8; 32],
}

/// Asks the ID server where `id` is. Use the same `endpoint` to connect afterwards:
/// the server tells the host to open its router for this endpoint's address.
pub async fn lookup(endpoint: &Endpoint, server: SocketAddr, id: u32) -> Result<Option<Found>> {
    let (conn, mut writer, mut reader) = open(endpoint, server).await?;
    writer.send(&Message::Lookup { id }).await?;
    let answer = recv_within(&mut reader, 10).await;
    conn.close(0u32.into(), b"done");
    match answer? {
        Message::Found { addr, public_key } => {
            // The server can't hand us someone else's key: the ID is derived from it.
            if id_from_public_key(&public_key) != id {
                return Err(NetError::Protocol(
                    "the ID server answered with a key that doesn't match the ID".into(),
                ));
            }
            Ok(Some(Found { addr, public_key }))
        }
        Message::NotFound => Ok(None),
        Message::Denied { reason } => Err(NetError::Denied(reason)),
        other => Err(NetError::Protocol(format!("expected Found, got {other:?}"))),
    }
}

// --------------------------------------------------------------- the server

struct Online {
    addr: SocketAddr,
    public_key: [u8; 32],
    punch: mpsc::Sender<SocketAddr>,
    conn_id: usize,
}

#[derive(Default)]
struct State {
    /// ID → public key, kept forever (and in the data file).
    keys: HashMap<u32, [u8; 32]>,
    /// ID → where it is now, only while its connection is open.
    online: HashMap<u32, Online>,
}

/// The ID server.
pub struct IdServer {
    endpoint: Endpoint,
    state: Arc<Mutex<State>>,
    data: Option<PathBuf>,
}

impl IdServer {
    /// Listens on `port` (0 picks one). `data` is the file that keeps IDs and public
    /// keys across restarts, one `id hex-key` line each; `None` keeps them in memory.
    pub fn bind(port: u16, data: Option<PathBuf>) -> Result<IdServer> {
        let mut state = State::default();
        if let Some(path) = &data {
            match std::fs::read_to_string(path) {
                Ok(text) => {
                    for line in text.lines() {
                        if let Some((id, key)) = parse_line(line) {
                            state.keys.insert(id, key);
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        let endpoint =
            Endpoint::server(server_config(RV_ALPN)?, SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?;
        Ok(IdServer { endpoint, state: Arc::new(Mutex::new(state)), data })
    }

    pub fn local_port(&self) -> Result<u16> {
        Ok(self.endpoint.local_addr()?.port())
    }

    /// How many devices it knows, and how many are online.
    pub fn counts(&self) -> (usize, usize) {
        let s = self.state.lock().expect("state lock");
        (s.keys.len(), s.online.len())
    }

    /// Serves until the endpoint is closed.
    pub async fn run(self: Arc<Self>) {
        while let Some(incoming) = self.endpoint.accept().await {
            let server = self.clone();
            tokio::spawn(async move {
                if let Ok(conn) = incoming.await {
                    let _ = server.serve(conn).await;
                }
            });
        }
    }

    async fn serve(&self, conn: Connection) -> Result<()> {
        let (send, recv) = tokio::time::timeout(Duration::from_secs(5), conn.accept_bi())
            .await
            .map_err(|_| NetError::Protocol("no stream".into()))?
            .map_err(|e| NetError::Closed(e.to_string()))?;
        let (mut writer, mut reader) = (MsgWriter(send), MsgReader(recv));
        let mut lookups = 0;
        loop {
            let msg = match tokio::time::timeout(Duration::from_secs(30), reader.recv()).await {
                Ok(m) => m?,
                Err(_) => return Ok(()),
            };
            match msg {
                Message::Register { public_key, timestamp, signature } => {
                    return self.host_line(conn, writer, reader, public_key, timestamp, signature).await;
                }
                Message::Lookup { id } => {
                    lookups += 1;
                    if lookups > MAX_LOOKUPS {
                        return refuse(writer, "too many lookups").await;
                    }
                    let viewer = conn.remote_address();
                    let found = {
                        let s = self.state.lock().expect("state lock");
                        s.online.get(&id).map(|o| {
                            let _ = o.punch.try_send(viewer);
                            (o.addr, o.public_key)
                        })
                    };
                    let reply = match found {
                        Some((addr, public_key)) => Message::Found { addr, public_key },
                        None => Message::NotFound,
                    };
                    writer.send(&reply).await?;
                }
                Message::Ping { t_us } => writer.send(&Message::Pong { t_us, peer_us: 0 }).await?,
                other => return Err(NetError::Protocol(format!("unexpected {other:?}"))),
            }
        }
    }

    async fn host_line(
        &self,
        conn: Connection,
        mut writer: MsgWriter,
        mut reader: MsgReader,
        public_key: [u8; 32],
        timestamp: u64,
        signature: [u8; 64],
    ) -> Result<()> {
        if now().abs_diff(timestamp) > MAX_CLOCK_SKEW {
            return refuse(writer, "this computer's clock is more than 5 minutes off").await;
        }
        if !verify_signature(&public_key, &register_message(&public_key, timestamp), &signature) {
            return refuse(writer, "bad signature").await;
        }
        let id = id_from_public_key(&public_key);
        let addr = conn.remote_address();
        let (tx, mut rx) = mpsc::channel(16);
        let conn_id = conn.stable_id();
        let new_key = {
            let mut s = self.state.lock().expect("state lock");
            match s.keys.get(&id) {
                Some(k) if *k != public_key => None,
                Some(_) => Some(false),
                None => {
                    s.keys.insert(id, public_key);
                    Some(true)
                }
            }
            .inspect(|_| {
                s.online.insert(id, Online { addr, public_key, punch: tx, conn_id });
            })
        };
        let Some(new_key) = new_key else {
            return refuse(writer, ID_TAKEN).await;
        };
        if new_key {
            self.save(id, &public_key);
        }
        writer.send(&Message::Registered { id, public_addr: addr }).await?;

        let result = loop {
            tokio::select! {
                msg = reader.recv() => match msg {
                    Ok(Message::Ping { t_us }) => {
                        if let Err(e) = writer.send(&Message::Pong { t_us, peer_us: 0 }).await { break Err(e) }
                    }
                    Ok(_) => {}
                    Err(e) => break Err(e),
                },
                viewer = rx.recv() => match viewer {
                    Some(addr) => {
                        if let Err(e) = writer.send(&Message::Punch { addr }).await { break Err(e) }
                    }
                    None => break Ok(()),
                },
            }
        };
        let mut s = self.state.lock().expect("state lock");
        if s.online.get(&id).is_some_and(|o| o.conn_id == conn_id) {
            s.online.remove(&id);
        }
        result
    }

    fn save(&self, id: u32, public_key: &[u8; 32]) {
        let Some(path) = &self.data else { return };
        let line = format!("{id} {}\n", hex(public_key));
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(line.as_bytes()));
        if let Err(e) = written {
            eprintln!("could not save ID {id} to {}: {e}", path.display());
        }
    }
}

/// Sends `Denied` and gives it time to arrive before the connection is dropped.
async fn refuse(mut writer: MsgWriter, reason: &str) -> Result<()> {
    writer.send(&Message::Denied { reason: reason.into() }).await?;
    let _ = writer.0.finish();
    tokio::time::sleep(Duration::from_millis(500)).await;
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn parse_line(line: &str) -> Option<(u32, [u8; 32])> {
    let (id, key) = line.trim().split_once(' ')?;
    let id: u32 = id.parse().ok()?;
    if key.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&key[i * 2..i * 2 + 2], 16).ok()?;
    }
    (id_from_public_key(&out) == id).then_some((id, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Host;

    fn local(port: u16) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, port))
    }

    #[tokio::test]
    async fn register_lookup_and_connect_by_id() {
        let dir = std::env::temp_dir().join(format!("ovv-rv-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let data = dir.join("ids.txt");
        let _ = std::fs::remove_file(&data);

        let server = Arc::new(IdServer::bind(0, Some(data.clone())).unwrap());
        let server_addr = local(server.local_port().unwrap());
        tokio::spawn(server.clone().run());

        let host = Arc::new(Host::bind(0).unwrap());
        let identity = DeviceIdentity::generate().unwrap();
        let mut presence = Presence::register(&host.endpoint(), server_addr, &identity).await.unwrap();
        assert_eq!(presence.id, identity.id());
        assert_eq!(presence.public_addr.port(), host.local_port().unwrap());
        assert_eq!(server.counts(), (1, 1));

        let h = host.clone();
        let accepting = tokio::spawn(async move { h.accept("host", 640, 480, "pw-123", true).await });

        let viewer = crate::link::client_endpoint(false).unwrap();
        let found = lookup(&viewer, server_addr, identity.id()).await.unwrap().expect("host is online");
        assert_eq!(found.public_key, identity.public_key());
        // The host is told who is coming.
        let punch_to =
            tokio::time::timeout(Duration::from_secs(2), presence.next_punch()).await.unwrap().unwrap();
        assert_eq!(punch_to.port(), viewer.local_addr().unwrap().port());

        let addr = local(found.addr.port());
        let session = crate::link::connect_with(viewer, addr, "viewer", "pw-123", Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(session.width, 640);
        accepting.await.unwrap().unwrap();

        // Unknown IDs and IDs that are offline are both "not found".
        let other = crate::link::client_endpoint(false).unwrap();
        assert!(lookup(&other, server_addr, 123_456_789).await.unwrap().is_none());
        presence.close();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(server.counts(), (1, 0));
        assert!(lookup(&other, server_addr, identity.id()).await.unwrap().is_none());

        // The key is remembered across restarts.
        let again = IdServer::bind(0, Some(data.clone())).unwrap();
        assert_eq!(again.counts(), (1, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn bad_signature_and_lookup_flood_are_refused() {
        let server = Arc::new(IdServer::bind(0, None).unwrap());
        let server_addr = local(server.local_port().unwrap());
        tokio::spawn(server.clone().run());

        let endpoint = crate::link::client_endpoint(false).unwrap();
        let (_conn, mut w, mut r) = open(&endpoint, server_addr).await.unwrap();
        let identity = DeviceIdentity::generate().unwrap();
        let ts = now();
        let mut signature = identity.sign(&register_message(&identity.public_key(), ts));
        signature[0] ^= 1;
        w.send(&Message::Register { public_key: identity.public_key(), timestamp: ts, signature })
            .await
            .unwrap();
        assert!(matches!(recv_within(&mut r, 5).await.unwrap(), Message::Denied { .. }));

        let (_conn, mut w, mut r) = open(&endpoint, server_addr).await.unwrap();
        for _ in 0..MAX_LOOKUPS {
            w.send(&Message::Lookup { id: 111_111_111 }).await.unwrap();
            assert!(matches!(recv_within(&mut r, 5).await.unwrap(), Message::NotFound));
        }
        w.send(&Message::Lookup { id: 111_111_111 }).await.unwrap();
        assert!(matches!(recv_within(&mut r, 5).await.unwrap(), Message::Denied { .. }));
    }

    #[test]
    fn data_lines_must_match_their_id() {
        let id = DeviceIdentity::generate().unwrap();
        let line = format!("{} {}", id.id(), hex(&id.public_key()));
        assert_eq!(parse_line(&line).map(|(i, _)| i), Some(id.id()));
        let wrong = format!("{} {}", id.id() + 1, hex(&id.public_key()));
        assert!(parse_line(&wrong).is_none());
        assert!(parse_line("garbage").is_none());
    }
}
