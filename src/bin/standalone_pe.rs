//! PE32+ standalone templates. Preserve all existing mapped addresses.
use nexa::{
    standalone::{self, HEADER_SIZE},
    Result,
};
use std::ops::Range;

const HEADER_NAME: &[u8; 8] = b".nxhdr\0\0";
const PAYLOAD_NAME: &[u8; 8] = b".nxpay\0\0";
const MARKER_NAME: &[u8; 8] = b".nxmark\0";
const DATA: u32 = 0x4000_0040; // read-only initialized data

struct Section {
    entry: usize,
    raw: Range<usize>,
    size: u32,
}
struct Image {
    coff: usize,
    opt: usize,
    count: u16,
    table_end: usize,
    headers: usize,
    file_align: u32,
    section_align: u32,
    image_size: u32,
    signed: bool,
    header: Section,
    payload: Section,
    marker: bool,
}
fn u16_at(b: &[u8], p: usize) -> u16 {
    u16::from_le_bytes(b[p..p + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes(b[p..p + 4].try_into().unwrap())
}
fn put32(b: &mut [u8], p: usize, value: u32) {
    b[p..p + 4].copy_from_slice(&value.to_le_bytes());
}
fn align(value: u32, alignment: u32) -> Result<u32> {
    value
        .checked_add(alignment - 1)
        .map(|v| v & !(alignment - 1))
        .ok_or_else(|| "PE alignment overflow".into())
}
fn checked_end(start: usize, len: usize, limit: usize) -> Result<usize> {
    start
        .checked_add(len)
        .filter(|&end| end <= limit)
        .ok_or_else(|| "truncated or overflowing PE range".into())
}

fn image(b: &[u8], machine: u16) -> Result<Image> {
    if b.len() < 64 || &b[..2] != b"MZ" {
        return Err("expected PE executable".into());
    }
    let pe = u32_at(b, 60) as usize;
    let opt = checked_end(pe, 24, b.len())?;
    if pe < 64 || &b[pe..pe + 4] != b"PE\0\0" || u16_at(b, pe + 4) != machine {
        return Err("wrong PE signature or machine".into());
    }
    let coff = pe + 4;
    let count = u16_at(b, coff + 2);
    let flags = u16_at(b, coff + 18);
    let opt_len = u16_at(b, coff + 16) as usize;
    let table = checked_end(opt, opt_len, b.len())?;
    if count == 0
        || count > 96
        || flags & 2 == 0
        || flags & 0x2000 != 0
        || opt_len < 112
        || u16_at(b, opt) != 0x20b
    {
        return Err("expected PE32+ executable image".into());
    }
    let table_end = checked_end(table, count as usize * 40, b.len())?;
    let section_align = u32_at(b, opt + 32);
    let file_align = u32_at(b, opt + 36);
    let image_size = u32_at(b, opt + 56);
    let headers = u32_at(b, opt + 60) as usize;
    if !file_align.is_power_of_two()
        || !(512..=65536).contains(&file_align)
        || !section_align.is_power_of_two()
        || section_align < 4096
        || section_align < file_align
        || headers < table_end
        || headers > b.len()
        || headers % file_align as usize != 0
    {
        return Err("invalid PE alignment or headers".into());
    }
    let directories = u32_at(b, opt + 108) as usize;
    if directories > (opt_len - 112) / 8 {
        return Err("invalid PE data directories".into());
    }
    let signed = directories > 4 && (u32_at(b, opt + 144) != 0 || u32_at(b, opt + 148) != 0);
    let mut previous_end = align(headers as u32, section_align)?;
    let mut raws: Vec<Range<usize>> = Vec::new();
    let mut header = None;
    let mut payload = None;
    let mut marker = false;
    for i in 0..count as usize {
        let entry = table + i * 40;
        let size = u32_at(b, entry + 8);
        let va = u32_at(b, entry + 12);
        let raw_size = u32_at(b, entry + 16);
        let raw_start = u32_at(b, entry + 20) as usize;
        if va != previous_end || size.max(raw_size) == 0 {
            return Err("invalid PE section virtual range".into());
        }
        previous_end = align(
            va.checked_add(size.max(raw_size))
                .ok_or("PE section RVA overflow")?,
            section_align,
        )?;
        let raw_end = checked_end(raw_start, raw_size as usize, b.len())?;
        let raw = raw_start..raw_end;
        if raw_size != 0 {
            if raw_start < headers
                || raw_start % file_align as usize != 0
                || raw_size % file_align != 0
                || raws.iter().any(|r| r.start < raw.end && raw.start < r.end)
            {
                return Err("invalid PE raw section range".into());
            }
            raws.push(raw.clone());
        }
        let name = &b[entry..entry + 8];
        if name == MARKER_NAME {
            if marker {
                return Err("duplicate PE marker".into());
            }
            marker = true;
        }
        let slot = if name == HEADER_NAME {
            &mut header
        } else if name == PAYLOAD_NAME {
            &mut payload
        } else {
            continue;
        };
        let characteristics = u32_at(b, entry + 36);
        if slot.is_some() || size == 0 || size > raw_size || characteristics & 0xe000_0040 != DATA {
            return Err("invalid or duplicate standalone PE section".into());
        }
        *slot = Some(Section { entry, raw, size });
    }
    if previous_end != image_size {
        return Err("invalid PE image size".into());
    }
    let header = header.ok_or("missing .nxhdr")?;
    let payload = payload.ok_or("missing .nxpay")?;
    if header.size as usize != HEADER_SIZE {
        return Err("invalid PE standalone header size".into());
    }
    Ok(Image {
        coff,
        opt,
        count,
        table_end,
        headers,
        file_align,
        section_align,
        image_size,
        signed,
        header,
        payload,
        marker,
    })
}

fn content<'a>(b: &'a [u8], s: &Section) -> &'a [u8] {
    &b[s.raw.start..s.raw.start + s.size as usize]
}
fn template_image(b: &[u8], target: u32, machine: u16) -> Result<Image> {
    let i = image(b, machine)?;
    if i.signed
        || i.marker
        || i.count == 96
        || i.headers - i.table_end < 40
        || b[i.table_end..i.table_end + 40].iter().any(|&v| v != 0)
        || content(b, &i.payload) != [0]
    {
        return Err("wrong, signed, populated or unpatchable PE template".into());
    }
    standalone::template_features(content(b, &i.header), target)?;
    Ok(i)
}

#[cfg(feature = "compiler-cli")]
pub fn template_features(
    b: &[u8],
    target: u32,
    machine: u16,
) -> Result<nexa::foreign::BuildFeatures> {
    let i = template_image(b, target, machine)?;
    standalone::template_features(content(b, &i.header), target)
}

#[cfg(feature = "compiler-cli")]
pub fn patch(template: &[u8], target: u32, machine: u16, payload: &[u8]) -> Result<Vec<u8>> {
    let i = template_image(template, target, machine)?;
    let build = standalone::template_features(content(template, &i.header), target)?;
    let header = standalone::populated_header_for(target, payload, build)?;
    let len = u32::try_from(payload.len()).map_err(|_| "PE payload exceeds 32-bit section size")?;
    let raw_size = align(len, i.file_align)?;
    let offset = align(
        u32::try_from(template.len()).map_err(|_| "PE template too large")?,
        i.file_align,
    )?;
    let file_end = offset
        .checked_add(raw_size)
        .ok_or("PE file size overflow")?;
    let image_end = align(
        i.image_size
            .checked_add(raw_size.max(len))
            .ok_or("PE image size overflow")?,
        i.section_align,
    )?;
    let initialized = u32_at(template, i.opt + 8)
        .checked_add(raw_size)
        .ok_or("PE initialized data size overflow")?;
    let mut out = template.to_vec();
    out.try_reserve(file_end as usize - out.len())
        .map_err(|_| "PE payload allocation failed")?;
    out.resize(file_end as usize, 0);
    out[i.header.raw.start..i.header.raw.start + HEADER_SIZE].copy_from_slice(&header);
    // Keep the original marker mapped at its existing address. Append a new
    // read-only section at the end of both the file and the virtual image.
    out[i.payload.entry..i.payload.entry + 8].copy_from_slice(MARKER_NAME);
    let p = i.table_end;
    out[p..p + 8].copy_from_slice(PAYLOAD_NAME);
    for (field, value) in [
        (8, len),
        (12, i.image_size),
        (16, raw_size),
        (20, offset),
        (36, DATA),
    ] {
        put32(&mut out, p + field, value);
    }
    out[i.coff + 2..i.coff + 4].copy_from_slice(&(i.count + 1).to_le_bytes());
    put32(&mut out, i.opt + 8, initialized);
    put32(&mut out, i.opt + 56, image_end);
    put32(&mut out, i.opt + 64, 0); // old checksum is no longer valid; ordinary EXE permits zero
    out[offset as usize..offset as usize + payload.len()].copy_from_slice(payload);
    let result = image(&out, machine)?;
    standalone::validate_header(
        content(&out, &result.header),
        target,
        content(&out, &result.payload),
    )?;
    Ok(out)
}

// Only the payload VM and the tests read templates back.
#[cfg_attr(not(feature = "payload-cli"), allow(dead_code))]
pub fn read(bytes: &[u8], target: u32, machine: u16) -> Result<(Vec<u8>, standalone::Libraries)> {
    let i = image(bytes, machine)?;
    let payload = content(bytes, &i.payload);
    standalone::validate_header(content(bytes, &i.header), target, payload)?;
    standalone::unpack(payload)
}

#[cfg(all(feature = "payload-cli", target_os = "windows"))]
mod native {
    use super::*;
    const TARGET: u32 = if cfg!(target_arch = "aarch64") { 10 } else { 9 };
    const MACHINE: u16 = if cfg!(target_arch = "aarch64") {
        0xaa64
    } else {
        0x8664
    };
    #[used]
    #[link_section = ".nxhdr"]
    static HEADER: [u8; HEADER_SIZE] =
        standalone::empty_header_for(TARGET, nexa::foreign_build_features!());
    #[used]
    #[link_section = ".nxpay"]
    static PAYLOAD: [u8; 1] = [0];
    pub fn load(path: &std::path::Path) -> Result<(Vec<u8>, standalone::Libraries)> {
        std::hint::black_box(&HEADER);
        std::hint::black_box(&PAYLOAD);
        if !cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
            return Err("unsupported payload VM target".into());
        }
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        read(&bytes, TARGET, MACHINE)
    }
}
#[cfg(all(feature = "payload-cli", target_os = "windows"))]
pub use native::load;

#[cfg(all(test, feature = "compiler-cli"))]
mod tests {
    use super::*;
    fn fixture(target: u32, machine: u16) -> Vec<u8> {
        let mut b = vec![0; 1536];
        b[..2].copy_from_slice(b"MZ");
        put32(&mut b, 60, 64);
        b[64..68].copy_from_slice(b"PE\0\0");
        b[68..70].copy_from_slice(&machine.to_le_bytes());
        b[70..72].copy_from_slice(&2u16.to_le_bytes());
        b[84..86].copy_from_slice(&112u16.to_le_bytes());
        b[86..88].copy_from_slice(&2u16.to_le_bytes());
        b[88..90].copy_from_slice(&0x20bu16.to_le_bytes());
        for (field, value) in [(8, 1024), (32, 4096), (36, 512), (56, 12288), (60, 512)] {
            put32(&mut b, 88 + field, value);
        }
        for (p, name, size, va, raw) in [
            (200, HEADER_NAME, 120, 4096, 512),
            (240, PAYLOAD_NAME, 1, 8192, 1024),
        ] {
            b[p..p + 8].copy_from_slice(name);
            for (f, v) in [(8, size), (12, va), (16, 512), (20, raw), (36, DATA)] {
                put32(&mut b, p + f, v);
            }
        }
        b[512..632].copy_from_slice(&standalone::empty_header(target));
        b
    }
    #[test]
    fn patch_both_machines_preserves_addresses_and_aligns_payload() {
        for (target, machine) in [(9, 0x8664), (10, 0xaa64)] {
            let b = fixture(target, machine);
            let payload = vec![42; 9000];
            let out = patch(&b, target, machine, &payload).unwrap();
            let i = image(&out, machine).unwrap();
            assert_eq!(i.count, 3);
            assert!(i.marker);
            assert_eq!(u32_at(&out, 252), 8192);
            assert_eq!(u32_at(&out, i.payload.entry + 12), 12288);
            assert_eq!(i.image_size, 24576);
            assert_eq!(content(&out, &i.payload), payload);
            assert_eq!(&out[1024..1536], &b[1024..1536]);
            assert!(patch(&out, target, machine, &payload).is_err());
        }
    }
    #[test]
    fn invalid_template_is_rejected() {
        let mut b = fixture(9, 0x8664);
        assert!(patch(&b, 10, 0x8664, b"x").is_err());
        assert!(patch(&b, 9, 0xaa64, b"x").is_err());
        assert!(patch(&b[..1200], 9, 0x8664, b"x").is_err());
        b[280] = 1;
        assert!(patch(&b, 9, 0x8664, b"x").is_err());
    }
}
