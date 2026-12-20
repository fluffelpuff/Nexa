//! RSA-OAEP and RSA-PSS profiles using RustCrypto RSA 0.10.
use crate::{trusted_entropy, Result};
use rand_core::RngCore;
use rsa::{
    pkcs8::{DecodePrivateKey, DecodePublicKey},
    rand_core::{TryCryptoRng, TryRng},
    sha2::{Sha256, Sha384, Sha512},
    traits::{PrivateKeyParts, PublicKeyParts},
    PrivateKey, PublicKey,
};
use zeroize::Zeroizing;

// RSA uses a newer RNG trait than the existing wallet and PQC backends. Bridge
// the existing trusted entropy stream, never an implicit operating-system RNG.
struct Rng {
    inner: rand_chacha::ChaCha20Rng,
}
impl Rng {
    fn new() -> Result<Self> {
        Ok(Self {
            inner: trusted_entropy::rng()?,
        })
    }
}
impl TryRng for Rng {
    type Error = std::io::Error;
    fn try_next_u32(&mut self) -> std::result::Result<u32, Self::Error> {
        let mut bytes = [0; 4];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }
    fn try_next_u64(&mut self) -> std::result::Result<u64, Self::Error> {
        let mut bytes = [0; 8];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }
    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> std::result::Result<(), Self::Error> {
        self.inner.fill_bytes(dst);
        Ok(())
    }
}
impl TryCryptoRng for Rng {}

fn public_policy(key: &impl PublicKeyParts) -> Result<()> {
    let modulus = key.n_bytes();
    let significant = modulus
        .iter()
        .position(|&b| b != 0)
        .unwrap_or(modulus.len());
    let n = &modulus[significant..];
    let exp = key.e_bytes();
    let significant = exp.iter().position(|&b| b != 0).unwrap_or(exp.len());
    if !matches!(n.len(), 256 | 384 | 512) || n[0] & 0x80 == 0 || exp[significant..] != [1, 0, 1] {
        return Err("RSA key outside supported profile".into());
    }
    Ok(())
}
fn private_policy(key: &PrivateKey) -> Result<()> {
    public_policy(key)?;
    if key.primes().len() != 2 {
        return Err("RSA requires two primes".into());
    }
    key.validate().map_err(|_| "invalid RSA private key".into())
}
fn private(raw: &[u8]) -> Result<PrivateKey> {
    let key = PrivateKey::from_pkcs8_der(raw).map_err(|_| "invalid RSA PKCS#8 key")?;
    private_policy(&key)?;
    Ok(key)
}
fn public(raw: &[u8]) -> Result<PublicKey> {
    let key = PublicKey::from_public_key_der(raw).map_err(|_| "invalid RSA SPKI key")?;
    public_policy(&key)?;
    Ok(key)
}
pub(super) fn encrypt(raw: &[u8], message: &[u8]) -> Result<Vec<u8>> {
    let key = public(raw)?;
    if message.len() > key.size() - 66 {
        return Err("RSA OAEP message limit".into());
    }
    key.oaep_encrypt_with_rng::<Sha256, _>(&mut Rng::new()?, message)
        .map_err(|_| "RSA OAEP encryption failed".into())
}
pub(super) fn decrypt(raw: &[u8], ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let key = private(raw)?;
    if ciphertext.len() != key.size() {
        return Err("RSA OAEP decryption failed".into());
    }
    // Always use blinding, including on the import-free WASM target.
    key.oaep_decrypt_with_rng::<Sha256, _>(&mut Rng::new()?, ciphertext)
        .map(Zeroizing::new)
        .map_err(|_| "RSA OAEP decryption failed".into())
}
#[derive(Clone, Copy)]
pub(super) enum PssHash {
    Sha256,
    Sha384,
    Sha512,
}
pub(super) fn sign(hash: PssHash, raw: &[u8], message: &[u8]) -> Result<Vec<u8>> {
    let key = private(raw)?;
    let mut rng = Rng::new()?;
    match hash {
        PssHash::Sha256 => key.pss_sign_with_rng::<Sha256, _>(&mut rng, message),
        PssHash::Sha384 => key.pss_sign_with_rng::<Sha384, _>(&mut rng, message),
        PssHash::Sha512 => key.pss_sign_with_rng::<Sha512, _>(&mut rng, message),
    }
    .map_err(|_| "RSA PSS signing failed".into())
}
pub(super) fn verify(hash: PssHash, raw: &[u8], message: &[u8], sig: &[u8]) -> bool {
    let Ok(key) = public(raw) else {
        return false;
    };
    if sig.len() != key.size() {
        return false;
    }
    match hash {
        PssHash::Sha256 => key.pss_verify::<Sha256>(message, sig),
        PssHash::Sha384 => key.pss_verify::<Sha384>(message, sig),
        PssHash::Sha512 => key.pss_verify::<Sha512>(message, sig),
    }
    .is_ok()
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_has_no_fixed_entropy_quota() {
        let mut rng = Rng::new().unwrap();
        let mut bytes = vec![0; (1 << 20) + 1];
        rng.try_fill_bytes(&mut bytes).unwrap();
        rng.try_fill_bytes(&mut [0u8; 1]).unwrap();
    }
}
