//! Networking for OvishaViewer.
//!
//! Sprint 2 covers the serverless LAN mode:
//!
//! * a QUIC link between a host (the computer being viewed) and a viewer, straight
//!   over UDP with no server in between ([`Host`], [`connect`]);
//! * a tiny message protocol on one QUIC stream ([`Message`]);
//! * finding hosts on the same network with mDNS ([`Announcer`], [`discover`]).
//!
//! Trust: the QUIC certificate is self-signed, so identity comes from the one-time
//! password instead. Both sides prove they know it, bound to their own TLS session
//! ([`auth`]), so a man in the middle is detected and never sees the password.
//! Long-term device keys for saved contacts come later.

pub mod auth;
mod discovery;
pub mod identity;
pub mod input;
mod link;
mod message;
pub mod rendezvous;

pub use auth::{generate_password, normalise as normalise_password};
pub use bytes::Bytes;
pub use discovery::{Announcer, Peer, SERVICE_TYPE, discover};
pub use identity::{DeviceIdentity, format_id, parse_id};
pub use input::{InputEvent, Key, MouseButton};
pub use link::{Host, MsgReader, MsgWriter, Session, client_endpoint, connect, connect_with};
pub use message::{MAX_MESSAGE, Message};
pub use quinn::Endpoint;

/// UDP port OvishaViewer listens on by default.
pub const DEFAULT_PORT: u16 = 21118;

/// Protocol name sent in the TLS ALPN extension, so other QUIC apps are refused.
pub const ALPN: &[u8] = b"ovishaviewer/0";

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("network I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("TLS setup: {0}")]
    Tls(String),
    #[error("could not connect: {0}")]
    Connect(String),
    #[error("connection closed: {0}")]
    Closed(String),
    #[error("bad message: {0}")]
    Protocol(String),
    #[error("refused by the host: {0}")]
    Denied(String),
    #[error("the host could not prove it knows the password; the connection may be intercepted")]
    HostNotVerified,
    #[error("LAN discovery: {0}")]
    Discovery(String),
}

pub type Result<T> = std::result::Result<T, NetError>;
