//! Wire messages. Each message is `u32 length (big endian)`, then `u8 kind`, then the
//! body. Lengths cover the kind byte and the body. The format is deliberately plain so
//! it can be swapped for protobuf later without touching the link code.

use std::net::SocketAddr;

use bytes::{Buf, BufMut, Bytes, BytesMut};

use crate::input::{InputEvent, Key, MouseButton};
use crate::{NetError, Result};

/// Largest message we accept: 16 MiB is far above one 4K keyframe.
pub const MAX_MESSAGE: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// Viewer → host, first message on the stream. `proof` shows the viewer knows the
    /// password without sending it (see [`crate::auth`]).
    Hello { name: String, proof: [u8; 32] },
    /// Host → viewer, answer to a good `Hello`. `control` says whether input is accepted;
    /// `proof` shows the host knows the password too.
    Welcome { name: String, width: u32, height: u32, control: bool, proof: [u8; 32] },
    /// Host → viewer: the connection was refused, and why.
    Denied { reason: String },
    /// Viewer → host: mouse or keyboard input.
    Input(InputEvent),
    /// Host → ID server: "this public key is online here". Signed, so nobody else can
    /// claim the ID. `timestamp` (Unix seconds) stops old messages being replayed.
    Register { public_key: [u8; 32], timestamp: u64, signature: [u8; 64] },
    /// ID server → host: you are online as `id`, and the internet sees you at `public_addr`.
    Registered { id: u32, public_addr: SocketAddr },
    /// Viewer → ID server: where is `id`?
    Lookup { id: u32 },
    /// ID server → viewer: it is online at `addr`, with this public key.
    Found { addr: SocketAddr, public_key: [u8; 32] },
    /// ID server → viewer: no device with that ID is online.
    NotFound,
    /// ID server → host: a viewer at `addr` is about to connect; send it a packet so
    /// your router lets its packets in.
    Punch { addr: SocketAddr },
    /// Host → viewer: one encoded H.264 access unit.
    Frame {
        seq: u64,
        /// When the host captured the frame, in microseconds on the host's clock.
        captured_us: u64,
        keyframe: bool,
        data: Bytes,
    },
    /// Viewer → host: please send a keyframe (after a decode error or a drop).
    KeyframeRequest,
    /// Either way: the sender's clock in microseconds.
    Ping { t_us: u64 },
    /// Answer to `Ping`: echoes `t_us` and adds the answerer's clock.
    Pong { t_us: u64, peer_us: u64 },
}

const HELLO: u8 = 1;
const WELCOME: u8 = 2;
const FRAME: u8 = 3;
const KEYFRAME_REQUEST: u8 = 4;
const PING: u8 = 5;
const PONG: u8 = 6;
const DENIED: u8 = 7;
const INPUT: u8 = 8;
const REGISTER: u8 = 9;
const REGISTERED: u8 = 10;
const LOOKUP: u8 = 11;
const FOUND: u8 = 12;
const NOT_FOUND: u8 = 13;
const PUNCH: u8 = 14;

impl Message {
    /// Encodes the message with its length prefix.
    pub fn encode(&self) -> Bytes {
        let mut body = BytesMut::new();
        match self {
            Message::Hello { name, proof } => {
                body.put_u8(HELLO);
                body.put_slice(proof);
                put_str(&mut body, name);
            }
            Message::Welcome { name, width, height, control, proof } => {
                body.put_u8(WELCOME);
                body.put_u32(*width);
                body.put_u32(*height);
                body.put_u8(u8::from(*control));
                body.put_slice(proof);
                put_str(&mut body, name);
            }
            Message::Denied { reason } => {
                body.put_u8(DENIED);
                put_str(&mut body, reason);
            }
            Message::Register { public_key, timestamp, signature } => {
                body.put_u8(REGISTER);
                body.put_slice(public_key);
                body.put_u64(*timestamp);
                body.put_slice(signature);
            }
            Message::Registered { id, public_addr } => {
                body.put_u8(REGISTERED);
                body.put_u32(*id);
                put_str(&mut body, &public_addr.to_string());
            }
            Message::Lookup { id } => {
                body.put_u8(LOOKUP);
                body.put_u32(*id);
            }
            Message::Found { addr, public_key } => {
                body.put_u8(FOUND);
                body.put_slice(public_key);
                put_str(&mut body, &addr.to_string());
            }
            Message::NotFound => body.put_u8(NOT_FOUND),
            Message::Punch { addr } => {
                body.put_u8(PUNCH);
                put_str(&mut body, &addr.to_string());
            }
            Message::Input(ev) => {
                body.put_u8(INPUT);
                match *ev {
                    InputEvent::MouseMove { x, y } => {
                        body.put_u8(0);
                        body.put_u16(x);
                        body.put_u16(y);
                    }
                    InputEvent::Button { button, down } => {
                        body.put_u8(1);
                        body.put_u8(match button {
                            MouseButton::Left => 0,
                            MouseButton::Right => 1,
                            MouseButton::Middle => 2,
                        });
                        body.put_u8(u8::from(down));
                    }
                    InputEvent::Scroll { dx, dy } => {
                        body.put_u8(2);
                        body.put_i16(dx);
                        body.put_i16(dy);
                    }
                    InputEvent::Key { key, down } => {
                        body.put_u8(3);
                        body.put_u16(key.code());
                        body.put_u8(u8::from(down));
                    }
                }
            }
            Message::Frame { seq, captured_us, keyframe, data } => {
                body.reserve(18 + data.len());
                body.put_u8(FRAME);
                body.put_u64(*seq);
                body.put_u64(*captured_us);
                body.put_u8(u8::from(*keyframe));
                body.put_slice(data);
            }
            Message::KeyframeRequest => body.put_u8(KEYFRAME_REQUEST),
            Message::Ping { t_us } => {
                body.put_u8(PING);
                body.put_u64(*t_us);
            }
            Message::Pong { t_us, peer_us } => {
                body.put_u8(PONG);
                body.put_u64(*t_us);
                body.put_u64(*peer_us);
            }
        }
        let mut out = BytesMut::with_capacity(4 + body.len());
        out.put_u32(body.len() as u32);
        out.put_slice(&body);
        out.freeze()
    }

    /// Decodes one message body (without the length prefix).
    pub fn decode(mut body: Bytes) -> Result<Message> {
        let short = || NetError::Protocol("message too short".into());
        if body.is_empty() {
            return Err(short());
        }
        let kind = body.get_u8();
        let need = |b: &Bytes, n: usize| if b.remaining() < n { Err(short()) } else { Ok(()) };
        Ok(match kind {
            HELLO => {
                let proof = get_proof(&mut body)?;
                Message::Hello { name: get_str(&mut body)?, proof }
            }
            WELCOME => {
                need(&body, 9)?;
                let width = body.get_u32();
                let height = body.get_u32();
                let control = body.get_u8() != 0;
                let proof = get_proof(&mut body)?;
                Message::Welcome { name: get_str(&mut body)?, width, height, control, proof }
            }
            DENIED => Message::Denied { reason: get_str(&mut body)? },
            REGISTER => {
                let public_key = get_proof(&mut body)?;
                need(&body, 8 + 64)?;
                let timestamp = body.get_u64();
                let mut signature = [0u8; 64];
                body.copy_to_slice(&mut signature);
                Message::Register { public_key, timestamp, signature }
            }
            REGISTERED => {
                need(&body, 4)?;
                let id = body.get_u32();
                Message::Registered { id, public_addr: get_addr(&mut body)? }
            }
            LOOKUP => {
                need(&body, 4)?;
                Message::Lookup { id: body.get_u32() }
            }
            FOUND => {
                let public_key = get_proof(&mut body)?;
                Message::Found { addr: get_addr(&mut body)?, public_key }
            }
            NOT_FOUND => Message::NotFound,
            PUNCH => Message::Punch { addr: get_addr(&mut body)? },
            INPUT => {
                need(&body, 1)?;
                Message::Input(match body.get_u8() {
                    0 => {
                        need(&body, 4)?;
                        InputEvent::MouseMove { x: body.get_u16(), y: body.get_u16() }
                    }
                    1 => {
                        need(&body, 2)?;
                        let button = match body.get_u8() {
                            0 => MouseButton::Left,
                            1 => MouseButton::Right,
                            2 => MouseButton::Middle,
                            b => return Err(NetError::Protocol(format!("unknown mouse button {b}"))),
                        };
                        InputEvent::Button { button, down: body.get_u8() != 0 }
                    }
                    2 => {
                        need(&body, 4)?;
                        InputEvent::Scroll { dx: body.get_i16(), dy: body.get_i16() }
                    }
                    3 => {
                        need(&body, 3)?;
                        let code = body.get_u16();
                        let key = Key::from_code(code)
                            .ok_or_else(|| NetError::Protocol(format!("unknown key {code}")))?;
                        InputEvent::Key { key, down: body.get_u8() != 0 }
                    }
                    k => return Err(NetError::Protocol(format!("unknown input kind {k}"))),
                })
            }
            FRAME => {
                need(&body, 17)?;
                let seq = body.get_u64();
                let captured_us = body.get_u64();
                let keyframe = body.get_u8() != 0;
                Message::Frame { seq, captured_us, keyframe, data: body }
            }
            KEYFRAME_REQUEST => Message::KeyframeRequest,
            PING => {
                need(&body, 8)?;
                Message::Ping { t_us: body.get_u64() }
            }
            PONG => {
                need(&body, 16)?;
                Message::Pong { t_us: body.get_u64(), peer_us: body.get_u64() }
            }
            other => return Err(NetError::Protocol(format!("unknown message kind {other}"))),
        })
    }
}

fn put_str(b: &mut BytesMut, s: &str) {
    let s = &s.as_bytes()[..s.len().min(u16::MAX as usize)];
    b.put_u16(s.len() as u16);
    b.put_slice(s);
}

fn get_addr(b: &mut Bytes) -> Result<SocketAddr> {
    get_str(b)?.parse().map_err(|_| NetError::Protocol("bad address".into()))
}

fn get_proof(b: &mut Bytes) -> Result<[u8; 32]> {
    if b.remaining() < 32 {
        return Err(NetError::Protocol("message too short".into()));
    }
    let mut p = [0u8; 32];
    b.copy_to_slice(&mut p);
    Ok(p)
}

fn get_str(b: &mut Bytes) -> Result<String> {
    if b.remaining() < 2 {
        return Err(NetError::Protocol("message too short".into()));
    }
    let n = b.get_u16() as usize;
    if b.remaining() < n {
        return Err(NetError::Protocol("message too short".into()));
    }
    String::from_utf8(b.split_to(n).to_vec()).map_err(|_| NetError::Protocol("name is not UTF-8".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(m: Message) {
        let mut wire = m.encode();
        let len = wire.get_u32() as usize;
        assert_eq!(len, wire.len());
        assert_eq!(Message::decode(wire).unwrap(), m);
    }

    #[test]
    fn every_message_round_trips() {
        round_trip(Message::Hello { name: "Akshay's laptop".into(), proof: [7; 32] });
        round_trip(Message::Welcome {
            name: "पुणे office".into(),
            width: 1920,
            height: 1080,
            control: true,
            proof: [9; 32],
        });
        round_trip(Message::Denied { reason: "wrong password".into() });
        round_trip(Message::Register { public_key: [1; 32], timestamp: 1_766_150_000, signature: [2; 64] });
        round_trip(Message::Registered {
            id: 482_913_057,
            public_addr: "203.0.113.7:40001".parse().unwrap(),
        });
        round_trip(Message::Lookup { id: 482_913_057 });
        round_trip(Message::Found { addr: "[2001:db8::1]:21118".parse().unwrap(), public_key: [5; 32] });
        round_trip(Message::NotFound);
        round_trip(Message::Punch { addr: "198.51.100.4:51000".parse().unwrap() });
        round_trip(Message::Input(InputEvent::MouseMove { x: 0, y: 65535 }));
        round_trip(Message::Input(InputEvent::Button { button: MouseButton::Right, down: true }));
        round_trip(Message::Input(InputEvent::Scroll { dx: -1, dy: 3 }));
        round_trip(Message::Input(InputEvent::Key { key: Key::Control, down: false }));
        round_trip(Message::Frame {
            seq: 7,
            captured_us: 123_456_789,
            keyframe: true,
            data: Bytes::from_static(&[0, 0, 0, 1, 0x67, 0x42]),
        });
        round_trip(Message::KeyframeRequest);
        round_trip(Message::Ping { t_us: 42 });
        round_trip(Message::Pong { t_us: 42, peer_us: 99 });
    }

    #[test]
    fn truncated_messages_are_errors_not_panics() {
        let wire = Message::Pong { t_us: 1, peer_us: 2 }.encode();
        for cut in 4..wire.len() {
            assert!(Message::decode(wire.slice(4..cut)).is_err());
        }
        assert!(Message::decode(Bytes::from_static(&[200])).is_err());
        let wire = Message::Input(InputEvent::Key { key: Key::A, down: true }).encode();
        for cut in 4..wire.len() {
            assert!(Message::decode(wire.slice(4..cut)).is_err());
        }
        assert!(Message::decode(Bytes::from_static(&[8, 3, 0xff, 0xff, 1])).is_err(), "unknown key");
    }
}
