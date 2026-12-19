//! Wire messages. Each message is `u32 length (big endian)`, then `u8 kind`, then the
//! body. Lengths cover the kind byte and the body. The format is deliberately plain so
//! it can be swapped for protobuf later without touching the link code.

use bytes::{Buf, BufMut, Bytes, BytesMut};

use crate::{NetError, Result};

/// Largest message we accept: 16 MiB is far above one 4K keyframe.
pub const MAX_MESSAGE: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// Viewer → host, first message on the stream.
    Hello { name: String },
    /// Host → viewer, answer to `Hello`.
    Welcome { name: String, width: u32, height: u32 },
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

impl Message {
    /// Encodes the message with its length prefix.
    pub fn encode(&self) -> Bytes {
        let mut body = BytesMut::new();
        match self {
            Message::Hello { name } => {
                body.put_u8(HELLO);
                put_str(&mut body, name);
            }
            Message::Welcome { name, width, height } => {
                body.put_u8(WELCOME);
                body.put_u32(*width);
                body.put_u32(*height);
                put_str(&mut body, name);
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
            HELLO => Message::Hello { name: get_str(&mut body)? },
            WELCOME => {
                need(&body, 8)?;
                let width = body.get_u32();
                let height = body.get_u32();
                Message::Welcome { name: get_str(&mut body)?, width, height }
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
        round_trip(Message::Hello { name: "Akshay's laptop".into() });
        round_trip(Message::Welcome { name: "पुणे office".into(), width: 1920, height: 1080 });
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
    }
}
