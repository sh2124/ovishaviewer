//! Networking for OvishaViewer.
//!
//! Sprint 2 covers the serverless LAN mode:
//!
//! * a QUIC link between a host (the computer being viewed) and a viewer, straight
//!   over UDP with no server in between ([`Host`], [`connect`]);
//! * a tiny message protocol on one QUIC stream ([`Message`]);
//! * finding hosts on the same network with mDNS ([`Announcer`], [`discover`]).
//!
//! Trust is not settled yet: the QUIC certificate is self-signed and the viewer
//! accepts any certificate. Sprint 3 adds the Noise handshake with device keys and
//! the password check, so this link must only be used on a network you trust.

mod discovery;
mod link;
mod message;

pub use bytes::Bytes;
pub use discovery::{Announcer, Peer, SERVICE_TYPE, discover};
pub use link::{Host, MsgReader, MsgWriter, Session, connect};
pub use message::{MAX_MESSAGE, Message};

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
    #[error("LAN discovery: {0}")]
    Discovery(String),
}

pub type Result<T> = std::result::Result<T, NetError>;
