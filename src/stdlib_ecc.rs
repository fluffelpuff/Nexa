//! NIST curve adapters and ECDH on the existing secp256k1 backend.
use crate::{trusted_entropy, Result};
use zeroize::Zeroizing;

// All EC key codecs delegate ASN.1 and curve validation to the same backend.
macro_rules! key_codecs {
    ($curve:ident, $secret:ident, $public:ident, $SecretKey:ident, $PublicKey:ident) => {
        use $curve::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey};
        pub(in crate::stdlib) fn export_der(raw: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
            let der = $secret(raw)?
                .to_pkcs8_der()
                .map_err(|_| "PKCS#8 export failed")?;
            Ok(Zeroizing::new(der.as_bytes().to_vec()))
        }
        pub(in crate::stdlib) fn import_der(der: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
            let key = $SecretKey::from_pkcs8_der(der).map_err(|_| "invalid PKCS#8 key")?;
            Ok(Zeroizing::new(key.to_bytes().to_vec()))
        }
        pub(in crate::stdlib) fn export_pem(raw: &[u8]) -> Result<Zeroizing<String>> {
            $secret(raw)?
                .to_pkcs8_pem($curve::pkcs8::LineEnding::LF)
                .map_err(|_| "PKCS#8 export failed".into())
        }
        pub(in crate::stdlib) fn import_pem(pem: &str) -> Result<Zeroizing<Vec<u8>>> {
            let key = $SecretKey::from_pkcs8_pem(pem).map_err(|_| "invalid PKCS#8 PEM key")?;
            Ok(Zeroizing::new(key.to_bytes().to_vec()))
        }
        pub(in crate::stdlib) fn export_spki_der(raw: &[u8]) -> Result<Vec<u8>> {
            let key = $public(raw)?;
            let der = key.to_public_key_der().map_err(|_| "SPKI export failed")?;
            Ok(der.as_bytes().to_vec())
        }
        pub(in crate::stdlib) fn import_spki_der(der: &[u8]) -> Result<Vec<u8>> {
            let key = $PublicKey::from_public_key_der(der).map_err(|_| "invalid SPKI key")?;
            Ok(key.to_encoded_point(true).as_bytes().to_vec())
        }
        pub(in crate::stdlib) fn export_spki_pem(raw: &[u8]) -> Result<String> {
            $public(raw)?
                .to_public_key_pem($curve::pkcs8::LineEnding::LF)
                .map_err(|_| "SPKI export failed".into())
        }
        pub(in crate::stdlib) fn import_spki_pem(pem: &str) -> Result<Vec<u8>> {
            let key = $PublicKey::from_public_key_pem(pem).map_err(|_| "invalid SPKI PEM key")?;
            Ok(key.to_encoded_point(true).as_bytes().to_vec())
        }
    };
}

macro_rules! curve {
    ($module:ident, $curve:ident, $size:expr) => {
        pub(super) mod $module {
            use super::*;
            use $curve::ecdsa::signature::hazmat::{PrehashSigner, PrehashVerifier};
            use $curve::elliptic_curve::sec1::ToEncodedPoint;
            use $curve::{
                ecdsa::{Signature, SigningKey, VerifyingKey},
                PublicKey, SecretKey,
            };

            fn secret(raw: &[u8]) -> Result<SecretKey> {
                if raw.len() != $size {
                    return Err("invalid EC scalar length".into());
                }
                SecretKey::from_slice(raw).map_err(|_| "invalid EC scalar".into())
            }
            fn public_key(raw: &[u8]) -> Result<PublicKey> {
                if ![1 + $size, 1 + 2 * $size].contains(&raw.len()) {
                    return Err("invalid EC public key length".into());
                }
                PublicKey::from_sec1_bytes(raw).map_err(|_| "invalid EC public key".into())
            }
            pub(in crate::stdlib) fn generate() -> Result<Zeroizing<Vec<u8>>> {
                let mut rng = trusted_entropy::rng()?;
                use rand_core::RngCore;
                for _ in 0..8 {
                    let mut raw = Zeroizing::new(vec![0; $size]);
                    rng.fill_bytes(&mut raw[..]);
                    if secret(&raw).is_ok() {
                        return Ok(raw);
                    }
                }
                Err("EC key generation failed".into())
            }
            pub(in crate::stdlib) fn public(raw: &[u8]) -> Result<Vec<u8>> {
                Ok(secret(raw)?
                    .public_key()
                    .to_encoded_point(true)
                    .as_bytes()
                    .to_vec())
            }
            fn signature(raw: &[u8], digest: &[u8]) -> Result<Signature> {
                if digest.len() != $size {
                    return Err("invalid ECDSA digest length".into());
                }
                SigningKey::from(secret(raw)?)
                    .sign_prehash(digest)
                    .map_err(|_| "ECDSA signing failed".into())
            }
            pub(in crate::stdlib) fn sign(raw: &[u8], digest: &[u8]) -> Result<Vec<u8>> {
                Ok(signature(raw, digest)?.to_der().as_bytes().to_vec())
            }
            fn verify_signature(raw: &[u8], digest: &[u8], sig: &Signature) -> bool {
                if digest.len() != $size || ![1 + $size, 1 + 2 * $size].contains(&raw.len()) {
                    return false;
                }
                let Ok(key) = VerifyingKey::from_sec1_bytes(raw) else {
                    return false;
                };
                key.verify_prehash(digest, sig).is_ok()
            }
            pub(in crate::stdlib) fn verify(raw: &[u8], digest: &[u8], signature: &[u8]) -> bool {
                if signature.len() > 2 * $size + 8 {
                    return false;
                }
                let Ok(sig) = Signature::from_der(signature) else {
                    return false;
                };
                verify_signature(raw, digest, &sig)
            }
            // JOSE uses fixed-width R || S, not the ASN.1 DER encoding of the ECC API.
            pub(in crate::stdlib) fn sign_jose(raw: &[u8], digest: &[u8]) -> Result<Vec<u8>> {
                Ok(signature(raw, digest)?.to_bytes().to_vec())
            }
            pub(in crate::stdlib) fn verify_jose(
                raw: &[u8],
                digest: &[u8],
                signature: &[u8],
            ) -> bool {
                if signature.len() != 2 * $size {
                    return false;
                }
                let Ok(sig) = Signature::from_slice(signature) else {
                    return false;
                };
                verify_signature(raw, digest, &sig)
            }
            pub(in crate::stdlib) fn shared(raw: &[u8], peer: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
                let private = secret(raw)?;
                let public = public_key(peer)?;
                let shared =
                    $curve::ecdh::diffie_hellman(private.to_nonzero_scalar(), public.as_affine());
                Ok(Zeroizing::new(shared.raw_secret_bytes().to_vec()))
            }
            key_codecs!($curve, secret, public_key, SecretKey, PublicKey);
        }
    };
}
curve!(p256_ops, p256, 32);
curve!(p384_ops, p384, 48);

pub(super) fn secp256k1_shared(raw: &[u8], peer: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let private = secp256k1_keys::secret(raw)?;
    let public = secp256k1_keys::public_key(peer)?;
    let shared = k256::ecdh::diffie_hellman(private.to_nonzero_scalar(), public.as_affine());
    Ok(Zeroizing::new(shared.raw_secret_bytes().to_vec()))
}

pub(super) mod secp256k1_keys {
    use super::*;
    use k256::elliptic_curve::sec1::ToEncodedPoint;
    use k256::{PublicKey, SecretKey};

    pub(super) fn secret(raw: &[u8]) -> Result<SecretKey> {
        if raw.len() != 32 {
            return Err("invalid secp256k1 scalar length".into());
        }
        SecretKey::from_slice(raw).map_err(|_| "invalid secp256k1 scalar".into())
    }
    pub(super) fn public_key(raw: &[u8]) -> Result<PublicKey> {
        if !matches!(raw.len(), 33 | 65) {
            return Err("invalid secp256k1 key length".into());
        }
        PublicKey::from_sec1_bytes(raw).map_err(|_| "invalid secp256k1 public key".into())
    }
    key_codecs!(k256, secret, public_key, SecretKey, PublicKey);
}
