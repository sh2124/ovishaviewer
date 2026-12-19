//! This computer's identity: an Ed25519 key made once and kept in a file, and the
//! 9-digit ID derived from its public key. The ID is what people read out to each
//! other; the key proves to the ID server that the ID is really ours.

use std::path::{Path, PathBuf};

use ring::rand::SystemRandom;
use ring::signature::{self, Ed25519KeyPair, KeyPair};

use crate::{NetError, Result};

pub struct DeviceIdentity {
    key: Ed25519KeyPair,
}

impl DeviceIdentity {
    /// Loads the key from `path`, or makes a new one there.
    pub fn load_or_create(path: &Path) -> Result<DeviceIdentity> {
        let pkcs8 = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
                    .map_err(|_| NetError::Tls("could not make a device key".into()))?;
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                write_private(path, doc.as_ref())?;
                doc.as_ref().to_vec()
            }
            Err(e) => return Err(e.into()),
        };
        Self::from_pkcs8(&pkcs8)
    }

    /// Replaces the key at `path` with a new one (when the ID server says our ID is
    /// already taken by another device, which is rare but possible).
    pub fn replace(path: &Path) -> Result<DeviceIdentity> {
        let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map_err(|_| NetError::Tls("could not make a device key".into()))?;
        let _ = std::fs::remove_file(path);
        write_private(path, doc.as_ref())?;
        Self::from_pkcs8(doc.as_ref())
    }

    /// A throwaway identity (tests, `--temporary`).
    pub fn generate() -> Result<DeviceIdentity> {
        let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map_err(|_| NetError::Tls("could not make a device key".into()))?;
        Self::from_pkcs8(doc.as_ref())
    }

    fn from_pkcs8(pkcs8: &[u8]) -> Result<DeviceIdentity> {
        let key = Ed25519KeyPair::from_pkcs8(pkcs8)
            .map_err(|e| NetError::Tls(format!("device key file is damaged: {e}")))?;
        Ok(DeviceIdentity { key })
    }

    pub fn public_key(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        out.copy_from_slice(self.key.public_key().as_ref());
        out
    }

    pub fn id(&self) -> u32 {
        id_from_public_key(&self.public_key())
    }

    pub fn sign(&self, msg: &[u8]) -> [u8; 64] {
        let mut out = [0u8; 64];
        out.copy_from_slice(self.key.sign(msg).as_ref());
        out
    }
}

/// Where the device key lives by default: the OS's per-user config folder.
pub fn default_key_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| {
                let h = PathBuf::from(h);
                if cfg!(target_os = "macos") {
                    h.join("Library/Application Support")
                } else {
                    h.join(".config")
                }
            })
        })
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("OvishaViewer").join("device.key")
}

/// A 9-digit number (100 000 000 to 999 999 999) from the SHA-256 of the public key.
pub fn id_from_public_key(public_key: &[u8; 32]) -> u32 {
    let digest = ring::digest::digest(&ring::digest::SHA256, public_key);
    let mut first = [0u8; 8];
    first.copy_from_slice(&digest.as_ref()[..8]);
    (u64::from_be_bytes(first) % 900_000_000 + 100_000_000) as u32
}

pub fn verify_signature(public_key: &[u8; 32], msg: &[u8], sig: &[u8; 64]) -> bool {
    signature::UnparsedPublicKey::new(&signature::ED25519, public_key).verify(msg, sig).is_ok()
}

/// `482913057` → `482 913 057`.
pub fn format_id(id: u32) -> String {
    let s = id.to_string();
    format!("{} {} {}", &s[0..3], &s[3..6], &s[6..9])
}

/// `482 913 057`, `482-913-057` or `482913057` → the number, if it is 9 digits.
pub fn parse_id(text: &str) -> Option<u32> {
    let digits: String = text.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    if digits.len() == 9 && digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0') {
        digits.parse().ok()
    } else {
        None
    }
}

#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    f.write_all(bytes)?;
    Ok(())
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(path, bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_nine_digits_and_stable() {
        let dir = std::env::temp_dir().join(format!("ovv-id-test-{}", std::process::id()));
        let path = dir.join("device.key");
        let _ = std::fs::remove_dir_all(&dir);
        let a = DeviceIdentity::load_or_create(&path).unwrap();
        let b = DeviceIdentity::load_or_create(&path).unwrap();
        assert_eq!(a.id(), b.id(), "same key file, same ID");
        assert!((100_000_000..=999_999_999).contains(&a.id()));
        assert_eq!(parse_id(&format_id(a.id())), Some(a.id()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn signatures_verify_only_for_the_right_key() {
        let a = DeviceIdentity::generate().unwrap();
        let b = DeviceIdentity::generate().unwrap();
        let sig = a.sign(b"hello");
        assert!(verify_signature(&a.public_key(), b"hello", &sig));
        assert!(!verify_signature(&b.public_key(), b"hello", &sig));
        assert!(!verify_signature(&a.public_key(), b"hellO", &sig));
    }

    #[test]
    fn id_parsing() {
        assert_eq!(parse_id("482 913 057"), Some(482_913_057));
        assert_eq!(parse_id("482-913-057"), Some(482_913_057));
        assert_eq!(parse_id("48291305"), None);
        assert_eq!(parse_id("192.168.1.2"), None);
        assert_eq!(parse_id("012345678"), None);
    }
}
