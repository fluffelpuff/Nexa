//! HMAC and bounded KDF profiles; no implicit password or salt encoding.
use crate::Result;
use hmac::{Hmac, Mac};
use sha2::{Sha256, Sha384, Sha512};
use zeroize::Zeroizing;

#[derive(Clone, Copy)]
pub(super) enum Hash {
    Sha256,
    Sha384,
    Sha512,
}

pub(super) fn mac(hash: Hash, key: &[u8], message: &[u8]) -> Result<Vec<u8>> {
    macro_rules! compute {
        ($digest:ty) => {{
            let mut mac = Hmac::<$digest>::new_from_slice(key).map_err(|_| "invalid HMAC key")?;
            mac.update(message);
            Ok(mac.finalize().into_bytes().to_vec())
        }};
    }
    match hash {
        Hash::Sha256 => compute!(Sha256),
        Hash::Sha384 => compute!(Sha384),
        Hash::Sha512 => compute!(Sha512),
    }
}

pub(super) fn verify(hash: Hash, key: &[u8], message: &[u8], tag: &[u8]) -> Result<bool> {
    macro_rules! check {
        ($digest:ty) => {{
            let mut mac = Hmac::<$digest>::new_from_slice(key).map_err(|_| "invalid HMAC key")?;
            mac.update(message);
            Ok(mac.verify_slice(tag).is_ok())
        }};
    }
    match hash {
        Hash::Sha256 => check!(Sha256),
        Hash::Sha384 => check!(Sha384),
        Hash::Sha512 => check!(Sha512),
    }
}

pub(super) fn hkdf(
    hash: Hash,
    ikm: &[u8],
    salt: &[u8],
    info: &[u8],
    length: i64,
) -> Result<Zeroizing<Vec<u8>>> {
    let hash_bytes = match hash {
        Hash::Sha256 => 32,
        Hash::Sha384 => 48,
        Hash::Sha512 => 64,
    };
    // RFC 5869: HKDF-Expand may produce at most 255 digest-sized blocks.
    if length <= 0 || length > 255 * hash_bytes {
        return Err("HKDF output length outside RFC 5869".into());
    }
    let mut out = Zeroizing::new(vec![0; length as usize]);
    macro_rules! expand {
        ($digest:ty) => {
            hkdf::Hkdf::<$digest>::new(Some(salt), ikm).expand(info, &mut out[..])
        };
    }
    match hash {
        Hash::Sha256 => expand!(Sha256),
        Hash::Sha384 => expand!(Sha384),
        Hash::Sha512 => expand!(Sha512),
    }
    .map_err(|_| "HKDF expansion failed")?;
    Ok(out)
}

// Fixed password-hardening profiles bound both CPU and output expansion.
pub(super) const PBKDF2_ROUNDS: u32 = 600_000;
pub(super) fn pbkdf2(password: &[u8], salt: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    if salt.len() < 16 || password.is_empty() {
        return Err("invalid password or salt length".into());
    }
    let mut out = Zeroizing::new([0; 32]);
    pbkdf2::pbkdf2_hmac::<Sha256>(password, salt, PBKDF2_ROUNDS, &mut out[..]);
    Ok(out)
}

pub(super) const ARGON_BLOCKS: usize = 19 * 1024;
pub(super) fn argon2id(password: &[u8], salt: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    use argon2::{Algorithm, Argon2, Block, Params, Version};
    if salt.len() < 16 || password.is_empty() {
        return Err("invalid password or salt length".into());
    }
    let params =
        Params::new(ARGON_BLOCKS as u32, 2, 1, Some(32)).map_err(|_| "invalid Argon2 profile")?;
    // Allocate once, fallibly, and erase the caller-owned memory on every return path.
    let mut scratch = Vec::new();
    scratch
        .try_reserve_exact(ARGON_BLOCKS)
        .map_err(|_| "Argon2 allocation failed")?;
    scratch.resize(ARGON_BLOCKS, Block::default());
    let mut scratch = Zeroizing::new(scratch);
    let mut out = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into_with_memory(password, salt, &mut out[..], &mut scratch[..])
        .map_err(|_| "Argon2 derivation failed")?;
    Ok(out)
}
