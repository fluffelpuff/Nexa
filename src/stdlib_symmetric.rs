//! Authenticated encryption. Wire format: nonce || ciphertext || tag.
use crate::{trusted_entropy, Result};
use aes_gcm::{
    aead::{AeadInPlace, KeyInit},
    Aes128Gcm, Aes256Gcm,
};
use chacha20poly1305::ChaCha20Poly1305;
use zeroize::Zeroizing;

const NONCE: usize = 12;
const TAG: usize = 16;

#[derive(Clone, Copy)]
pub(super) enum Cipher {
    Aes128,
    Aes256,
    ChaCha,
}

impl Cipher {
    fn key_len(self) -> usize {
        match self {
            Self::Aes128 => 16,
            _ => 32,
        }
    }
}

// Keep the unauthenticated plaintext in a wiped buffer, never in a guest Value.
fn crypt(
    cipher: Cipher,
    key: &[u8],
    nonce: &[u8; NONCE],
    aad: &[u8],
    buffer: &mut Vec<u8>,
    decrypt: bool,
) -> Result<()> {
    macro_rules! apply {
        ($ty:ty) => {{
            let cipher = <$ty>::new_from_slice(key).map_err(|_| "invalid AEAD key length")?;
            if decrypt {
                cipher.decrypt_in_place(nonce.into(), aad, buffer)
            } else {
                cipher.encrypt_in_place(nonce.into(), aad, buffer)
            }
            .map_err(|_| "AEAD operation failed".into())
        }};
    }
    match cipher {
        Cipher::Aes128 => apply!(Aes128Gcm),
        Cipher::Aes256 => apply!(Aes256Gcm),
        Cipher::ChaCha => apply!(ChaCha20Poly1305),
    }
}

pub(super) fn seal(cipher: Cipher, key: &[u8], plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    if key.len() != cipher.key_len()
        || plaintext
            .len()
            .checked_add(NONCE + TAG)
            .is_none_or(|n| n > crate::data::MAX_COLLECTION)
    {
        return Err("invalid AEAD key or input size".into());
    }
    // Guest callers cannot accidentally select or reuse a nonce. Keys still need rotation.
    let nonce = trusted_entropy::random::<NONCE>()?;
    let mut buffer = Zeroizing::new(Vec::with_capacity(plaintext.len() + TAG));
    buffer.extend_from_slice(plaintext);
    crypt(cipher, key, &nonce, aad, &mut buffer, false)?;
    let mut out = Vec::with_capacity(NONCE + buffer.len());
    out.extend_from_slice(&nonce[..]);
    out.extend_from_slice(&buffer);
    Ok(out)
}

pub(super) fn open(
    cipher: Cipher,
    key: &[u8],
    sealed: &[u8],
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    if key.len() != cipher.key_len() || sealed.len() < NONCE + TAG {
        return Err("invalid AEAD key or input size".into());
    }
    let nonce: &[u8; NONCE] = sealed[..NONCE]
        .try_into()
        .map_err(|_| "invalid AEAD nonce")?;
    let mut buffer = Zeroizing::new(sealed[NONCE..].to_vec());
    crypt(cipher, key, nonce, aad, &mut buffer, true)?;
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nist_empty_aes128_gcm() {
        let mut out = Vec::new();
        crypt(Cipher::Aes128, &[0; 16], &[0; 12], &[], &mut out, false).unwrap();
        assert_eq!(
            out,
            [
                0x58, 0xe2, 0xfc, 0xce, 0xfa, 0x7e, 0x30, 0x61, 0x36, 0x7f, 0x1d, 0x57, 0xa4, 0xe7,
                0x45, 0x5a
            ]
        );
        crypt(Cipher::Aes128, &[0; 16], &[0; 12], &[], &mut out, true).unwrap();
        assert!(out.is_empty());
    }
}
