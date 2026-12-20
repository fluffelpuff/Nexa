//! ELF64 little-endian standalone template patching; program headers stay intact.
use nexa::{
    standalone::{self, HEADER_SIZE},
    Result,
};
use std::ops::Range;

struct Sections {
    header: Range<usize>,
    payload: Range<usize>,
    payload_entry: usize,
}

fn range(bytes: &[u8], start: u64, size: u64) -> Result<Range<usize>> {
    let start = usize::try_from(start).map_err(|_| "ELF offset overflow")?;
    let size = usize::try_from(size).map_err(|_| "ELF size overflow")?;
    let end = start.checked_add(size).ok_or("ELF range overflow")?;
    if end > bytes.len() {
        return Err("truncated ELF".into());
    }
    Ok(start..end)
}
fn u16_at(b: &[u8], p: usize) -> u16 {
    u16::from_le_bytes(b[p..p + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes(b[p..p + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], p: usize) -> u64 {
    u64::from_le_bytes(b[p..p + 8].try_into().unwrap())
}

fn sections(bytes: &[u8], machine: u16) -> Result<Sections> {
    if bytes.len() < 64
        || &bytes[..7] != b"\x7fELF\x02\x01\x01"
        || !matches!(u16_at(bytes, 16), 2 | 3)
        || u16_at(bytes, 18) != machine
        || u32_at(bytes, 20) != 1
        || u16_at(bytes, 52) != 64
        || u16_at(bytes, 58) != 64
    {
        return Err("expected matching ELF64 executable".into());
    }
    let count = u16_at(bytes, 60) as usize;
    let names = u16_at(bytes, 62) as usize;
    if count == 0 || names == 0 || names >= count {
        return Err("unsupported ELF section table".into());
    }
    let table = range(bytes, u64_at(bytes, 40), (count * 64) as u64)?;
    let entry = |index: usize| &bytes[table.start + index * 64..table.start + (index + 1) * 64];
    let strings = entry(names);
    if u32_at(strings, 4) != 3 {
        return Err("invalid ELF section names".into());
    }
    let strings = range(bytes, u64_at(strings, 24), u64_at(strings, 32))?;
    let mut header = None;
    let mut payload = None;
    let mut payload_entry = 0;
    for i in 1..count {
        let sh = entry(i);
        let name = bytes[strings.clone()]
            .get(u32_at(sh, 0) as usize..)
            .ok_or("invalid ELF section name")?;
        let name = &name[..name
            .iter()
            .position(|&b| b == 0)
            .ok_or("unterminated ELF section name")?];
        let slot = match name {
            b".nxhdr" => &mut header,
            b".nxpay" => {
                payload_entry = table.start + i * 64;
                &mut payload
            }
            _ => continue,
        };
        if u32_at(sh, 4) != 1 || slot.is_some() {
            return Err("invalid or duplicate standalone ELF section".into());
        }
        *slot = Some(range(bytes, u64_at(sh, 24), u64_at(sh, 32))?);
    }
    let header = header.ok_or("missing .nxhdr")?;
    let payload = payload.ok_or("missing .nxpay")?;
    let overlaps = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
    if header.len() != HEADER_SIZE
        || payload.is_empty()
        || header.start < 64
        || payload.start < 64
        || overlaps(&header, &payload)
        || overlaps(&header, &table)
        || overlaps(&payload, &table)
        || overlaps(&header, &strings)
        || overlaps(&payload, &strings)
    {
        return Err("invalid standalone ELF section bounds".into());
    }
    Ok(Sections {
        header,
        payload,
        payload_entry,
    })
}

pub fn validate_template(bytes: &[u8], target: u32, machine: u16) -> Result<()> {
    let s = sections(bytes, machine)?;
    standalone::template_features(&bytes[s.header], target)?;
    if bytes[s.payload] != [0] {
        return Err("wrong or already populated standalone template".into());
    }
    Ok(())
}

pub fn patch(template: &[u8], target: u32, machine: u16, payload: &[u8]) -> Result<Vec<u8>> {
    validate_template(template, target, machine)?;
    let s = sections(template, machine)?;
    let mut out = template.to_vec();
    let build = standalone::template_features(&template[s.header.clone()], target)?;
    out[s.header].copy_from_slice(&standalone::populated_header_for(target, payload, build)?);
    // Runtime reads this file-backed section, not virtual memory. Keep the
    // original load segments and all other sections at their existing offsets.
    let p = s.payload_entry;
    out[p + 8..p + 24].fill(0); // sh_flags, sh_addr: non-allocated section
    out[p + 24..p + 32].copy_from_slice(&(template.len() as u64).to_le_bytes());
    out[p + 32..p + 40].copy_from_slice(&(payload.len() as u64).to_le_bytes());
    out[p + 48..p + 56].copy_from_slice(&1u64.to_le_bytes()); // sh_addralign
    out.extend_from_slice(payload);
    standalone::validate_header(&out[sections(&out, machine)?.header], target, payload)?;
    Ok(out)
}

// Only the payload VM and the tests read templates back.
#[cfg_attr(not(feature = "payload-cli"), allow(dead_code))]
pub fn read(bytes: &[u8], target: u32, machine: u16) -> Result<(Vec<u8>, standalone::Libraries)> {
    let s = sections(bytes, machine)?;
    standalone::validate_header(&bytes[s.header], target, &bytes[s.payload.clone()])?;
    standalone::unpack(&bytes[s.payload])
}

// The payload build is separate from the ordinary nxvm. Both markers are kept
// in the native executable; only the header is read from the original location.
#[cfg(all(
    feature = "payload-cli",
    not(any(target_os = "windows", target_os = "macos"))
))]
mod native {
    use super::*;
    const OS: u32 = if cfg!(target_os = "linux") {
        1
    } else if cfg!(target_os = "android") {
        3
    } else if cfg!(target_os = "freebsd") {
        5
    } else if cfg!(target_os = "netbsd") {
        7
    } else {
        0
    };
    const TARGET: u32 = OS + if cfg!(target_arch = "aarch64") { 1 } else { 0 };
    const MACHINE: u16 = if cfg!(target_arch = "aarch64") {
        183
    } else {
        62
    };
    #[used]
    #[link_section = ".nxhdr"]
    static HEADER: [u8; HEADER_SIZE] =
        standalone::empty_header_for(TARGET, nexa::foreign_build_features!());
    #[used]
    #[link_section = ".nxpay"]
    static PAYLOAD: [u8; 1] = [0];
    pub fn load(path: &std::path::Path) -> Result<(Vec<u8>, standalone::Libraries)> {
        // Force both marker sections to survive link-time garbage collection.
        std::hint::black_box(&HEADER);
        std::hint::black_box(&PAYLOAD);
        if OS == 0 || !cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
            return Err("unsupported payload VM target".into());
        }
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        read(&bytes, TARGET, MACHINE)
    }
}
#[cfg(all(
    feature = "payload-cli",
    not(any(target_os = "windows", target_os = "macos"))
))]
pub use native::load;

#[cfg(feature = "compiler-cli")]
include!(concat!(env!("OUT_DIR"), "/payload_templates.rs"));

#[cfg(feature = "compiler-cli")]
pub fn compile(target: &str, root: &[u8], libraries: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let (_, id, machine) = standalone::TARGETS
        .iter()
        .find(|(name, _, _)| *name == target)
        .ok_or("unsupported standalone target")?;
    let template = PAYLOAD_TEMPLATES
        .iter()
        .find(|(name, _)| *name == target)
        .map(|(_, b)| *b)
        .ok_or("standalone target template not included in this compiler")?;
    let build = if target.starts_with("windows-") {
        super::standalone_pe::template_features(template, *id, *machine)?
    } else if target.starts_with("macos-") {
        super::standalone_macho::template_features(template, *id, *machine)?
    } else {
        validate_template(template, *id, *machine)?;
        standalone::template_features(&template[sections(template, *machine)?.header], *id)?
    };
    let payload = standalone::pack_for_build(root, libraries, build)?;
    if target.starts_with("windows-") {
        return super::standalone_pe::patch(template, *id, *machine, &payload);
    }
    if target.starts_with("macos-") {
        return super::standalone_macho::patch(template, *id, *machine, &payload);
    }
    patch(template, *id, *machine, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Vec<u8> {
        let mut b = vec![0u8; 512];
        b[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        b[16..18].copy_from_slice(&3u16.to_le_bytes());
        b[18..20].copy_from_slice(&62u16.to_le_bytes());
        b[20..24].copy_from_slice(&1u32.to_le_bytes());
        b[40..48].copy_from_slice(&64u64.to_le_bytes());
        b[52..54].copy_from_slice(&64u16.to_le_bytes());
        b[58..60].copy_from_slice(&64u16.to_le_bytes());
        b[60..62].copy_from_slice(&4u16.to_le_bytes());
        b[62..64].copy_from_slice(&1u16.to_le_bytes());
        let names = b"\0.shstrtab\0.nxhdr\0.nxpay\0";
        for (i, name, kind, start, size) in [
            (1usize, 1u32, 3u32, 320u64, names.len() as u64),
            (2, 11, 1, 352, HEADER_SIZE as u64),
            (3, 18, 1, 480, 1),
        ] {
            let p = 64 + i * 64;
            b[p..p + 4].copy_from_slice(&name.to_le_bytes());
            b[p + 4..p + 8].copy_from_slice(&kind.to_le_bytes());
            b[p + 24..p + 32].copy_from_slice(&start.to_le_bytes());
            b[p + 32..p + 40].copy_from_slice(&size.to_le_bytes());
        }
        b[320..320 + names.len()].copy_from_slice(names);
        b[352..352 + HEADER_SIZE].copy_from_slice(&standalone::empty_header(1));
        b
    }
    #[test]
    fn patch_grows_only_payload_and_updates_header() {
        let template = fixture();
        let payload = vec![42; 1000];
        let out = patch(&template, 1, 62, &payload).unwrap();
        assert_eq!(out.len(), template.len() + payload.len());
        let s = sections(&out, 62).unwrap();
        assert_eq!(&out[s.payload], &payload);
        assert_eq!(&out[..64], &template[..64]);
        assert!(validate_template(&out, 1, 62).is_err());
    }
    #[test]
    fn patch_keeps_selected_template_features() {
        let mut template = fixture();
        let build = nexa::foreign::BuildFeatures::new(true, false, false, true);
        template[352..352 + HEADER_SIZE].copy_from_slice(&standalone::empty_header_for(1, build));
        let out = patch(&template, 1, 62, &[42]).unwrap();
        let header = sections(&out, 62).unwrap().header;
        assert_eq!(out[header.start + 9], build.bits());
    }
    #[test]
    fn wrong_target_or_missing_section_is_rejected() {
        let mut template = fixture();
        assert!(validate_template(&template, 2, 62).is_err());
        assert!(validate_template(&template, 1, 183).is_err());
        template[320 + 18] = b'x';
        assert!(validate_template(&template, 1, 62).is_err());
        assert!(validate_template(&template[..63], 1, 62).is_err());
    }
}
