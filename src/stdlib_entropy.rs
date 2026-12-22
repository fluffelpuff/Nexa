//! Trusted entropy for native execution and the import-free WASM host ABI.
use crate::Result;
use rand_chacha::ChaCha20Rng;
use rand_core::{RngCore, SeedableRng};
use zeroize::Zeroizing;

// A fresh pool is supplied by the trusted host for each ABI execution command.
// The host material keys a domain-separated seed derivation stream for the command.
// Missing entropy fails closed; the material is cleared when the command ends.
#[cfg(target_arch = "wasm32")]
mod host {
    use crate::Result;
    use std::cell::RefCell;
    use zeroize::{Zeroize, Zeroizing};

    const WORDS: usize = 64;
    struct Pool {
        bytes: Zeroizing<[u8; WORDS * 4]>,
        written: usize,
        used: u64,
    }
    impl Pool {
        fn new() -> Self {
            Self {
                bytes: Zeroizing::new([0; WORDS * 4]),
                written: 0,
                used: 0,
            }
        }
        fn clear(&mut self) {
            self.bytes.zeroize();
            self.written = 0;
            self.used = 0;
        }
    }
    thread_local! { static POOL: RefCell<Pool> = RefCell::new(Pool::new()); }

    pub fn clear() {
        POOL.with(|p| p.borrow_mut().clear());
    }
    pub fn word(index: u32, word: u32) -> bool {
        POOL.with(|p| {
            let mut p = p.borrow_mut();
            if index == 0 {
                p.clear();
            }
            let i = index as usize;
            if i != p.written || i >= WORDS || p.used != 0 {
                p.clear();
                return false;
            }
            p.bytes[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
            p.written += 1;
            true
        })
    }
    pub fn seed() -> Result<Zeroizing<[u8; 32]>> {
        POOL.with(|p| {
            let mut p = p.borrow_mut();
            use hmac::{Hmac, Mac};
            use sha2::Sha256;
            if p.written != WORDS {
                return Err("trusted entropy unavailable".into());
            }
            let next = p.used.checked_add(1).ok_or("entropy counter exhausted")?;
            let mut mac = Hmac::<Sha256>::new_from_slice(&p.bytes[..])
                .map_err(|_| "trusted entropy initialization failed")?;
            mac.update(b"Nexa WASM RNG seed v1");
            mac.update(&p.used.to_le_bytes());
            let mut digest = mac.finalize().into_bytes();
            let mut out = Zeroizing::new([0u8; 32]);
            out.copy_from_slice(&digest);
            digest.as_mut_slice().zeroize();
            p.used = next;
            Ok(out)
        })
    }
}

/// Host-only WASM ABI entry points; no guest standard function can seed this pool.
#[cfg(target_arch = "wasm32")]
pub use host::{clear, word};
#[cfg(not(target_arch = "wasm32"))]
pub fn clear() {}
#[cfg(not(target_arch = "wasm32"))]
pub fn word(_index: u32, _word: u32) -> bool {
    false
}

pub(crate) fn rng() -> Result<ChaCha20Rng> {
    #[cfg(target_arch = "wasm32")]
    let seed = host::seed()?;
    #[cfg(not(target_arch = "wasm32"))]
    let seed = {
        let mut seed = Zeroizing::new([0u8; 32]);
        getrandom::getrandom(&mut seed[..]).map_err(|_| "trusted entropy unavailable")?;
        seed
    };
    Ok(ChaCha20Rng::from_seed(*seed))
}

pub(crate) fn random<const N: usize>() -> Result<Zeroizing<[u8; N]>> {
    let mut out = Zeroizing::new([0; N]);
    rng()?.fill_bytes(&mut out[..]);
    Ok(out)
}

pub(crate) fn bytes(length: i64) -> Result<Zeroizing<Vec<u8>>> {
    let length = crate::limits::length(length)?;
    if length == 0 {
        return Err("random byte length must be positive".into());
    }
    let mut out = Zeroizing::new(crate::limits::zeros(length)?);
    rng()?.fill_bytes(&mut out);
    Ok(out)
}
