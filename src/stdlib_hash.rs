//! Hash adapters over RustCrypto; no guest-controlled algorithm selection.
use crate::Result;
use sha2::{Digest, Sha256};
#[cfg(feature = "backend-hash")]
use sha3::digest::{ExtendableOutput, Update, XofReader};

pub(super) fn sha256(raw: &[u8]) -> [u8; 32] {
    Sha256::digest(raw).into()
}

#[cfg(feature = "backend-hash")]
pub(super) fn shake(raw: &[u8], length: i64, wide: bool) -> Result<Vec<u8>> {
    if !(0..=crate::data::MAX_COLLECTION as i64).contains(&length) {
        return Err("hash output limit".into());
    }
    let mut out = vec![0; length as usize];
    if wide {
        let mut h = sha3::Shake256::default();
        h.update(raw);
        h.finalize_xof().read(&mut out);
    } else {
        let mut h = sha3::Shake128::default();
        h.update(raw);
        h.finalize_xof().read(&mut out);
    }
    Ok(out)
}
