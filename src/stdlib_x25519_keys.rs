//! RFC 8410 key containers, independent of certificate parsing.
use super::pqc;
use crate::Result;
use p256::pkcs8::der::{
    asn1::{BitStringRef, ObjectIdentifier, OctetStringRef},
    Decode, Document, Encode,
};
use p256::pkcs8::spki::SubjectPublicKeyInfoRef;
use p256::pkcs8::{AlgorithmIdentifierRef, LineEnding, PrivateKeyInfo, SecretDocument};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

const OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.101.110");
const ALGORITHM: AlgorithmIdentifierRef<'static> = AlgorithmIdentifierRef {
    oid: OID,
    parameters: None,
};

fn check_length(raw: &[u8]) -> Result<()> {
    if raw.len() != 32 {
        return Err("invalid X25519 key length".into());
    }
    Ok(())
}

fn private_document(raw: &[u8]) -> Result<SecretDocument> {
    check_length(raw)?;
    // RFC 8410 wraps the raw scalar in a second OCTET STRING inside PKCS#8.
    let mut buffer = Zeroizing::new([0u8; 34]);
    let inner = OctetStringRef::new(raw)
        .map_err(|_| "invalid X25519 key")?
        .encode_to_slice(&mut buffer[..])
        .map_err(|_| "PKCS#8 encoding failed")?;
    SecretDocument::try_from(PrivateKeyInfo::new(ALGORITHM, inner))
        .map_err(|_| "PKCS#8 encoding failed".into())
}

pub(super) fn export_der(raw: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    Ok(Zeroizing::new(private_document(raw)?.as_bytes().to_vec()))
}

pub(super) fn import_der(der: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let info = PrivateKeyInfo::from_der(der).map_err(|_| "invalid X25519 PKCS#8 key")?;
    if info.algorithm != ALGORITHM {
        return Err("invalid X25519 algorithm identifier".into());
    }
    let inner =
        OctetStringRef::from_der(info.private_key).map_err(|_| "invalid X25519 private key")?;
    let raw = inner.as_bytes();
    check_length(raw)?;
    if let Some(public) = info.public_key {
        let derived = pqc::x25519_public(raw)?;
        if !bool::from(derived.as_slice().ct_eq(public)) {
            return Err("inconsistent X25519 key pair".into());
        }
    }
    Ok(Zeroizing::new(raw.to_vec()))
}

pub(super) fn export_pem(raw: &[u8]) -> Result<Zeroizing<String>> {
    private_document(raw)?
        .to_pem("PRIVATE KEY", LineEnding::LF)
        .map_err(|_| "PKCS#8 PEM encoding failed".into())
}

pub(super) fn import_pem(pem: &str) -> Result<Zeroizing<Vec<u8>>> {
    let (label, doc) = SecretDocument::from_pem(pem).map_err(|_| "invalid PKCS#8 PEM")?;
    if label != "PRIVATE KEY" {
        return Err("invalid PKCS#8 PEM label".into());
    }
    import_der(doc.as_bytes())
}

fn public_document(raw: &[u8]) -> Result<Document> {
    check_length(raw)?;
    let info = SubjectPublicKeyInfoRef {
        algorithm: ALGORITHM,
        subject_public_key: BitStringRef::from_bytes(raw)
            .map_err(|_| "invalid X25519 public key")?,
    };
    Document::try_from(info).map_err(|_| "SPKI encoding failed".into())
}

pub(super) fn export_spki_der(raw: &[u8]) -> Result<Vec<u8>> {
    Ok(public_document(raw)?.as_bytes().to_vec())
}

pub(super) fn import_spki_der(der: &[u8]) -> Result<Vec<u8>> {
    let info = SubjectPublicKeyInfoRef::from_der(der).map_err(|_| "invalid X25519 SPKI key")?;
    if info.algorithm != ALGORITHM {
        return Err("invalid X25519 algorithm identifier".into());
    }
    let raw = info
        .subject_public_key
        .as_bytes()
        .ok_or("unaligned X25519 public key")?;
    check_length(raw)?;
    // Agreement, not serialization, rejects low-order public inputs.
    Ok(raw.to_vec())
}

pub(super) fn export_spki_pem(raw: &[u8]) -> Result<String> {
    public_document(raw)?
        .to_pem("PUBLIC KEY", LineEnding::LF)
        .map_err(|_| "SPKI PEM encoding failed".into())
}

pub(super) fn import_spki_pem(pem: &str) -> Result<Vec<u8>> {
    let (label, doc) = Document::from_pem(pem).map_err(|_| "invalid SPKI PEM")?;
    if label != "PUBLIC KEY" {
        return Err("invalid SPKI PEM label".into());
    }
    import_spki_der(doc.as_bytes())
}
