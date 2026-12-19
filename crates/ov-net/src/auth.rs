//! Password check that never sends the password, and that a man in the middle cannot pass.
//!
//! Both sides derive 32 bytes from their own TLS session (RFC 5705 keying material
//! exporter). Each side then sends `HMAC-SHA256(password, role || exporter)`. Someone who
//! sits in the middle has two different TLS sessions, so a proof it relays does not match,
//! and it never sees the password itself. The host proves itself too, so a fake host is
//! caught even if the viewer typed the right password into it.

use ring::{hmac, rand::SecureRandom};

pub(crate) const EXPORTER_LABEL: &[u8] = b"EXPORTER-ovishaviewer-auth-v1";
pub(crate) const VIEWER: &[u8] = b"viewer";
pub(crate) const HOST: &[u8] = b"host";

/// Letters and digits that cannot be mixed up when read aloud or on a phone (no 0/o, 1/l/i).
const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";

/// A fresh one-time password like `k7m-2qx-9fd` (about 44 bits of randomness).
pub fn generate_password() -> String {
    let rng = ring::rand::SystemRandom::new();
    let mut raw = [0u8; 9];
    let mut out = String::with_capacity(11);
    for (i, slot) in raw.iter_mut().enumerate() {
        // Rejection sampling keeps every character equally likely.
        loop {
            let mut b = [0u8];
            rng.fill(&mut b).expect("system random number generator");
            if (b[0] as usize) < 256 - 256 % ALPHABET.len() {
                *slot = ALPHABET[b[0] as usize % ALPHABET.len()];
                break;
            }
        }
        if i > 0 && i % 3 == 0 {
            out.push('-');
        }
        out.push(*slot as char);
    }
    out
}

/// Ignores case, spaces and dashes, so `K7M 2QX 9FD` matches `k7m-2qx-9fd`.
pub fn normalise(password: &str) -> String {
    password.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

pub(crate) fn proof(password: &str, role: &[u8], exporter: &[u8; 32]) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, normalise(password).as_bytes());
    let mut ctx = hmac::Context::with_key(&key);
    ctx.update(role);
    ctx.update(exporter);
    let tag = ctx.sign();
    let mut out = [0u8; 32];
    out.copy_from_slice(tag.as_ref());
    out
}

/// Constant-time check.
pub(crate) fn verify(password: &str, role: &[u8], exporter: &[u8; 32], given: &[u8; 32]) -> bool {
    let key = hmac::Key::new(hmac::HMAC_SHA256, normalise(password).as_bytes());
    let mut msg = Vec::with_capacity(role.len() + 32);
    msg.extend_from_slice(role);
    msg.extend_from_slice(exporter);
    hmac::verify(&key, &msg, given).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_look_right_and_differ() {
        let a = generate_password();
        let b = generate_password();
        assert_eq!(a.len(), 11);
        assert_eq!(a.matches('-').count(), 2);
        assert!(normalise(&a).bytes().all(|c| ALPHABET.contains(&c)));
        assert_ne!(a, b);
    }

    #[test]
    fn proofs_bind_password_role_and_session() {
        let ex = [3u8; 32];
        let p = proof("k7m-2qx-9fd", VIEWER, &ex);
        assert!(verify("K7M 2QX 9FD", VIEWER, &ex, &p), "case and spacing do not matter");
        assert!(!verify("k7m-2qx-9fe", VIEWER, &ex, &p), "wrong password");
        assert!(!verify("k7m-2qx-9fd", HOST, &ex, &p), "a viewer proof is not a host proof");
        assert!(!verify("k7m-2qx-9fd", VIEWER, &[4u8; 32], &p), "another TLS session");
    }
}
