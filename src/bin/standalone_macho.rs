//! Thin little-endian Mach-O64 payload images. Preserve all original section addresses.
use nexa::{
    standalone::{self, HEADER_SIZE},
    Result,
};
use std::ops::Range;

const SEGMENT: u32 = 0x19;
const SIGNATURE: u32 = 0x1d;
const SECTION: usize = 80;
fn u32_at(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes(b[p..p + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], p: usize) -> u64 {
    u64::from_le_bytes(b[p..p + 8].try_into().unwrap())
}
fn put32(b: &mut [u8], p: usize, v: u32) {
    b[p..p + 4].copy_from_slice(&v.to_le_bytes());
}
fn put64(b: &mut [u8], p: usize, v: u64) {
    b[p..p + 8].copy_from_slice(&v.to_le_bytes());
}
fn name(b: &[u8], p: usize) -> &[u8] {
    let n = &b[p..p + 16];
    &n[..n.iter().position(|&x| x == 0).unwrap_or(16)]
}
fn bounds(b: &[u8], start: u64, size: u64) -> Result<Range<usize>> {
    let s = usize::try_from(start).map_err(|_| "Mach-O offset overflow")?;
    let n = usize::try_from(size).map_err(|_| "Mach-O size overflow")?;
    let e = s.checked_add(n).ok_or("Mach-O range overflow")?;
    if e > b.len() {
        return Err("truncated Mach-O".into());
    }
    Ok(s..e)
}
fn align(n: u64, a: u64) -> Result<u64> {
    n.checked_add(a - 1)
        .map(|v| v & !(a - 1))
        .ok_or_else(|| "Mach-O alignment overflow".into())
}
fn as32(n: u64) -> Result<u32> {
    u32::try_from(n).map_err(|_| "Mach-O exceeds 32-bit file offset range".into())
}
struct Image {
    commands: Vec<(usize, u32, usize)>,
    end: usize,
    first: usize,
    data: usize,
    link: usize,
    text: usize,
    header: Range<usize>,
    payload: Range<usize>,
    marker: usize,
    populated: bool,
}
fn image(b: &[u8], machine: u16) -> Result<Image> {
    if b.len() < 32
        || u32_at(b, 0) != 0xfeedfacf
        || u32_at(b, 4) != (0x01000000 | u32::from(machine))
        || u32_at(b, 12) != 2
        || !matches!(machine, 7 | 12)
    {
        return Err("expected matching thin Mach-O64 executable".into());
    }
    let end = bounds(b, 32, u64::from(u32_at(b, 20)))?.end;
    let count = u32_at(b, 16) as usize;
    if count > (end - 32) / 8 {
        return Err("invalid Mach-O command count".into());
    }
    let mut commands = Vec::new();
    let (mut data, mut link, mut text) = (None, None, None);
    let (mut header, mut payload) = (None, None);
    let (mut marker, mut populated) = (0, false);
    let mut first = b.len();
    let mut p = 32;
    let mut last_segment = None;
    let mut segment_ranges: Vec<(Range<usize>, Range<u64>)> = Vec::new();
    for _ in 0..count {
        if end - p < 8 {
            return Err("truncated Mach-O command".into());
        }
        let cmd = u32_at(b, p);
        let len = u32_at(b, p + 4) as usize;
        if len < 8 || len % 8 != 0 || len > end - p {
            return Err("invalid Mach-O command size".into());
        }
        commands.push((p, cmd, len));
        if cmd == SEGMENT {
            if len < 72
                || (len - 72) % SECTION != 0
                || u32_at(b, p + 64) as usize != (len - 72) / SECTION
            {
                return Err("invalid Mach-O segment command".into());
            }
            let segment = name(b, p + 8);
            let file = bounds(b, u64_at(b, p + 40), u64_at(b, p + 48))?;
            let vm = u64_at(b, p + 24);
            let vm_end = vm
                .checked_add(u64_at(b, p + 32))
                .ok_or("Mach-O VM overflow")?;
            if file.len() as u64 > u64_at(b, p + 32) {
                return Err("Mach-O segment exceeds VM size".into());
            }
            let mapped = vm..vm_end;
            if segment_ranges.iter().any(|(f, v)| {
                (!file.is_empty() && !f.is_empty() && file.start < f.end && f.start < file.end)
                    || (!mapped.is_empty()
                        && !v.is_empty()
                        && mapped.start < v.end
                        && v.start < mapped.end)
            }) {
                return Err("overlapping Mach-O segments".into());
            }
            segment_ranges.push((file.clone(), mapped));
            if !file.is_empty() && file.start != 0 {
                first = first.min(file.start);
            }
            if segment == b"__DATA" && data.replace(p).is_some() {
                return Err("duplicate __DATA".into());
            }
            if segment == b"__TEXT" && text.replace(p).is_some() {
                return Err("duplicate __TEXT".into());
            }
            if segment == b"__LINKEDIT" {
                if link.replace(p).is_some() || last_segment != data || data.is_none() || len != 72
                {
                    return Err("expected __DATA immediately before __LINKEDIT".into());
                }
            } else if link.is_some() {
                return Err("segment after __LINKEDIT".into());
            }
            last_segment = Some(p);
            for s in (p + 72..p + len).step_by(SECTION) {
                let size = u64_at(b, s + 40);
                let addr = u64_at(b, s + 32);
                if name(b, s + 16) != segment
                    || addr < vm
                    || addr.checked_add(size).ok_or("Mach-O section overflow")? > vm_end
                {
                    return Err("invalid Mach-O section address".into());
                }
                if u32_at(b, s + 60) != 0 {
                    return Err("Mach-O section relocations are unsupported".into());
                }
                let flags = u32_at(b, s + 64);
                let zero = matches!(flags & 0xff, 1 | 0xc | 0x12);
                let section = if zero {
                    None
                } else {
                    let r = bounds(b, u64::from(u32_at(b, s + 48)), size)?;
                    if r.start < file.start
                        || r.end > file.end
                        || r.start < end
                        || addr - vm != (r.start - file.start) as u64
                    {
                        return Err("invalid Mach-O section bounds".into());
                    }
                    if !r.is_empty() {
                        first = first.min(r.start);
                    }
                    Some(r)
                };
                if segment == b"__DATA" {
                    let n = name(b, s);
                    if matches!(n, b"__nxhdr" | b"__nxpay" | b"__nxmark") {
                        if flags & 0xff != 0 || u32_at(b, s + 56) != 0 || u32_at(b, s + 60) != 0 {
                            return Err("invalid Nexa Mach-O section".into());
                        }
                        let r = section.ok_or("unbacked Nexa Mach-O section")?;
                        if n == b"__nxhdr" {
                            if header.replace(r).is_some() {
                                return Err("duplicate Mach-O header".into());
                            }
                        } else if n == b"__nxpay" {
                            if payload.replace(r).is_some() {
                                return Err("duplicate Mach-O payload".into());
                            }
                            marker = s;
                        } else {
                            if populated || r.len() != 1 || b[r.start] != 0 {
                                return Err("invalid Mach-O marker".into());
                            }
                            populated = true;
                        }
                    }
                }
            }
        }
        p += len;
    }
    let header = header.ok_or("missing __DATA,__nxhdr")?;
    let payload = payload.ok_or("missing __DATA,__nxpay")?;
    if p != end
        || first < end
        || header.len() != HEADER_SIZE
        || payload.is_empty()
        || (header.start < payload.end && payload.start < header.end)
    {
        return Err("invalid Mach-O payload layout".into());
    }
    Ok(Image {
        commands,
        end,
        first,
        data: data.ok_or("missing __DATA")?,
        link: link.ok_or("missing __LINKEDIT")?,
        text: text.ok_or("missing __TEXT")?,
        header,
        payload,
        marker,
        populated,
    })
}

// Only the linkedit offsets change; reject unfamiliar commands rather than guessing.
fn offsets(cmd: u32, len: usize) -> Result<&'static [usize]> {
    let (minimum, fields): (usize, &[usize]) = match cmd {
        0x2 => (24, &[8, 16]),                           // LC_SYMTAB
        0xb => (80, &[32, 40, 48, 56, 64, 72]),          // LC_DYSYMTAB
        0x22 | 0x80000022 => (48, &[8, 16, 24, 32, 40]), // LC_DYLD_INFO[_ONLY]
        0x1e | 0x26 | 0x29 | 0x2b | 0x2e | 0x80000033 | 0x80000034 | 0x36 | 0x37 | 0x38 => {
            (16, &[8])
        }
        SEGMENT => (72, &[]),
        0xc | 0xd | 0xe | 0xf | 0x10 | 0x12 | 0x13 | 0x14 | 0x15 | 0x80000018 | 0x1b
        | 0x8000001c | 0x8000001f | 0x20 | 0x80000023 | 0x24 | 0x25 | 0x27 | 0x80000028 | 0x2a
        | 0x2d | 0x2f | 0x30 | 0x32 => (8, &[]),
        _ => return Err(format!("unsupported Mach-O template command {cmd:#x}")),
    };
    if len < minimum {
        return Err("truncated Mach-O linkedit command".into());
    }
    Ok(fields)
}
fn template_image(b: &[u8], target: u32, machine: u16) -> Result<Image> {
    let i = image(b, machine)?;
    let page = if machine == 12 { 16384 } else { 4096 };
    let data_end = u64_at(b, i.data + 40)
        .checked_add(u64_at(b, i.data + 48))
        .ok_or("Mach-O data overflow")?;
    let link_start = u64_at(b, i.link + 40);
    let link_end = link_start
        .checked_add(u64_at(b, i.link + 48))
        .ok_or("Mach-O linkedit overflow")?;
    if i.populated
        || b[i.payload.clone()] != [0]
        || i.first - i.end < SECTION + 16
        || b[i.end..i.end + SECTION + 16].iter().any(|&v| v != 0)
        || data_end != link_start
        || link_end != b.len() as u64
        || u64_at(b, i.data + 40) % page != 0
        || link_start % page != 0
        || u64_at(b, i.data + 24) % page != 0
        || u64_at(b, i.link + 24) % page != 0
        || u64_at(b, i.text + 40) != 0
        || u64_at(b, i.text + 48) < i.first as u64
        || u64_at(b, i.data + 24).checked_add(u64_at(b, i.data + 32))
            != Some(u64_at(b, i.link + 24))
    {
        return Err("invalid, signed, or already populated Mach-O template".into());
    }
    for &(p, cmd, len) in &i.commands {
        for &f in offsets(cmd, len)? {
            let old = u64::from(u32_at(b, p + f));
            if old != 0 && !(link_start..=link_end).contains(&old) {
                return Err("Mach-O linkedit offset outside segment".into());
            }
        }
    }
    standalone::template_features(&b[i.header.clone()], target)?;
    Ok(i)
}

#[cfg(feature = "compiler-cli")]
pub fn template_features(
    b: &[u8],
    target: u32,
    machine: u16,
) -> Result<nexa::foreign::BuildFeatures> {
    let i = template_image(b, target, machine)?;
    standalone::template_features(&b[i.header], target)
}

#[cfg(feature = "compiler-cli")]
pub fn patch(b: &[u8], target: u32, machine: u16, payload: &[u8]) -> Result<Vec<u8>> {
    let i = template_image(b, target, machine)?;
    let build = standalone::template_features(&b[i.header.clone()], target)?;
    let header = standalone::populated_header_for(target, payload, build)?;
    let page = if machine == 12 { 16384 } else { 4096 };
    let data_file = u64_at(b, i.data + 40);
    let data_vm = u64_at(b, i.data + 24);
    let old_link = u64_at(b, i.link + 40);
    let start = data_file
        .checked_add(u64_at(b, i.data + 32))
        .ok_or("Mach-O payload offset overflow")?;
    let payload_end = start
        .checked_add(payload.len() as u64)
        .ok_or("Mach-O payload size overflow")?;
    let new_link = align(payload_end, page)?;
    let delta = new_link
        .checked_sub(old_link)
        .ok_or("Mach-O linkedit relocation underflow")?;
    let data_size = new_link - data_file;
    let link_size = u64_at(b, i.link + 48);
    let sig_start = align(
        new_link
            .checked_add(link_size)
            .ok_or("Mach-O linkedit size overflow")?,
        16,
    )?;
    let sig_len = standalone::macho_signature_size(as32(sig_start)?)?;
    let final_end = sig_start
        .checked_add(u64::from(sig_len))
        .ok_or("Mach-O signature overflow")?;
    as32(final_end)?;
    let mut out = b[..old_link as usize].to_vec();
    out.try_reserve(final_end as usize - out.len())
        .map_err(|_| "Mach-O payload allocation failed")?;
    out.resize(new_link as usize, 0);
    out[start as usize..payload_end as usize].copy_from_slice(payload);
    out.extend_from_slice(&b[old_link as usize..]);
    out.resize(sig_start as usize, 0);
    out[i.header.clone()].copy_from_slice(&header);
    // Preserve the original section ordinal and address of the live Rust marker.
    out[i.marker..i.marker + 16].fill(0);
    out[i.marker..i.marker + 8].copy_from_slice(b"__nxmark");
    let data_cmd_size = u32_at(b, i.data + 4) as usize;
    let insert = i.data + data_cmd_size;
    put32(&mut out, i.data + 4, (data_cmd_size + SECTION) as u32);
    put32(&mut out, i.data + 64, u32_at(b, i.data + 64) + 1);
    put64(&mut out, i.data + 32, data_size);
    put64(&mut out, i.data + 48, data_size);
    for &(p, cmd, len) in &i.commands {
        for &f in offsets(cmd, len)? {
            let old = u32_at(b, p + f);
            if old != 0 {
                put32(&mut out, p + f, as32(u64::from(old) + delta)?);
            }
        }
    }
    put64(
        &mut out,
        i.link + 24,
        data_vm.checked_add(data_size).ok_or("Mach-O VM overflow")?,
    );
    put64(&mut out, i.link + 40, new_link);
    put64(&mut out, i.link + 48, final_end - new_link);
    put64(&mut out, i.link + 32, align(final_end - new_link, page)?);
    out.copy_within(insert..i.end, insert + SECTION);
    out[insert..insert + SECTION].fill(0);
    out[insert..insert + 7].copy_from_slice(b"__nxpay");
    out[insert + 16..insert + 22].copy_from_slice(b"__DATA");
    put64(
        &mut out,
        insert + 32,
        data_vm
            .checked_add(start - data_file)
            .ok_or("Mach-O payload address overflow")?,
    );
    put64(&mut out, insert + 40, payload.len() as u64);
    put32(&mut out, insert + 48, as32(start)?);
    let sig = i.end + SECTION;
    put32(&mut out, sig, SIGNATURE);
    put32(&mut out, sig + 4, 16);
    put32(&mut out, sig + 8, as32(sig_start)?);
    put32(&mut out, sig + 12, sig_len);
    put32(&mut out, 16, u32_at(b, 16) + 1);
    put32(&mut out, 20, u32_at(b, 20) + SECTION as u32 + 16);
    let signature =
        standalone::macho_signature(&out, u64_at(b, i.text + 40), u64_at(b, i.text + 48))?;
    out.extend_from_slice(&signature);
    let result = image(&out, machine)?;
    standalone::validate_header(&out[result.header], target, &out[result.payload])?;
    Ok(out)
}

// Only the payload VM and the tests read templates back.
#[cfg_attr(not(feature = "payload-cli"), allow(dead_code))]
pub fn read(b: &[u8], target: u32, machine: u16) -> Result<(Vec<u8>, standalone::Libraries)> {
    let i = image(b, machine)?;
    standalone::validate_header(&b[i.header], target, &b[i.payload.clone()])?;
    standalone::unpack(&b[i.payload])
}

#[cfg(all(feature = "payload-cli", target_os = "macos"))]
mod native {
    use super::*;
    const TARGET: u32 = if cfg!(target_arch = "aarch64") {
        12
    } else {
        11
    };
    const MACHINE: u16 = if cfg!(target_arch = "aarch64") { 12 } else { 7 };
    #[used]
    #[link_section = "__DATA,__nxhdr"]
    static HEADER: [u8; HEADER_SIZE] =
        standalone::empty_header_for(TARGET, nexa::foreign_build_features!());
    #[used]
    #[link_section = "__DATA,__nxpay"]
    static PAYLOAD: [u8; 1] = [0];
    pub fn load(path: &std::path::Path) -> Result<(Vec<u8>, standalone::Libraries)> {
        std::hint::black_box(&HEADER);
        std::hint::black_box(&PAYLOAD);
        if !cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
            return Err("unsupported payload VM target".into());
        }
        let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        read(&b, TARGET, MACHINE)
    }
}
#[cfg(all(feature = "payload-cli", target_os = "macos"))]
pub use native::load;

#[cfg(all(test, feature = "compiler-cli"))]
mod tests {
    use super::*;
    fn fixture(target: u32, machine: u16) -> Vec<u8> {
        let page = if machine == 12 { 16384usize } else { 4096 };
        let base = 0x100000000u64;
        let mut b = vec![0; 2 * page + 32];
        put32(&mut b, 0, 0xfeedfacf);
        put32(&mut b, 4, 0x01000000 | u32::from(machine));
        put32(&mut b, 12, 2);
        put32(&mut b, 16, 4);
        let mut p = 32;
        for (n, vm, vs, off, fs, count) in [
            (b"__TEXT".as_slice(), base, page, 0, page, 1u32),
            (
                b"__DATA".as_slice(),
                base + page as u64,
                2 * page,
                page,
                page,
                3,
            ),
            (
                b"__LINKEDIT".as_slice(),
                base + 3 * page as u64,
                page,
                2 * page,
                32,
                0,
            ),
        ] {
            put32(&mut b, p, SEGMENT);
            put32(&mut b, p + 4, 72 + 80 * count);
            b[p + 8..p + 8 + n.len()].copy_from_slice(n);
            for (f, v) in [(24, vm), (32, vs as u64), (40, off as u64), (48, fs as u64)] {
                put64(&mut b, p + f, v);
            }
            put32(
                &mut b,
                p + 56,
                if n == b"__TEXT" {
                    5
                } else if n == b"__DATA" {
                    3
                } else {
                    1
                },
            );
            put32(
                &mut b,
                p + 60,
                if n == b"__TEXT" {
                    5
                } else if n == b"__DATA" {
                    3
                } else {
                    1
                },
            );
            put32(&mut b, p + 64, count);
            let entries: Vec<(&[u8], usize, usize, u32)> = if n == b"__TEXT" {
                vec![(b"__text", 1024, 16, 0)]
            } else if n == b"__DATA" {
                vec![
                    (b"__nxhdr", 0, 120, 0),
                    (b"__nxpay", 120, 1, 0),
                    (b"__bss", page, page, 1),
                ]
            } else {
                vec![]
            };
            for (index, (section, relative, size, flags)) in entries.into_iter().enumerate() {
                let s = p + 72 + index * 80;
                b[s..s + section.len()].copy_from_slice(section);
                b[s + 16..s + 16 + n.len()].copy_from_slice(n);
                put64(&mut b, s + 32, vm + relative as u64);
                put64(&mut b, s + 40, size as u64);
                put32(
                    &mut b,
                    s + 48,
                    if flags == 1 {
                        0
                    } else {
                        (off + relative) as u32
                    },
                );
                put32(&mut b, s + 64, flags);
            }
            p += 72 + 80 * count as usize;
        }
        put32(&mut b, p, 0x2);
        put32(&mut b, p + 4, 24);
        put32(&mut b, p + 8, (2 * page) as u32);
        put32(&mut b, p + 12, 1);
        put32(&mut b, p + 16, (2 * page + 16) as u32);
        put32(&mut b, p + 20, 16);
        put32(&mut b, 20, (p + 24 - 32) as u32);
        b[page..page + 120].copy_from_slice(&standalone::empty_header(target));
        b
    }
    #[test]
    fn patch_both_machines_preserves_addresses_relocates_linkedit_and_signs() {
        for (target, machine) in [(11, 7), (12, 12)] {
            let original = fixture(target, machine);
            let before = image(&original, machine).unwrap();
            let payload = vec![0x42; 70000];
            let out = patch(&original, target, machine, &payload).unwrap();
            let after = image(&out, machine).unwrap();
            assert!(after.populated);
            assert_eq!(before.header, after.header);
            assert_eq!(
                u64_at(&original, before.data + 24),
                u64_at(&out, after.data + 24)
            );
            assert_eq!(&out[after.payload.clone()], &payload);
            let (sym, _, _) = after.commands.iter().find(|c| c.1 == 2).unwrap();
            assert_eq!(
                u64::from(u32_at(&out, *sym + 8)),
                u64_at(&out, after.link + 40)
            );
            let (sig, _, _) = after.commands.iter().find(|c| c.1 == SIGNATURE).unwrap();
            let off = u32_at(&out, *sig + 8) as usize;
            let size = u32_at(&out, *sig + 12) as usize;
            assert_eq!(off + size, out.len());
            assert_eq!(
                &out[off..],
                standalone::macho_signature(&out[..off], 0, u64_at(&out, after.text + 48))
                    .unwrap()
                    .as_slice()
            );
            assert!(patch(&out, target, machine, &payload).is_err());
        }
    }
    #[test]
    fn invalid_or_signed_templates_are_rejected() {
        let mut b = fixture(11, 7);
        assert!(patch(&b, 12, 7, b"x").is_err());
        assert!(patch(&b, 11, 12, b"x").is_err());
        assert!(patch(&b[..100], 11, 7, b"x").is_err());
        let i = image(&b, 7).unwrap();
        b[i.end] = 1;
        assert!(patch(&b, 11, 7, b"x").is_err());
    }
}
