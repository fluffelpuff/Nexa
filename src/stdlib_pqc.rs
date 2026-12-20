//! Bounded adapters for FIPS 203/204/205 and the RFC 10024 TLS named group.
use crate::{trusted_entropy, Result};
use fips203::{
    ml_kem_768 as kem,
    traits::{Decaps, Encaps, KeyGen as KemKeyGen, SerDes as KemSerDes},
};
use fips204::{
    ml_dsa_65 as dsa,
    traits::{
        KeyGen as DsaKeyGen, SerDes as DsaSerDes, Signer as DsaSigner, Verifier as DsaVerifier,
    },
};
use fips205::{
    slh_dsa_sha2_128f as slh,
    traits::{
        KeyGen as SlhKeyGen, SerDes as SlhSerDes, Signer as SlhSigner, Verifier as SlhVerifier,
    },
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub(super) type SecretPair = (Vec<u8>, Zeroizing<Vec<u8>>);
const KEM_PK: usize = 1184;
const KEM_SK: usize = 2400;
const KEM_CT: usize = 1088;

fn array<const N: usize>(raw: &[u8]) -> Result<[u8; N]> {
    raw.try_into()
        .map_err(|_| "invalid cryptographic input length".into())
}
fn message(_msg: &[u8], context: &[u8]) -> Result<()> {
    if context.len() > 255 {
        return Err("signature context limit".into());
    }
    Ok(())
}

pub(super) fn kem_keygen() -> Result<SecretPair> {
    let (pk, sk) = kem::KG::try_keygen_with_rng(&mut trusted_entropy::rng()?)
        .map_err(|_| "ML-KEM key generation failed")?;
    let sk = Zeroizing::new(sk.into_bytes());
    Ok((pk.into_bytes().to_vec(), Zeroizing::new(sk.to_vec())))
}
pub(super) fn kem_encaps(pk: &[u8]) -> Result<SecretPair> {
    let pk = kem::EncapsKey::try_from_bytes(array::<KEM_PK>(pk)?)
        .map_err(|_| "invalid ML-KEM public key")?;
    let (secret, ct) = pk
        .try_encaps_with_rng(&mut trusted_entropy::rng()?)
        .map_err(|_| "ML-KEM encapsulation failed")?;
    let secret = Zeroizing::new(secret.into_bytes());
    Ok((ct.into_bytes().to_vec(), Zeroizing::new(secret.to_vec())))
}
pub(super) fn kem_decaps(sk: &[u8], ct: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let raw = Zeroizing::new(array::<KEM_SK>(sk)?);
    let sk = kem::DecapsKey::try_from_bytes(*raw).map_err(|_| "invalid ML-KEM private key")?;
    let ct = kem::CipherText::try_from_bytes(array::<KEM_CT>(ct)?)
        .map_err(|_| "invalid ML-KEM ciphertext length")?;
    // FIPS 203 implicit rejection: a same-length modified ciphertext does not
    // expose a validity bit; the backend returns a replacement shared secret.
    let secret = Zeroizing::new(
        sk.try_decaps(&ct)
            .map_err(|_| "ML-KEM decapsulation failed")?
            .into_bytes(),
    );
    Ok(Zeroizing::new(secret.to_vec()))
}

pub(super) fn dsa_keygen() -> Result<SecretPair> {
    let (pk, sk) = dsa::KG::try_keygen_with_rng(&mut trusted_entropy::rng()?)
        .map_err(|_| "ML-DSA key generation failed")?;
    let sk = Zeroizing::new(sk.into_bytes());
    Ok((pk.into_bytes().to_vec(), Zeroizing::new(sk.to_vec())))
}
pub(super) fn dsa_sign(sk: &[u8], msg: &[u8], ctx: &[u8]) -> Result<Vec<u8>> {
    message(msg, ctx)?;
    let raw = Zeroizing::new(array::<4032>(sk)?);
    let sk = dsa::PrivateKey::try_from_bytes(*raw).map_err(|_| "invalid ML-DSA private key")?;
    let sig = sk
        .try_sign_with_rng(&mut trusted_entropy::rng()?, msg, ctx)
        .map_err(|_| "ML-DSA signing failed")?;
    Ok(sig.to_vec())
}
pub(super) fn dsa_verify(pk: &[u8], msg: &[u8], ctx: &[u8], sig: &[u8]) -> bool {
    if message(msg, ctx).is_err() {
        return false;
    }
    let (Ok(pk), Ok(sig)) = (array::<1952>(pk), array::<3309>(sig)) else {
        return false;
    };
    let Ok(pk) = dsa::PublicKey::try_from_bytes(pk) else {
        return false;
    };
    pk.verify(msg, &sig, ctx)
}

pub(super) fn slh_keygen() -> Result<SecretPair> {
    let (pk, sk) = slh::KG::try_keygen_with_rng(&mut trusted_entropy::rng()?)
        .map_err(|_| "SLH-DSA key generation failed")?;
    let sk = Zeroizing::new(sk.into_bytes());
    Ok((pk.into_bytes().to_vec(), Zeroizing::new(sk.to_vec())))
}
pub(super) fn slh_sign(sk: &[u8], msg: &[u8], ctx: &[u8]) -> Result<Vec<u8>> {
    message(msg, ctx)?;
    let raw = Zeroizing::new(array::<64>(sk)?);
    let sk = slh::PrivateKey::try_from_bytes(*raw).map_err(|_| "invalid SLH-DSA private key")?;
    Ok(sk
        .try_sign_with_rng(&mut trusted_entropy::rng()?, msg, ctx, true)
        .map_err(|_| "SLH-DSA signing failed")?
        .to_vec())
}
pub(super) fn slh_verify(pk: &[u8], msg: &[u8], ctx: &[u8], sig: &[u8]) -> bool {
    if message(msg, ctx).is_err() {
        return false;
    }
    let (Ok(pk), Ok(sig)) = (array::<32>(pk), array::<17088>(sig)) else {
        return false;
    };
    let Ok(pk) = slh::PublicKey::try_from_bytes(pk) else {
        return false;
    };
    pk.verify(msg, &sig, ctx)
}

pub(super) fn x25519_public(sk: &[u8]) -> Result<Vec<u8>> {
    let sk = Zeroizing::new(array::<32>(sk)?);
    Ok(x25519_dalek::x25519(*sk, x25519_dalek::X25519_BASEPOINT_BYTES).to_vec())
}
pub(super) fn x25519_shared(sk: &[u8], peer: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let sk = Zeroizing::new(array::<32>(sk)?);
    let shared = Zeroizing::new(x25519_dalek::x25519(*sk, array::<32>(peer)?));
    if bool::from(shared[..].ct_eq(&[0; 32])) {
        return Err("invalid X25519 peer key".into());
    }
    Ok(Zeroizing::new(shared.to_vec()))
}

// RFC 10024 section 4: ML-KEM comes first in both shares and in the TLS
// key-schedule input. This is not a standalone authenticated KEM or AEAD key.
pub(super) fn hybrid_client() -> Result<SecretPair> {
    let (mut public, kem_private) = kem_keygen()?;
    let mut private = Zeroizing::new(Vec::with_capacity(KEM_SK + 32));
    private.extend_from_slice(&kem_private);
    let sk = trusted_entropy::random::<32>()?;
    public.extend_from_slice(&x25519_public(&sk[..])?);
    private.extend_from_slice(&sk[..]);
    Ok((public, private))
}
pub(super) fn hybrid_server(client: &[u8]) -> Result<SecretPair> {
    if client.len() != KEM_PK + 32 {
        return Err("invalid hybrid client share length".into());
    }
    let (pk, peer) = client.split_at(KEM_PK);
    let sk = trusted_entropy::random::<32>()?;
    let dh = x25519_shared(&sk[..], peer)?;
    let (mut ct, kem_secret) = kem_encaps(pk)?;
    let mut secret = Zeroizing::new(Vec::with_capacity(64));
    secret.extend_from_slice(&kem_secret);
    ct.extend_from_slice(&x25519_public(&sk[..])?);
    secret.extend_from_slice(&dh);
    Ok((ct, secret))
}
pub(super) fn hybrid_finish(private: &[u8], server: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if private.len() != KEM_SK + 32 || server.len() != KEM_CT + 32 {
        return Err("invalid hybrid share or state length".into());
    }
    let (dk, sk) = private.split_at(KEM_SK);
    let (ct, peer) = server.split_at(KEM_CT);
    let dh = x25519_shared(sk, peer)?;
    let kem_secret = kem_decaps(dk, ct)?;
    let mut secret = Zeroizing::new(Vec::with_capacity(64));
    secret.extend_from_slice(&kem_secret);
    secret.extend_from_slice(&dh);
    Ok(secret)
}
