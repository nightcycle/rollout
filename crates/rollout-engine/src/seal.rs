//! Sealing a secret's value for Roblox: LibSodium's sealed box, then base64.
//!
//! The value is held in a [`Secret`] from the moment it leaves the environment until it has been
//! sealed. Nothing else in the engine ever sees it: not the plan, not state, not a report, not an
//! error, and not a `Debug` impl.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use crypto_box::PublicKey;
use crypto_box::aead::OsRng;

/// What an environment variable holds that must not be shown. Its `Debug` prints `<sealed>`, and
/// its bytes are overwritten when it is dropped.
pub struct Secret {
    bytes: Vec<u8>,
}

impl Secret {
    /// Take over a value, without copying it.
    pub fn new(value: String) -> Self {
        Self {
            bytes: value.into_bytes(),
        }
    }

    /// Whether there is nothing to seal.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<sealed>")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        // Best effort without a dependency: overwrite, and keep the compiler from deciding the
        // write is dead because the buffer is about to be freed.
        self.bytes.fill(0);
        std::hint::black_box(&mut self.bytes);
    }
}

/// Why a value could not be sealed. The text names no value and no key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SealError {
    /// The key is not base64 of 32 bytes.
    #[error("the public key Roblox returned is not a 32-byte key")]
    BadKey,
    /// The cipher refused. It does not say why.
    #[error("the value could not be sealed")]
    Failed,
}

/// Seal `secret` to `public_key` (base64, 32 bytes) with LibSodium's sealed box
/// (`crypto_box_seal`), and return the result as base64. The output is 48 bytes longer than the
/// value, once decoded, and differs on every call.
pub fn seal(public_key: &str, secret: &Secret) -> Result<String, SealError> {
    let key = decode_key(public_key)?;
    let sealed = key
        .seal(&mut OsRng, &secret.bytes)
        .map_err(|_| SealError::Failed)?;
    Ok(STANDARD.encode(sealed))
}

fn decode_key(public_key: &str) -> Result<PublicKey, SealError> {
    let bytes = STANDARD
        .decode(public_key.trim())
        .map_err(|_| SealError::BadKey)?;
    let array: [u8; crypto_box::KEY_SIZE] =
        bytes.as_slice().try_into().map_err(|_| SealError::BadKey)?;
    Ok(PublicKey::from_bytes(array))
}

/// What a plan or an apply may use of the environment, and what the person asked to send again.
///
/// The environment is reached through a lookup, so a test can give it one. A value is read from it
/// only at the moment a call needs it (apply), or to learn whether it is there (plan).
#[derive(Clone, Copy)]
pub struct Sealing<'a> {
    /// The value of an environment variable, if it is set.
    pub env: &'a dyn Fn(&str) -> Option<String>,
    /// `--rewrite <address>.<property>`, as given: send that sealed value again.
    pub rewrite: &'a [String],
}

fn no_environment(_: &str) -> Option<String> {
    None
}

impl Sealing<'static> {
    /// An environment with nothing in it, and nothing to send again.
    pub fn none() -> Self {
        Self {
            env: &no_environment,
            rewrite: &[],
        }
    }
}

impl fmt::Debug for Sealing<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sealing")
            .field("rewrite", &self.rewrite)
            .finish_non_exhaustive()
    }
}

impl Sealing<'_> {
    /// The value of a variable, held as a [`Secret`]. `None` when it is not set or is empty.
    pub fn secret(&self, name: &str) -> Option<Secret> {
        (self.env)(name)
            .map(Secret::new)
            .filter(|secret| !secret.is_empty())
    }

    /// Whether a variable is set to something, without keeping what it holds.
    pub fn is_set(&self, name: &str) -> bool {
        self.secret(name).is_some()
    }
}

/// The reason given when the variable a sealed value names has nothing in it.
pub fn not_set_reason(variable: &str) -> String {
    format!("the environment variable {variable} is not set")
}

#[cfg(test)]
mod tests {
    use crypto_box::SecretKey;

    use super::*;

    fn key_pair() -> (SecretKey, String) {
        let secret = SecretKey::generate(&mut OsRng);
        let public = STANDARD.encode(secret.public_key().as_bytes());
        (secret, public)
    }

    #[test]
    fn a_sealed_value_opens_with_the_secret_key_and_is_forty_eight_bytes_longer() {
        let (secret_key, public) = key_pair();
        let value = "https://discord.example/api/webhooks/1/distinctive-plaintext";
        let sealed = seal(&public, &Secret::new(value.to_owned())).unwrap();
        let bytes = STANDARD.decode(&sealed).unwrap();
        assert_eq!(bytes.len(), value.len() + 48);
        assert_eq!(secret_key.unseal(&bytes).unwrap(), value.as_bytes());
        assert!(!sealed.contains(value));
    }

    #[test]
    fn two_seals_of_one_value_differ() {
        let (_, public) = key_pair();
        let first = seal(&public, &Secret::new("same".to_owned())).unwrap();
        let second = seal(&public, &Secret::new("same".to_owned())).unwrap();
        assert_ne!(first, second);
    }

    #[test]
    fn a_key_of_the_wrong_length_or_not_base64_fails_without_echoing_anything() {
        let message = "the public key Roblox returned is not a 32-byte key";
        let short = STANDARD.encode([7u8; 31]);
        let long = STANDARD.encode([7u8; 33]);
        for key in [short.as_str(), long.as_str(), "not base64 !!", ""] {
            let error = seal(key, &Secret::new("v".to_owned())).unwrap_err();
            assert_eq!(error, SealError::BadKey);
            assert_eq!(error.to_string(), message);
            assert!(!format!("{error:?}").contains(key) || key.is_empty());
        }
    }

    #[test]
    fn a_secret_debugs_as_sealed() {
        let secret = Secret::new("distinctive-plaintext".to_owned());
        assert_eq!(format!("{secret:?}"), "<sealed>");
        assert_eq!(format!("{secret:#?}"), "<sealed>");
        assert!(!secret.is_empty());
    }

    /// A box sealed by LibSodium itself (PyNaCl, by the director on 2026-12-01) to the public key
    /// of the test-only secret key 00..1f. That this crate opens it, with the same public key
    /// LibSodium derives, and that LibSodium opened two boxes sealed by `seal` the same day (the
    /// ignored test below prints one), is the evidence that the format is LibSodium's.
    #[test]
    fn opens_a_box_sealed_by_libsodium() {
        let secret_key = SecretKey::from_bytes(std::array::from_fn(|i| i as u8));
        assert_eq!(
            STANDARD.encode(secret_key.public_key().as_bytes()),
            "j0DFrbaPJWJK5bIU6nZ6bslNgp09e14a0bpvPiE4KF8="
        );
        let sealed = STANDARD
            .decode("fjGDiRt0If6kRRvJu0SG8usm1Z6xfAcOZhbTdP6QJA9eHtcvFfL2tfd0purWcqTy9ZtoIKX8oJncac8JyYIq6LDaaQ==")
            .unwrap();
        assert_eq!(secret_key.unseal(&sealed).unwrap(), b"sealed by libsodium");
    }

    /// Run by hand with `-- --ignored --nocapture`: the output is opened with LibSodium itself.
    #[test]
    #[ignore]
    fn prints_a_sealed_box_for_an_outside_check() {
        let mut bytes = [0u8; 32];
        let hex = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
        }
        let secret_key = SecretKey::from_bytes(bytes);
        let public = STANDARD.encode(secret_key.public_key().as_bytes());
        let sealed = seal(&public, &Secret::new("rollout sealed box check".to_owned())).unwrap();
        println!(
            "secret key (base64): {}",
            STANDARD.encode(secret_key.to_bytes())
        );
        println!("sealed box (base64): {sealed}");
    }
}
