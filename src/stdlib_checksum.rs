//! Non-cryptographic checksums. These detect corruption, not malicious tampering.

pub(super) fn crc32(raw: &[u8], castagnoli: bool) -> u32 {
    // Reflected IEEE and Castagnoli polynomials, with all-one initialization and final XOR.
    let polynomial = if castagnoli { 0x82f63b78 } else { 0xedb88320 };
    let mut crc = u32::MAX;
    for &byte in raw {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 != 0 { polynomial } else { 0 };
        }
    }
    !crc
}

pub(super) fn adler32(raw: &[u8]) -> u32 {
    const MODULUS: u32 = 65_521;
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in raw {
        a = (a + u32::from(byte)) % MODULUS;
        b = (b + a) % MODULUS;
    }
    (b << 16) | a
}
