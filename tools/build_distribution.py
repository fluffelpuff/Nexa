#!/usr/bin/env python3
"""Build Nexa artifacts from a source checkout, including the optional library catalog."""

import argparse
import os
import shutil
import struct
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / 'target'

# Bit positions match nexa::foreign::BuildFeatures in the payload header.
FOREIGN_FEATURES = ('scriptrun-python', 'scriptrun-nodejs', 'scriptrun-php', 'vmrun-java')


def foreign_selection(features: tuple[str, ...] | list[str]) -> tuple[str, ...]:
    unknown = set(features) - set(FOREIGN_FEATURES)
    if unknown:
        raise ValueError(f"unknown foreign build features: {', '.join(sorted(unknown))}")
    return tuple(name for name in FOREIGN_FEATURES if name in features)


def foreign_mask(features: tuple[str, ...]) -> int:
    return sum(1 << i for i, name in enumerate(FOREIGN_FEATURES) if name in features)


def foreign_args(features: tuple[str, ...]) -> list[str]:
    return ['--features', ','.join(features)] if features else []

# OS/ABI-specific VM templates; same identifiers as src/standalone.rs.
ELF_TARGETS = (
    ('linux-x86_64', 'x86_64-unknown-linux-gnu', 1, 62),
    ('linux-arm64', 'aarch64-unknown-linux-gnu', 2, 183),
    ('android-x86_64', 'x86_64-linux-android', 3, 62),
    ('android-arm64', 'aarch64-linux-android', 4, 183),
    ('freebsd-x86_64', 'x86_64-unknown-freebsd', 5, 62),
    ('freebsd-arm64', 'aarch64-unknown-freebsd', 6, 183),
    ('netbsd-x86_64', 'x86_64-unknown-netbsd', 7, 62),
    ('netbsd-arm64', 'aarch64-unknown-netbsd', 8, 183),
)


PE_TARGETS = (
    ('windows-x86_64', 'x86_64-pc-windows-msvc', 9, 0x8664),
    ('windows-arm64', 'aarch64-pc-windows-msvc', 10, 0xaa64),
)


def validate_pe_template(path: Path, target: int, machine: int, fingerprint: bytes, mask: int = 0) -> None:
    """Check unsigned PE32+ marker sections and space for the new section header."""
    data = path.read_bytes()
    def fail() -> None:
        raise ValueError(f'{path}: invalid or stale PE payload template')
    def u16(p: int) -> int:
        return struct.unpack_from('<H', data, p)[0]
    def u32(p: int) -> int:
        return struct.unpack_from('<I', data, p)[0]
    def align(value: int, alignment: int) -> int:
        return (value + alignment - 1) & ~(alignment - 1)
    if len(data) < 64 or data[:2] != b'MZ':
        fail()
    pe = u32(60)
    if pe < 64 or pe + 24 > len(data) or data[pe:pe+4] != b'PE\0\0' or u16(pe+4) != machine:
        fail()
    count, opt_len, flags = u16(pe+6), u16(pe+20), u16(pe+22)
    opt = pe+24
    table = opt+opt_len
    end = table+40*count
    if not 0 < count < 96 or flags & 2 == 0 or flags & 0x2000 or opt_len < 112 or end+40 > len(data) or u16(opt) != 0x20b:
        fail()
    sa, fa, image, headers = (u32(opt+p) for p in (32,36,56,60))
    if not 512 <= fa <= 65536 or fa & (fa-1) or sa < max(fa,4096) or sa & (sa-1) or not end+40 <= headers <= len(data) or headers % fa or any(data[end:end+40]):
        fail()
    dirs = u32(opt+108)
    if dirs > (opt_len-112)//8 or (dirs > 4 and (u32(opt+144) or u32(opt+148))):
        fail()
    found = {}
    ranges = []
    previous = align(headers,sa)
    for i in range(count):
        p = table+40*i
        name = data[p:p+8].rstrip(b'\0')
        size, va, raw_size, raw = struct.unpack_from('<IIII',data,p+8)
        if va != previous or max(size,raw_size) == 0 or raw+raw_size > len(data):
            fail()
        previous = align(va+max(size,raw_size),sa)
        if raw_size:
            if raw < headers or raw % fa or raw_size % fa or any(raw < e and s < raw+raw_size for s,e in ranges):
                fail()
            ranges.append((raw,raw+raw_size))
        if name == b'.nxmark':
            fail()
        if name in (b'.nxhdr', b'.nxpay'):
            if name in found or not 0 < size <= raw_size or u32(p+36) & 0xe0000040 != 0x40000040:
                fail()
            found[name] = data[raw:raw+size]
    expected = b'NXPAY001' + struct.pack('<IIQ',1 | (mask << 8),target,0) + bytes(32) + fingerprint
    if previous != image or len(fingerprint) != 64 or found != {b'.nxhdr': expected, b'.nxpay': b'\0'}:
        fail()


def build_pe_templates(common: list[str], env: dict[str, str], features: tuple[str, ...] = ()) -> Path:
    resources = TARGET / 'payload-templates-pe'
    resources.mkdir(parents=True, exist_ok=True)
    fingerprint = (ROOT / 'ABI-FINGERPRINT').read_bytes().strip()
    for name, triple, target, machine in PE_TARGETS:
        build_dir = TARGET / 'payload-build'
        run(common + ['-p', 'nexa-vm', '--bin', 'nxvm', '--features', 'payload-cli',
                      '--target', triple, '--target-dir', str(build_dir)] + foreign_args(features), env)
        binary = build_dir / triple / 'release' / 'nxvm.exe'
        validate_pe_template(binary,target,machine,fingerprint,foreign_mask(features))
        shutil.copyfile(binary,resources / name)
    return resources


def validate_elf_template(path: Path, target: int, machine: int, fingerprint: bytes, mask: int = 0) -> None:
    """Reject wrong or stale VM templates before they are embedded into the compiler."""
    data = path.read_bytes()
    def fail() -> None:
        raise ValueError(f'{path}: invalid or stale ELF payload template')
    if len(data) < 64 or data[:7] != b'\x7fELF\x02\x01\x01':
        fail()
    fields = struct.unpack_from('<HHIQQQIHHHHHH', data, 16)
    kind, arch, version, _, _, offset, _, size, _, _, entsize, count, names = fields
    if kind not in (2, 3) or arch != machine or version != 1 or size != 64 or entsize != 64 or not 0 < names < count:
        fail()
    def section(index: int) -> tuple:
        return struct.unpack_from('<IIQQQQIIQQ', data, offset + index * 64)
    def content(entry: tuple) -> bytes:
        start, length = entry[4:6]
        if start + length > len(data):
            fail()
        return data[start:start+length]
    if offset + count * 64 > len(data):
        fail()
    strings = section(names)
    if strings[1] != 3:
        fail()
    names_data = content(strings)
    found = {}
    for index in range(1, count):
        entry = section(index)
        end = names_data.find(b'\0', entry[0])
        if end < 0:
            fail()
        name = names_data[entry[0]:end]
        if name in (b'.nxhdr', b'.nxpay'):
            if entry[1] != 1 or name in found:
                fail()
            found[name] = content(entry)
    expected = b'NXPAY001' + struct.pack('<IIQ', 1 | (mask << 8), target, 0) + bytes(32) + fingerprint
    if len(fingerprint) != 64 or found != {b'.nxhdr': expected, b'.nxpay': b'\0'}:
        fail()


def build_elf_templates(common: list[str], env: dict[str, str], features: tuple[str, ...] = ()) -> Path:
    """Cross-build all eight ELF VM resources before compiling the standalone compiler."""
    resources = TARGET / 'payload-templates'
    resources.mkdir(parents=True, exist_ok=True)
    fingerprint = (ROOT / 'ABI-FINGERPRINT').read_bytes().strip()
    for name, triple, target, machine in ELF_TARGETS:
        build_dir = TARGET / 'payload-build'
        run(common + ['-p', 'nexa-vm', '--bin', 'nxvm', '--features', 'payload-cli',
                      '--target', triple, '--target-dir', str(build_dir)] + foreign_args(features), env)
        binary = build_dir / triple / 'release' / 'nxvm'
        validate_elf_template(binary, target, machine, fingerprint, foreign_mask(features))
        shutil.copyfile(binary, resources / name)
    return resources



MACHO_TARGETS = (
    ('macos-x86_64', 'x86_64-apple-darwin', 11, 7),
    ('macos-arm64', 'aarch64-apple-darwin', 12, 12),
)


def validate_macho_template(path: Path, target: int, machine: int, fingerprint: bytes, mask: int = 0) -> None:
    """Require unsigned thin Mach-O64 templates with header padding and final __DATA."""
    data = path.read_bytes()
    def fail() -> None:
        raise ValueError(f'{path}: invalid or stale Mach-O payload template')
    def u32(p: int) -> int:
        return struct.unpack_from('<I', data, p)[0]
    def u64(p: int) -> int:
        return struct.unpack_from('<Q', data, p)[0]
    if len(data) < 32 or u32(0) != 0xfeedfacf or u32(4) != (0x01000000 | machine) or u32(12) != 2 or machine not in (7,12):
        fail()
    end = 32 + u32(20)
    count = u32(16)
    if end > len(data) or count > (end-32)//8:
        fail()
    p = 32
    first = len(data)
    segments = []
    found = {}
    offsets = []
    for _ in range(count):
        if p+8 > end:
            fail()
        cmd, size = struct.unpack_from('<II',data,p)
        if size < 8 or size % 8 or p+size > end or cmd == 0x1d:
            fail()
        fields = {2: (24,(8,16)), 0xb: (80,(32,40,48,56,64,72)),
                  0x22: (48,(8,16,24,32,40)), 0x80000022: (48,(8,16,24,32,40))}
        link_data = (0x1e,0x26,0x29,0x2b,0x2e,0x80000033,0x80000034,0x36,0x37,0x38)
        other = (0xc,0xd,0xe,0xf,0x10,0x12,0x13,0x14,0x15,0x80000018,0x1b,0x8000001c,
                 0x8000001f,0x20,0x80000023,0x24,0x25,0x27,0x80000028,0x2a,0x2d,0x2f,0x30,0x32)
        if cmd in fields or cmd in link_data:
            minimum, positions = fields.get(cmd,(16,(8,)))
            if size < minimum:
                fail()
            offsets.extend(u32(p+f) for f in positions)
        elif cmd != 0x19 and cmd not in other:
            fail()
        if cmd == 0x19:
            if size < 72 or size != 72+80*u32(p+64):
                fail()
            name = data[p+8:p+24].rstrip(b'\0')
            vm, vm_size, off, file_size = struct.unpack_from('<QQQQ',data,p+24)
            if off+file_size > len(data) or file_size > vm_size or vm+vm_size >= 2**64 or name in [v[0] for v in segments]:
                fail()
            if any((file_size and fs and off < fo+fs and fo < off+file_size) or
                   (vm_size and vs and vm < va+vs and va < vm+vm_size)
                   for _,va,vs,fo,fs in segments):
                fail()
            segments.append((name,vm,vm_size,off,file_size))
            if off and file_size:
                first = min(first,off)
            for s in range(p+72,p+size,80):
                section = data[s:s+16].rstrip(b'\0')
                address,length = struct.unpack_from('<QQ',data,s+32)
                start = u32(s+48)
                kind = u32(s+64)&0xff
                if data[s+16:s+32].rstrip(b'\0') != name or address < vm or address+length > vm+vm_size or u32(s+60):
                    fail()
                if kind not in (1,0xc,0x12):
                    if start < max(off,end) or start+length > off+file_size or address-vm != start-off:
                        fail()
                    if length:
                        first = min(first,start)
                if name == b'__DATA' and section in (b'__nxhdr',b'__nxpay',b'__nxmark'):
                    if kind or u32(s+56) or section in found or section == b'__nxmark':
                        fail()
                    found[section] = data[start:start+length]
        p += size
    if p != end or first-end < 96 or any(data[end:end+96]) or len(segments) < 3 or b'__TEXT' not in [v[0] for v in segments] or [v[0] for v in segments[-2:]] != [b'__DATA',b'__LINKEDIT']:
        fail()
    _, vm, vm_size, off, file_size = segments[-2]
    _, link_vm, _, link_off, link_size = segments[-1]
    page = 16384 if machine == 12 else 4096
    _, _, _, text_off, text_size = next(v for v in segments if v[0] == b'__TEXT')
    if any(n%page for n in (vm,off,link_vm,link_off)) or text_off or text_size < first or any(o and not link_off <= o <= len(data) for o in offsets):
        fail()
    expected = b'NXPAY001' + struct.pack('<IIQ',1 | (mask << 8),target,0) + bytes(32) + fingerprint
    if off+file_size != link_off or vm+vm_size != link_vm or link_off+link_size != len(data) or len(fingerprint) != 64 or found != {b'__nxhdr': expected, b'__nxpay': b'\0'}:
        fail()


def build_macho_templates(common: list[str], env: dict[str, str], features: tuple[str, ...] = ()) -> Path:
    resources = TARGET / 'payload-templates-macho'
    resources.mkdir(parents=True, exist_ok=True)
    fingerprint = (ROOT / 'ABI-FINGERPRINT').read_bytes().strip()
    for name, triple, target, machine in MACHO_TARGETS:
        build_dir = TARGET / 'payload-build'
        # Only the payload executable needs header padding and an unsigned image.
        run([common[0], 'rustc', *common[2:], '-p', 'nexa-vm', '--bin', 'nxvm', '--features', 'payload-cli',
             '--target', triple, '--target-dir', str(build_dir), *foreign_args(features), '--',
             '-C', 'link-arg=-Wl,-headerpad,0x100', '-C', 'link-arg=-Wl,-no_adhoc_codesign'], env)
        binary = build_dir / triple / 'release' / 'nxvm'
        validate_macho_template(binary,target,machine,fingerprint,foreign_mask(features))
        shutil.copyfile(binary,resources / name)
    return resources


def build_all_templates(common: list[str], env: dict[str, str], features: tuple[str, ...] = ()) -> Path:
    resources = TARGET / 'payload-templates-all'
    resources.mkdir(parents=True, exist_ok=True)
    for builder, targets in ((build_elf_templates, ELF_TARGETS), (build_pe_templates, PE_TARGETS), (build_macho_templates, MACHO_TARGETS)):
        directory = builder(common,env,features)
        for name, _, _, _ in targets:
            shutil.copyfile(directory / name,resources / name)
    return resources

def run(args: list[str], env: dict[str, str]) -> None:
    """Run a checked build subprocess in the repository root.

    args contains the executable and arguments; env is its environment. Returns None
    on success. Propagates missing executable or nonzero exit errors.
    """
    subprocess.run(args, cwd=ROOT, env=env, check=True)


def compress_wasm(wasm: Path, env: dict[str, str]) -> None:
    """Produce gzip and Brotli HTTP variants of the unchanged WASM artifact."""
    run(['node', '-e', r"""
const fs = require('node:fs');
const zlib = require('node:zlib');
const path = process.argv[1];
const raw = fs.readFileSync(path);
const gzip = zlib.gzipSync(raw, {level: 9});
const brotli = zlib.brotliCompressSync(raw, {params: {
    [zlib.constants.BROTLI_PARAM_QUALITY]: 11,
    [zlib.constants.BROTLI_PARAM_SIZE_HINT]: raw.length,
}});
if (!zlib.gunzipSync(gzip).equals(raw) || !zlib.brotliDecompressSync(brotli).equals(raw)) {
    throw new Error('WASM compression round-trip mismatch');
}
fs.writeFileSync(path + '.gz', gzip);
fs.writeFileSync(path + '.br', brotli);
console.log(`WASM bytes: ${raw.length}; gzip: ${gzip.length}; Brotli: ${brotli.length}`);
""", str(wasm)], env)


def prepare_cargo(env: dict[str, str]) -> None:
    """Populate the Cargo cache for exactly the versions in Cargo.lock.

    The lockfile is never changed: a release must contain the dependency versions
    that were checked. A lockfile that no longer matches Cargo.toml stops the build.
    """
    run(['cargo', '--version'], env)
    run(['rustc', '--version'], env)
    try:
        run(['cargo', 'fetch', '--locked', '--offline'], env)
    except subprocess.CalledProcessError:
        print('Downloading the dependencies named in Cargo.lock...', flush=True)
        run(['cargo', 'fetch', '--locked'], env)


def build(mode: str, features: tuple[str, ...] = ()) -> None:
    """Build native, wasm, or both artifacts with one shared library catalog.

    mode selects the distribution target. Generates files under target and refreshes
    the source fingerprint; raises on any failed bootstrap, validation or build.
    """
    features = foreign_selection(features)
    if mode == 'wasm' and features:
        raise ValueError('foreign build features are not supported for WebAssembly')
    env = os.environ.copy()
    env.pop('NEXA_BUNDLE_RS', None)
    env.pop('NEXA_PAYLOAD_TEMPLATES', None)
    env.pop('NEXA_PAYLOAD_FORMAT', None)
    env.pop('CARGO_BUILD_TARGET', None)
    env['NEXA_PYTHON'] = sys.executable
    if mode in ('wasm', 'all') and shutil.which('node', path=env.get('PATH')) is None:
        raise OSError('Node.js required to generate gzip and Brotli WASM artifacts')
    prepare_cargo(env)
    # Cargo.lock is part of the fingerprint, so resolve it before hashing.
    run([sys.executable, 'tools/sync_abi.py', '--write'], env)
    common = ['cargo', 'build', '--locked', '--offline', '--release']
    # Bootstrap is built for the host, never for the WebAssembly target.
    run(common + ['-p', 'nexa-compiler', '--bin', 'nexac', '--target-dir', str(TARGET / 'bootstrap')], env)
    cli = TARGET / 'bootstrap' / 'release' / ('nexac.exe' if os.name == 'nt' else 'nexac')
    run([sys.executable, 'tools/bundle.py', '--root', 'stdlib', '--cli', str(cli),
         '--output', str(TARGET / 'embedded'), '--fingerprint', 'ABI-FINGERPRINT'], env)
    env['NEXA_BUNDLE_RS'] = str(TARGET / 'embedded' / 'bundle.rs')
    final = common + ['--target-dir', str(TARGET)]
    if mode == 'standalone-elf':
        env['NEXA_PAYLOAD_TEMPLATES'] = str(build_elf_templates(common, env, features))
    if mode == 'standalone-pe':
        env['NEXA_PAYLOAD_TEMPLATES'] = str(build_pe_templates(common, env, features))
        env['NEXA_PAYLOAD_FORMAT'] = 'pe'
    if mode == 'standalone-macho':
        env['NEXA_PAYLOAD_TEMPLATES'] = str(build_macho_templates(common, env, features))
        env['NEXA_PAYLOAD_FORMAT'] = 'macho'
    if mode == 'standalone-all':
        env['NEXA_PAYLOAD_TEMPLATES'] = str(build_all_templates(common, env, features))
        env['NEXA_PAYLOAD_FORMAT'] = 'all'
    if mode in ('native', 'all', 'standalone-elf', 'standalone-pe', 'standalone-macho', 'standalone-all'):
        run(final + ['-p', 'nexa-compiler', '--bin', 'nexac'] + foreign_args(features), env)
        run(final + ['-p', 'nexa-vm', '--bin', 'nxvm', '--bin', 'nxldd'] + foreign_args(features), env)
    if mode in ('wasm', 'all'):
        run(['rustup', 'target', 'add', 'wasm32-unknown-unknown'], env)
        run(final + ['-p', 'nexa-wasm', '--lib', '--target', 'wasm32-unknown-unknown'], env)
        compress_wasm(TARGET / 'wasm32-unknown-unknown' / 'release' / 'nexavm.wasm', env)


def main() -> None:
    """Parse the requested target and execute its build; fail on subprocess errors."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=['native', 'wasm', 'all', 'standalone-elf', 'standalone-pe', 'standalone-macho', 'standalone-all'])
    parser.add_argument('--enable-feature', action='append', choices=FOREIGN_FEATURES, default=[], help='rejected: VMScript is not part of Beta 2')
    args = parser.parse_args()
    if args.enable_feature:
        parser.error('VMScript (ScriptRun/VMRun) is not part of Nexa 1.0.0 Beta 2')
    try:
        build(args.mode, tuple(args.enable_feature))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'Nexa build failed: {error}\n')


if __name__ == '__main__':
    main()
