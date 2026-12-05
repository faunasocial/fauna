//! The per-recipient key wrap — one 32-byte key sealed to one X25519 public
//! key, shared by every caller that wraps a key to a recipient
//! (`docs/goal/architecture/collective.md` § The build design → *The wire*,
//! "The epoch key and its wrap").
//!
//! The construction: an ephemeral X25519 exchange with the recipient's key,
//! a wrap key derived from the shared secret by `blake3::derive_key(context,
//! shared)`, ChaCha20-Poly1305 over the 32-byte key. The output is
//! `eph_pub (32) ++ nonce (12) ++ ciphertext (32) ++ tag (16)` — 92 bytes.
//!
//! The caller hands in the ephemeral secret and the nonce, so this module
//! draws no randomness of its own and builds for every target: the
//! subscription wrap draws both from the operating system's generator under
//! the context `fauna.keyblob.v1`; the collective's node draws them from its
//! host's entropy under its own contexts.

use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, aead::Aead};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};

pub use crate::subscription::crypto::DecryptError;

/// Length of a wrap of one 32-byte key.
pub const WRAP_LEN: usize = 92;

/// Wrap `key` to `to` under `context`, with the caller's ephemeral secret
/// `eph` and `nonce`. Returns `eph_pub ++ nonce ++ ct ++ tag`.
pub fn wrap_key(
    context: &str,
    to: &X25519PublicKey,
    key: &[u8; 32],
    eph: [u8; 32],
    nonce: [u8; 12],
) -> [u8; WRAP_LEN] {
    let eph_secret = X25519StaticSecret::from(eph);
    let eph_public = X25519PublicKey::from(&eph_secret);
    let shared = eph_secret.diffie_hellman(to);
    let derived = blake3::derive_key(context, shared.as_bytes());
    let cipher = ChaCha20Poly1305::new((&derived).into());
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce), key.as_slice())
        .expect("ChaCha20-Poly1305 encryption of 32 bytes does not fail");
    let mut out = [0u8; WRAP_LEN];
    out[..32].copy_from_slice(eph_public.as_bytes());
    out[32..44].copy_from_slice(&nonce);
    out[44..].copy_from_slice(&ct);
    out
}

/// Open a wrap made by [`wrap_key`] under `context` with the recipient's
/// X25519 `secret`. A wrap shorter than [`WRAP_LEN`] is `TooShort`; a wrong
/// key, context or tampered byte is `AuthenticationFailed`.
pub fn open_key(
    context: &str,
    secret: &X25519StaticSecret,
    wrap: &[u8],
) -> Result<[u8; 32], DecryptError> {
    if wrap.len() < WRAP_LEN {
        return Err(DecryptError::TooShort);
    }
    let mut eph = [0u8; 32];
    eph.copy_from_slice(&wrap[..32]);
    let shared = secret.diffie_hellman(&X25519PublicKey::from(eph));
    let derived = blake3::derive_key(context, shared.as_bytes());
    let cipher = ChaCha20Poly1305::new((&derived).into());
    let plain = cipher
        .decrypt(Nonce::from_slice(&wrap[32..44]), &wrap[44..])
        .map_err(|_| DecryptError::AuthenticationFailed)?;
    <[u8; 32]>::try_from(plain.as_slice()).map_err(|_| DecryptError::AuthenticationFailed)
}

/// The X25519 form of an Ed25519 public key, or `None` when the 32 bytes are
/// not a valid Ed25519 point — the fallible sibling of
/// [`crate::identity::ActorId::to_x25519_public`] for keys that arrived off
/// the wire.
pub fn x25519_public_of(ed25519_public: &[u8; 32]) -> Option<X25519PublicKey> {
    let vk = ed25519_dalek::VerifyingKey::from_bytes(ed25519_public).ok()?;
    Some(X25519PublicKey::from(vk.to_montgomery().to_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::ActorKeypair;

    #[test]
    fn wrap_opens_under_its_context_only() {
        let kp = ActorKeypair::from_secret([3u8; 32]);
        let to = kp.actor_id().to_x25519_public();
        let w = wrap_key("ctx.a", &to, &[9u8; 32], [1u8; 32], [2u8; 12]);
        assert_eq!(open_key("ctx.a", &kp.to_x25519_secret(), &w), Ok([9u8; 32]));
        assert_eq!(
            open_key("ctx.b", &kp.to_x25519_secret(), &w),
            Err(DecryptError::AuthenticationFailed)
        );
        assert_eq!(
            open_key("ctx.a", &kp.to_x25519_secret(), &w[..91]),
            Err(DecryptError::TooShort)
        );
    }

    #[test]
    fn x25519_public_of_matches_the_actor_conversion() {
        let kp = ActorKeypair::from_secret([4u8; 32]);
        let id = kp.actor_id();
        assert_eq!(
            x25519_public_of(&id.0).map(|k| k.to_bytes()),
            Some(id.to_x25519_public().to_bytes())
        );
    }
}
