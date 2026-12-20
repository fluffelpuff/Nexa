//! BIP-32/39 wallet primitives and secp256k1 signatures; no transaction/network API.
use crate::{trusted_entropy, Result};
use bip32::{ChildNumber, ExtendedKey, ExtendedKeyAttrs, Prefix, XPrv, XPub};
use bip39::{Language, Mnemonic};
use k256::ecdsa::signature::hazmat::{PrehashSigner, PrehashVerifier};
use k256::{ecdsa, schnorr};
use zeroize::Zeroizing;

fn language(name: &str) -> Result<Language> {
    match name {
        "en" => Ok(Language::English),
        "ja" => Ok(Language::Japanese),
        "ko" => Ok(Language::Korean),
        "es" => Ok(Language::Spanish),
        "fr" => Ok(Language::French),
        "it" => Ok(Language::Italian),
        "cs" => Ok(Language::Czech),
        "pt" => Ok(Language::Portuguese),
        "zh-Hans" => Ok(Language::SimplifiedChinese),
        "zh-Hant" => Ok(Language::TraditionalChinese),
        _ => Err("unsupported BIP-39 language".into()),
    }
}

pub(super) fn mnemonic_from_entropy(lang: &str, entropy: &[u8]) -> Result<Zeroizing<String>> {
    if !matches!(entropy.len(), 16 | 20 | 24 | 28 | 32) {
        return Err("invalid BIP-39 entropy length".into());
    }
    let m = Mnemonic::from_entropy_in(language(lang)?, entropy)
        .map_err(|_| "invalid BIP-39 entropy")?;
    Ok(Zeroizing::new(m.to_string()))
}

pub(super) fn mnemonic_generate(lang: &str, words: i64) -> Result<Zeroizing<String>> {
    let length = match words {
        12 => 16,
        15 => 20,
        18 => 24,
        21 => 28,
        24 => 32,
        _ => return Err("invalid BIP-39 word count".into()),
    };
    let entropy = trusted_entropy::bytes(length)?;
    mnemonic_from_entropy(lang, &entropy)
}

fn mnemonic(lang: &str, phrase: &str) -> Result<Mnemonic> {
    Mnemonic::parse_in(language(lang)?, phrase).map_err(|_| "invalid BIP-39 mnemonic".into())
}

pub(super) fn mnemonic_valid(lang: &str, phrase: &str) -> bool {
    mnemonic(lang, phrase).is_ok()
}

pub(super) fn mnemonic_seed(
    lang: &str,
    phrase: &str,
    passphrase: &str,
) -> Result<Zeroizing<[u8; 64]>> {
    Ok(Zeroizing::new(mnemonic(lang, phrase)?.to_seed(passphrase)))
}

fn prefixes(network: &str) -> Result<(Prefix, Prefix)> {
    match network {
        "mainnet" => Ok((Prefix::XPRV, Prefix::XPUB)),
        "testnet" | "regtest" => Ok((Prefix::TPRV, Prefix::TPUB)),
        _ => Err("unknown Bitcoin network".into()),
    }
}

fn path_indices(path: &str) -> Result<Vec<ChildNumber>> {
    let path = super::bitcoin::parse_path(path)?;
    path.into_iter()
        .map(|n| {
            let hardened = n >= 1i64 << 31;
            ChildNumber::new((n & 0x7fff_ffff) as u32, hardened)
                .map_err(|_| "invalid wallet path index".into())
        })
        .collect()
}

// BIP-32 permits all seed lengths from 128 to 512 bits. The dependency's
// convenience constructor accepts only three sizes, so use the same HMAC
// primitive and its checked extended-key parser for the remaining sizes.
fn master_key(seed: &[u8]) -> Result<XPrv> {
    if !(16..=64).contains(&seed.len()) {
        return Err("invalid BIP-32 seed length".into());
    }
    if matches!(seed.len(), 16 | 32 | 64) {
        return XPrv::new(seed).map_err(|_| "invalid BIP-32 master key".into());
    }
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha2::Sha512>::new_from_slice(b"Bitcoin seed")
        .map_err(|_| "BIP-32 HMAC initialization failed")?;
    mac.update(seed);
    let mut digest = mac.finalize().into_bytes();
    let mut material = Zeroizing::new([0u8; 64]);
    material.copy_from_slice(&digest);
    use zeroize::Zeroize;
    digest.as_mut_slice().zeroize();
    let mut key = ExtendedKey {
        prefix: Prefix::XPRV,
        attrs: ExtendedKeyAttrs {
            depth: 0,
            parent_fingerprint: [0; 4],
            child_number: ChildNumber::new(0, false).map_err(|_| "invalid BIP-32 root child")?,
            chain_code: [0; 32],
        },
        key_bytes: [0; 33],
    };
    key.key_bytes[1..].copy_from_slice(&material[..32]);
    key.attrs.chain_code.copy_from_slice(&material[32..]);
    XPrv::try_from(key).map_err(|_| "invalid BIP-32 master key".into())
}

fn wallet_prefixes(network: &str, purpose: i64) -> Result<(Prefix, Prefix)> {
    match (network, purpose) {
        ("mainnet", 49) => Ok((Prefix::YPRV, Prefix::YPUB)),
        ("mainnet", 84) => Ok((Prefix::ZPRV, Prefix::ZPUB)),
        ("testnet" | "regtest", 49) => Ok((
            Prefix::from_parts_unchecked("uprv", 0x044a4e28),
            Prefix::from_parts_unchecked("upub", 0x044a5262),
        )),
        ("testnet" | "regtest", 84) => Ok((
            Prefix::from_parts_unchecked("vprv", 0x045f18bc),
            Prefix::from_parts_unchecked("vpub", 0x045f1cf6),
        )),
        (_, 44 | 86) => prefixes(network),
        _ => Err("invalid wallet network or purpose".into()),
    }
}

fn parse_extended(network: &str, encoded: &str, private: bool) -> Result<ExtendedKey> {
    if !matches!(encoded.len(), 111 | 112) {
        return Err("invalid extended key length".into());
    }
    let key: ExtendedKey = encoded.parse().map_err(|_| "invalid extended key")?;
    let mut allowed = false;
    for purpose in [44, 49, 84] {
        let (prv, pubkey) = wallet_prefixes(network, purpose)?;
        allowed |= key.prefix == if private { prv } else { pubkey };
    }
    if !allowed {
        return Err("invalid extended key network or kind".into());
    }
    if (private && key.key_bytes[0] != 0) || (!private && !matches!(key.key_bytes[0], 2 | 3)) {
        return Err("invalid extended key marker".into());
    }
    if key.attrs.depth == 0
        && (key.attrs.parent_fingerprint != [0; 4]
            || key.attrs.child_number
                != ChildNumber::new(0, false).map_err(|_| "invalid root child")?)
    {
        return Err("invalid extended root metadata".into());
    }
    Ok(key)
}

fn public_extended(network: &str, encoded: &str) -> Result<XPub> {
    let (_, prefix) = prefixes(network)?;
    let key = parse_extended(network, encoded, false)?;
    if key.prefix != prefix {
        return Err("convert extended key to BIP-32 prefix first".into());
    }
    XPub::try_from(key).map_err(|_| "invalid extended public key".into())
}

pub(super) fn convert_extended(
    network: &str,
    encoded: &str,
    purpose: i64,
) -> Result<Zeroizing<String>> {
    let (prv, pubkey) = wallet_prefixes(network, purpose)?;
    // Convert serialization, never reinterpret a key as belonging to another network.
    // The chosen prefix does not prove that the key was derived along that path.
    let private = encoded
        .as_bytes()
        .get(1..4)
        .is_some_and(|suffix| suffix == b"prv");
    let mut key = parse_extended(network, encoded, private)?;
    let (standard_prv, standard_pub) = prefixes(network)?;
    if private {
        key.prefix = standard_prv;
        let key = XPrv::try_from(key).map_err(|_| "invalid extended private key")?;
        Ok(key.to_string(prv))
    } else {
        key.prefix = standard_pub;
        let key = XPub::try_from(key).map_err(|_| "invalid extended public key")?;
        Ok(Zeroizing::new(key.to_string(pubkey)))
    }
}

pub(super) fn extended_public(network: &str, encoded: &str) -> Result<Vec<u8>> {
    Ok(public_extended(network, encoded)?.to_bytes().to_vec())
}

pub(super) fn derive_private(network: &str, seed: &[u8], path: &str) -> Result<Zeroizing<String>> {
    let (prefix, _) = prefixes(network)?;
    let mut key = master_key(seed)?;
    for child in path_indices(path)? {
        key = key
            .derive_child(child)
            .map_err(|_| "BIP-32 child derivation failed")?;
    }
    Ok(key.to_string(prefix))
}

fn private_extended(network: &str, encoded: &str) -> Result<XPrv> {
    let (prefix, _) = prefixes(network)?;
    let key = parse_extended(network, encoded, true)?;
    if key.prefix != prefix {
        return Err("convert extended key to BIP-32 prefix first".into());
    }
    XPrv::try_from(key).map_err(|_| "invalid extended private key".into())
}

pub(super) fn neuter(network: &str, encoded: &str) -> Result<String> {
    let (_, prefix) = prefixes(network)?;
    Ok(private_extended(network, encoded)?
        .public_key()
        .to_string(prefix))
}

pub(super) fn extended_scalar(network: &str, encoded: &str) -> Result<Zeroizing<[u8; 32]>> {
    Ok(Zeroizing::new(
        private_extended(network, encoded)?.to_bytes(),
    ))
}

pub(super) fn derive_public(network: &str, encoded: &str, relative: &str) -> Result<String> {
    let (_, prefix) = prefixes(network)?;
    let mut key = public_extended(network, encoded)?;
    // The path is relative to the supplied xpub, not to the master key.
    let path = if relative.is_empty() {
        "m".to_owned()
    } else {
        format!("m/{relative}")
    };
    let children = path_indices(&path)?;
    if children.iter().any(|c| c.is_hardened()) {
        return Err("hardened public derivation not allowed".into());
    }
    if usize::from(key.attrs().depth) + children.len() > 255 {
        return Err("BIP-32 depth limit".into());
    }
    for child in children {
        key = key
            .derive_child(child)
            .map_err(|_| "BIP-32 child derivation failed")?;
    }
    Ok(key.to_string(prefix))
}

fn secret(raw: &[u8]) -> Result<ecdsa::SigningKey> {
    if raw.len() != 32 {
        return Err("invalid secp256k1 scalar length".into());
    }
    ecdsa::SigningKey::from_slice(raw).map_err(|_| "invalid secp256k1 scalar".into())
}
fn digest(raw: &[u8]) -> Result<&[u8; 32]> {
    raw.try_into()
        .map_err(|_| "expected 32-byte message digest".into())
}

pub(super) fn generate_private() -> Result<Zeroizing<[u8; 32]>> {
    // Rejection sampling is bounded; there is no modulo reduction or insecure fallback.
    for _ in 0..4 {
        let raw = trusted_entropy::random::<32>()?;
        if secret(&raw[..]).is_ok() {
            return Ok(raw);
        }
    }
    Err("secp256k1 key generation failed".into())
}

pub(super) fn public(raw: &[u8]) -> Result<Vec<u8>> {
    Ok(secret(raw)?
        .verifying_key()
        .to_encoded_point(true)
        .as_bytes()
        .to_vec())
}

pub(super) fn ecdsa_sign(raw: &[u8], msg: &[u8]) -> Result<Vec<u8>> {
    let signature: ecdsa::Signature = secret(raw)?
        .sign_prehash(digest(msg)?)
        .map_err(|_| "ECDSA signing failed")?;
    let signature = signature.normalize_s().unwrap_or(signature);
    Ok(signature.to_der().as_bytes().to_vec())
}

pub(super) fn ecdsa_verify(pk: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    if !matches!(pk.len(), 33 | 65) || sig.len() > 72 {
        return false;
    }
    let (Ok(pk), Ok(msg), Ok(sig)) = (
        ecdsa::VerifyingKey::from_sec1_bytes(pk),
        digest(msg),
        ecdsa::Signature::from_der(sig),
    ) else {
        return false;
    };
    // Bitcoin signing policy uses strict DER and low-S signatures.
    sig.normalize_s().is_none() && pk.verify_prehash(msg, &sig).is_ok()
}

pub(super) fn schnorr_public(raw: &[u8]) -> Result<Vec<u8>> {
    if raw.len() != 32 {
        return Err("invalid Schnorr scalar length".into());
    }
    let k = schnorr::SigningKey::from_bytes(raw).map_err(|_| "invalid Schnorr scalar")?;
    Ok(k.verifying_key().to_bytes().to_vec())
}

pub(super) fn schnorr_sign(raw: &[u8], msg: &[u8]) -> Result<Vec<u8>> {
    if raw.len() != 32 {
        return Err("invalid Schnorr scalar length".into());
    }
    let msg = digest(msg)?;
    let k = schnorr::SigningKey::from_bytes(raw).map_err(|_| "invalid Schnorr scalar")?;
    let aux = trusted_entropy::random::<32>()?;
    Ok(k.sign_prehash_with_aux_rand(msg, &aux)
        .map_err(|_| "Schnorr signing failed")?
        .to_bytes()
        .to_vec())
}

pub(super) fn schnorr_verify(pk: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    if pk.len() != 32 || sig.len() != 64 {
        return false;
    }
    let (Ok(pk), Ok(msg), Ok(sig)) = (
        schnorr::VerifyingKey::from_bytes(pk),
        digest(msg),
        schnorr::Signature::try_from(sig),
    ) else {
        return false;
    };
    pk.verify_raw(msg, &sig).is_ok()
}

pub(super) fn derive_child_private(
    network: &str,
    encoded: &str,
    relative: &str,
) -> Result<Zeroizing<String>> {
    let (prefix, _) = prefixes(network)?;
    let mut key = private_extended(network, encoded)?;
    let path = if relative.is_empty() {
        "m".to_owned()
    } else {
        format!("m/{relative}")
    };
    let children = path_indices(&path)?;
    if usize::from(key.attrs().depth) + children.len() > 255 {
        return Err("BIP-32 depth limit".into());
    }
    for child in children {
        key = key
            .derive_child(child)
            .map_err(|_| "BIP-32 child derivation failed")?;
    }
    Ok(key.to_string(prefix))
}

fn tap_tweak(internal: &[u8], root: &[u8]) -> Result<k256::Scalar> {
    use k256::elliptic_curve::PrimeField;
    if internal.len() != 32 || !matches!(root.len(), 0 | 32) {
        return Err("invalid Taproot internal key or Merkle root length".into());
    }
    // BIP-341 tagged hash; an empty root denotes the BIP-86 key-only output.
    let tag = super::hash::sha256(b"TapTweak");
    let mut preimage = Vec::with_capacity(128);
    preimage.extend_from_slice(&tag);
    preimage.extend_from_slice(&tag);
    preimage.extend_from_slice(internal);
    preimage.extend_from_slice(root);
    let tweak = super::hash::sha256(&preimage);
    Option::<k256::Scalar>::from(k256::Scalar::from_repr(tweak.into()))
        .ok_or_else(|| "Taproot tweak outside scalar field".into())
}

pub(super) fn taproot_output(internal: &[u8], root: &[u8]) -> Result<Vec<u8>> {
    use k256::{elliptic_curve::sec1::ToEncodedPoint, ProjectivePoint};
    if internal.len() != 32 {
        return Err("invalid Taproot internal key length".into());
    }
    let key =
        schnorr::VerifyingKey::from_bytes(internal).map_err(|_| "invalid Taproot internal key")?;
    let tweak = tap_tweak(internal, root)?;
    let output = ProjectivePoint::from(*key.as_affine()) + ProjectivePoint::GENERATOR * tweak;
    let encoded = output.to_affine().to_encoded_point(true);
    let x = encoded.x().ok_or("Taproot output is point at infinity")?;
    Ok(x.to_vec())
}

pub(super) fn taproot_private(raw: &[u8], root: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    use k256::{elliptic_curve::PrimeField, Scalar};
    // Schnorr signing keys normalize the secret for the even-Y internal point.
    if raw.len() != 32 {
        return Err("invalid Taproot private key length".into());
    }
    let key = schnorr::SigningKey::from_bytes(raw).map_err(|_| "invalid Taproot private key")?;
    let normalized = Zeroizing::new(<[u8; 32]>::from(key.to_bytes()));
    let scalar = Zeroizing::new(
        Option::<Scalar>::from(Scalar::from_repr((*normalized).into()))
            .ok_or("invalid Taproot scalar")?,
    );
    let tweak = tap_tweak(&key.verifying_key().to_bytes(), root)?;
    let output = Zeroizing::new(*scalar + tweak);
    if bool::from(output.is_zero()) {
        return Err("invalid zero Taproot scalar".into());
    }
    Ok(Zeroizing::new(output.to_bytes().into()))
}

fn hash160(raw: &[u8]) -> [u8; 20] {
    use ripemd::{Digest, Ripemd160};
    Ripemd160::digest(super::hash::sha256(raw)).into()
}

pub(super) fn address_from_public(network: &str, purpose: i64, raw: &[u8]) -> Result<String> {
    use k256::elliptic_curve::sec1::ToEncodedPoint;
    if !matches!(raw.len(), 33 | 65) {
        return Err("invalid SEC1 public key length".into());
    }
    let key = k256::PublicKey::from_sec1_bytes(raw).map_err(|_| "invalid secp256k1 public key")?;
    if purpose != 44 && raw.len() != 33 {
        return Err("wallet requires compressed public key".into());
    }
    let h = hash160(raw);
    match purpose {
        44 => super::bitcoin::legacy(network, &h, false),
        49 => {
            let mut script = vec![0, 20];
            script.extend_from_slice(&h);
            super::bitcoin::legacy(network, &hash160(&script), true)
        }
        84 => super::bitcoin::witness(network, 0, &h),
        86 => {
            let point = key.to_encoded_point(true);
            let output = taproot_output(point.x().ok_or("invalid public key")?, &[])?;
            super::bitcoin::witness(network, 1, &output)
        }
        _ => Err("unsupported Bitcoin wallet purpose".into()),
    }
}

pub(super) fn address_from_script(network: &str, script: &[u8], witness: bool) -> Result<String> {
    if script.len() > 10_000 {
        return Err("Bitcoin script length limit".into());
    }
    if witness {
        super::bitcoin::witness(network, 0, &super::hash::sha256(script))
    } else {
        super::bitcoin::legacy(network, &hash160(script), true)
    }
}
