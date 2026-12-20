//! RFC 8032 pure Ed25519; key material is a 32-byte seed, not an expanded key.
use crate::{trusted_entropy, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use zeroize::Zeroizing;

pub(super) fn generate() -> Result<Zeroizing<[u8; 32]>> {
    trusted_entropy::random::<32>()
}

fn key(seed: &[u8]) -> Result<SigningKey> {
    let seed: &[u8; 32] = seed.try_into().map_err(|_| "invalid Ed25519 seed length")?;
    Ok(SigningKey::from_bytes(seed))
}

pub(super) fn public(seed: &[u8]) -> Result<[u8; 32]> {
    Ok(key(seed)?.verifying_key().to_bytes())
}

pub(super) fn sign(seed: &[u8], message: &[u8]) -> Result<[u8; 64]> {
    Ok(key(seed)?.sign(message).to_bytes())
}

pub(super) fn verify(public: &[u8], message: &[u8], signature: &[u8]) -> bool {
    let (Ok(public), Ok(signature)) = (
        <&[u8; 32]>::try_from(public),
        <&[u8; 64]>::try_from(signature),
    ) else {
        return false;
    };
    let Ok(key) = VerifyingKey::from_bytes(public) else {
        return false;
    };
    key.verify_strict(message, &Signature::from_bytes(signature))
        .is_ok()
}

// RFC 8410 containers use the 32-byte seed or the encoded public point,
// never an expanded signing key. The backend checks the algorithm identifier.
use ed25519_dalek::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey};

pub(super) fn export_der(raw: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let der = key(raw)?
        .to_pkcs8_der()
        .map_err(|_| "PKCS#8 export failed")?;
    Ok(Zeroizing::new(der.as_bytes().to_vec()))
}
pub(super) fn import_der(der: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let private = SigningKey::from_pkcs8_der(der).map_err(|_| "invalid Ed25519 PKCS#8 key")?;
    Ok(Zeroizing::new(Zeroizing::new(private.to_bytes()).to_vec()))
}
pub(super) fn export_pem(raw: &[u8]) -> Result<Zeroizing<String>> {
    key(raw)?
        .to_pkcs8_pem(p256::pkcs8::LineEnding::LF)
        .map_err(|_| "PKCS#8 export failed".into())
}
pub(super) fn import_pem(pem: &str) -> Result<Zeroizing<Vec<u8>>> {
    let private = SigningKey::from_pkcs8_pem(pem).map_err(|_| "invalid Ed25519 PKCS#8 PEM key")?;
    Ok(Zeroizing::new(Zeroizing::new(private.to_bytes()).to_vec()))
}
fn checked_public(key: VerifyingKey) -> Result<VerifyingKey> {
    if key.is_weak() {
        return Err("weak Ed25519 public key".into());
    }
    Ok(key)
}
fn public_key(raw: &[u8]) -> Result<VerifyingKey> {
    let raw: &[u8; 32] = raw
        .try_into()
        .map_err(|_| "invalid Ed25519 public key length")?;
    checked_public(VerifyingKey::from_bytes(raw).map_err(|_| "invalid Ed25519 public key")?)
}
pub(super) fn export_spki_der(raw: &[u8]) -> Result<Vec<u8>> {
    let der = public_key(raw)?
        .to_public_key_der()
        .map_err(|_| "SPKI export failed")?;
    Ok(der.as_bytes().to_vec())
}
pub(super) fn import_spki_der(der: &[u8]) -> Result<Vec<u8>> {
    let key = checked_public(
        VerifyingKey::from_public_key_der(der).map_err(|_| "invalid Ed25519 SPKI key")?,
    )?;
    Ok(key.to_bytes().to_vec())
}
pub(super) fn export_spki_pem(raw: &[u8]) -> Result<String> {
    public_key(raw)?
        .to_public_key_pem(p256::pkcs8::LineEnding::LF)
        .map_err(|_| "SPKI export failed".into())
}
pub(super) fn import_spki_pem(pem: &str) -> Result<Vec<u8>> {
    let key = checked_public(
        VerifyingKey::from_public_key_pem(pem).map_err(|_| "invalid Ed25519 SPKI PEM key")?,
    )?;
    Ok(key.to_bytes().to_vec())
}
