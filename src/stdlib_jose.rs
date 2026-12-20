//! Restricted compact JOSE profiles with optional authenticated claim policy.
use super::{ecc, ed25519_ops, extra, kdf, rsa_ops, symmetric};
use crate::Result;
use sha2::{Digest, Sha256, Sha384};
use zeroize::Zeroizing;

// Exact protected headers deliberately reject algorithm negotiation, extensions,
// untrusted key URLs and duplicate/ambiguous header fields.
#[derive(Clone, Copy)]
pub(super) enum Jws {
    Hs256,
    Hs384,
    Hs512,
    Es256,
    Es384,
    Ed25519,
    Ps256,
    Ps384,
    Ps512,
}
impl Jws {
    fn header(self) -> &'static str {
        match self {
            Self::Hs256 => "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
            Self::Hs384 => "eyJhbGciOiJIUzM4NCIsInR5cCI6IkpXVCJ9",
            Self::Hs512 => "eyJhbGciOiJIUzUxMiIsInR5cCI6IkpXVCJ9",
            Self::Es256 => "eyJhbGciOiJFUzI1NiIsInR5cCI6IkpXVCJ9",
            Self::Es384 => "eyJhbGciOiJFUzM4NCIsInR5cCI6IkpXVCJ9",
            Self::Ps256 => "eyJhbGciOiJQUzI1NiIsInR5cCI6IkpXVCJ9",
            Self::Ps384 => "eyJhbGciOiJQUzM4NCIsInR5cCI6IkpXVCJ9",
            Self::Ps512 => "eyJhbGciOiJQUzUxMiIsInR5cCI6IkpXVCJ9",
            Self::Ed25519 => "eyJhbGciOiJFZDI1NTE5IiwidHlwIjoiSldUIn0",
        }
    }
    fn hmac(self) -> Option<(kdf::Hash, usize)> {
        match self {
            Self::Hs256 => Some((kdf::Hash::Sha256, 32)),
            Self::Hs384 => Some((kdf::Hash::Sha384, 48)),
            Self::Hs512 => Some((kdf::Hash::Sha512, 64)),
            _ => None,
        }
    }
    fn sign_bytes(self, key: &[u8], input: &[u8]) -> Result<Vec<u8>> {
        if let Some((hash, minimum)) = self.hmac() {
            if key.len() < minimum {
                return Err("JWS key below profile minimum".into());
            }
            return kdf::mac(hash, key, input);
        }
        match self {
            Self::Es256 => ecc::p256_ops::sign_jose(key, &Sha256::digest(input)),
            Self::Es384 => ecc::p384_ops::sign_jose(key, &Sha384::digest(input)),
            Self::Ps256 => rsa_ops::sign(rsa_ops::PssHash::Sha256, key, input),
            Self::Ps384 => rsa_ops::sign(rsa_ops::PssHash::Sha384, key, input),
            Self::Ps512 => rsa_ops::sign(rsa_ops::PssHash::Sha512, key, input),
            Self::Ed25519 => Ok(ed25519_ops::sign(key, input)?.to_vec()),
            _ => Err("invalid JWS profile".into()),
        }
    }
    fn verify_bytes(self, key: &[u8], input: &[u8], tag: &[u8]) -> Result<bool> {
        if let Some((hash, minimum)) = self.hmac() {
            if key.len() < minimum {
                return Err("JWS key below profile minimum".into());
            }
            return kdf::verify(hash, key, input, tag);
        }
        Ok(match self {
            Self::Es256 => ecc::p256_ops::verify_jose(key, &Sha256::digest(input), tag),
            Self::Es384 => ecc::p384_ops::verify_jose(key, &Sha384::digest(input), tag),
            Self::Ps256 => rsa_ops::verify(rsa_ops::PssHash::Sha256, key, input, tag),
            Self::Ps384 => rsa_ops::verify(rsa_ops::PssHash::Sha384, key, input, tag),
            Self::Ps512 => rsa_ops::verify(rsa_ops::PssHash::Sha512, key, input, tag),
            Self::Ed25519 => ed25519_ops::verify(key, input, tag),
            _ => false,
        })
    }
}
const JWE: &str = "eyJhbGciOiJkaXIiLCJlbmMiOiJBMjU2R0NNIn0";
const RSA_JWE: &str = "eyJhbGciOiJSU0EtT0FFUC0yNTYiLCJlbmMiOiJBMjU2R0NNIn0";

fn claims(raw: &str) -> Result<()> {
    if !raw.trim_start().starts_with('{') {
        return Err("invalid JWT claims object".into());
    }
    extra::validate_json(raw)
}

fn segments<const N: usize>(token: &str) -> Result<[&str; N]> {
    let mut parts = token.split('.');
    let mut out = [""; N];
    for part in &mut out {
        *part = parts.next().ok_or("invalid JOSE compact serialization")?;
    }
    if parts.next().is_some() {
        return Err("invalid JOSE compact serialization".into());
    }
    Ok(out)
}

pub(super) fn sign(profile: Jws, key: &[u8], payload: &str) -> Result<String> {
    let header = profile.header();
    claims(payload)?;
    let body = extra::b64_url_encode(payload.as_bytes())?;
    let input = format!("{header}.{body}");
    let tag = profile.sign_bytes(key, input.as_bytes())?;
    Ok(format!("{input}.{}", extra::b64_url_encode(&tag)?))
}

pub(super) fn verify(profile: Jws, key: &[u8], token: &str) -> Result<String> {
    let expected = profile.header();
    let [header, body, signature] = segments::<3>(token)?;
    if header != expected {
        return Err("unsupported JWS protected header".into());
    }
    let tag = extra::b64_url_decode(signature)?;
    let input = &token.as_bytes()[..header.len() + 1 + body.len()];
    if !profile.verify_bytes(key, input, &tag)? {
        return Err("JWS authentication failed".into());
    }
    let raw = String::from_utf8(extra::b64_url_decode(body)?).map_err(|_| "invalid JWT UTF-8")?;
    claims(&raw)?;
    Ok(raw)
}

pub(super) fn encrypt(key: &[u8], payload: &[u8]) -> Result<String> {
    let sealed = symmetric::seal(symmetric::Cipher::Aes256, key, payload, JWE.as_bytes())?;
    let (nonce, rest) = sealed.split_at(12);
    let (ciphertext, tag) = rest.split_at(rest.len() - 16);
    Ok(format!(
        "{JWE}..{}.{}.{}",
        extra::b64_url_encode(nonce)?,
        extra::b64_url_encode(ciphertext)?,
        extra::b64_url_encode(tag)?
    ))
}

pub(super) fn decrypt(key: &[u8], token: &str) -> Result<Zeroizing<Vec<u8>>> {
    let [header, encrypted_key, iv, ciphertext, tag] = segments::<5>(token)?;
    if header != JWE || !encrypted_key.is_empty() {
        return Err("unsupported JWE protected header".into());
    }
    let iv = extra::b64_url_decode(iv)?;
    let ciphertext = extra::b64_url_decode(ciphertext)?;
    let tag = extra::b64_url_decode(tag)?;
    if iv.len() != 12 || tag.len() != 16 {
        return Err("invalid JWE field length".into());
    }
    let mut sealed = Vec::with_capacity(iv.len() + ciphertext.len() + tag.len());
    sealed.extend_from_slice(&iv);
    sealed.extend_from_slice(&ciphertext);
    sealed.extend_from_slice(&tag);
    symmetric::open(symmetric::Cipher::Aes256, key, &sealed, header.as_bytes())
}

// RFC 7518 RSA-OAEP-256 with a fresh 256-bit content-encryption key per message.
pub(super) fn encrypt_rsa(key: &[u8], payload: &[u8]) -> Result<String> {
    let cek = crate::trusted_entropy::random::<32>()?;
    let wrapped = rsa_ops::encrypt(key, &cek[..])?;
    let sealed = symmetric::seal(
        symmetric::Cipher::Aes256,
        &cek[..],
        payload,
        RSA_JWE.as_bytes(),
    )?;
    let (nonce, rest) = sealed.split_at(12);
    let (ciphertext, tag) = rest.split_at(rest.len() - 16);
    Ok(format!(
        "{RSA_JWE}.{}.{}.{}.{}",
        extra::b64_url_encode(&wrapped)?,
        extra::b64_url_encode(nonce)?,
        extra::b64_url_encode(ciphertext)?,
        extra::b64_url_encode(tag)?
    ))
}

pub(super) fn decrypt_rsa(key: &[u8], token: &str) -> Result<Zeroizing<Vec<u8>>> {
    let [header, wrapped, iv, ciphertext, tag] = segments::<5>(token)?;
    if header != RSA_JWE {
        return Err("unsupported JWE protected header".into());
    }
    let wrapped = extra::b64_url_decode(wrapped)?;
    let iv = extra::b64_url_decode(iv)?;
    let ciphertext = extra::b64_url_decode(ciphertext)?;
    let tag = extra::b64_url_decode(tag)?;
    if !matches!(wrapped.len(), 256 | 384 | 512) || iv.len() != 12 || tag.len() != 16 {
        return Err("invalid JWE field length".into());
    }
    let cek = rsa_ops::decrypt(key, &wrapped).map_err(|_| "JWE authentication failed")?;
    if cek.len() != 32 {
        return Err("JWE authentication failed".into());
    }
    let mut sealed = Vec::with_capacity(iv.len() + ciphertext.len() + tag.len());
    sealed.extend_from_slice(&iv);
    sealed.extend_from_slice(&ciphertext);
    sealed.extend_from_slice(&tag);
    symmetric::open(symmetric::Cipher::Aes256, &cek, &sealed, header.as_bytes())
        .map_err(|_| "JWE authentication failed".into())
}

// Time is explicit and trusted by the caller: no host clock, network or filesystem
// access. Authenticate the original compact token before examining claims.
pub(super) fn verify_claims(
    profile: Jws,
    key: &[u8],
    token: &str,
    issuer: &str,
    audience: &str,
    now: i64,
) -> Result<String> {
    if issuer.is_empty() || audience.is_empty() || now < 0 {
        return Err("invalid JWT policy".into());
    }
    let raw = verify(profile, key, token)?;
    check_claims(&raw, issuer, audience, now)?;
    Ok(raw)
}

fn numeric_date(p: &mut extra::Json<'_>) -> Result<i64> {
    let start = p.p;
    p.number()?;
    let raw = std::str::from_utf8(&p.s[start..p.p]).map_err(|_| "invalid NumericDate")?;
    let n: i64 = raw.parse().map_err(|_| "integer NumericDate required")?;
    if n < 0 {
        return Err("negative NumericDate".into());
    }
    Ok(n)
}

fn audience_matches(p: &mut extra::Json<'_>, expected: &str) -> Result<bool> {
    if !p.take(b'[') {
        return Ok(p.string()? == expected);
    }
    p.ws();
    if p.take(b']') {
        return Ok(false);
    }
    let mut matched = false;
    loop {
        p.ws();
        matched |= p.string()? == expected;
        p.ws();
        if p.take(b']') {
            return Ok(matched);
        }
        p.expect(b',')?;
    }
}

fn check_claims(raw: &str, issuer: &str, audience: &str, now: i64) -> Result<()> {
    // verify() already rejected duplicate members (including escaped names) and
    // bounded the complete JSON document. Reuse that parser, not a second dialect.
    let mut p = extra::parser(raw);
    p.ws();
    p.expect(b'{')?;
    p.ws();
    let (mut iss, mut aud, mut exp) = (false, false, false);
    if !p.take(b'}') {
        loop {
            p.ws();
            let name = p.string()?;
            p.ws();
            p.expect(b':')?;
            p.ws();
            match name.as_str() {
                "iss" => iss = p.string()? == issuer,
                "aud" => aud = audience_matches(&mut p, audience)?,
                "exp" => exp = now < numeric_date(&mut p)?,
                "nbf" => {
                    if now < numeric_date(&mut p)? {
                        return Err("JWT not yet valid".into());
                    }
                }
                "iat" => {
                    if now < numeric_date(&mut p)? {
                        return Err("JWT issued in the future".into());
                    }
                }
                _ => p.value()?,
            }
            p.ws();
            if p.take(b'}') {
                break;
            }
            p.expect(b',')?;
        }
    }
    if !iss || !aud || !exp {
        return Err("JWT issuer, audience or expiration check failed".into());
    }
    Ok(())
}
