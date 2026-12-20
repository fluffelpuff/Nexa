#!/usr/bin/env python3
"""Write the licence texts of all third-party code that is linked into Nexa programs.

The crates are taken from Cargo.lock for the chosen target. The result covers nexac,
nxvm, nxldd, standalone executables, the C library and nexavm.wasm. The Rust standard
library is not part of it: its notices ship with the toolchain.
"""
from __future__ import annotations

import argparse
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
WASM_TARGET = 'wasm32-unknown-unknown'
PROGRAMS = (('nexa-compiler', 'nexac', False), ('nexa-vm', 'nxvm, nxldd', False),
            ('nexa-capi', 'C library', False), ('nexa-wasm', 'nexavm.wasm', True))
LICENCE_NAME = re.compile(r'(?i)^(licen[cs]e|copying|copyright|notice|unlicense)')

# C sources that a crate compiles in and that carry their own licence, as
# (crate that must be linked, crate that holds the text, path inside that crate).
BUNDLED = (
    ('openssl-sys', 'openssl-src', 'openssl/LICENSE.txt'),
    ('libssh2-sys', 'libssh2-sys', 'libssh2/COPYING'),
    ('libz-sys', 'libz-sys', 'src/zlib/LICENSE'),
    ('ring', 'ring', 'third_party/fiat/LICENSE'),
)


def read_text(path: pathlib.Path) -> str:
    """Return the file as UTF-8 text with Unix line ends and no surrounding blank lines."""
    return path.read_text(encoding='utf-8', errors='replace').replace('\r\n', '\n').strip('\n')


def crate_texts(crate: dict, apache: str) -> list[tuple[str, str]]:
    """Return (file name, text) pairs for one crate.

    crate holds name, version, license, authors, repository and directory. A crate
    without a licence file gets the Apache-2.0 text if its licence offers it, or a
    pointer to CC0-1.0. Raises ValueError for any other crate without a text.
    """
    files = sorted(path for path in pathlib.Path(crate['directory']).iterdir()
                   if path.is_file() and LICENCE_NAME.match(path.name))
    if files:
        return [(path.name, read_text(path)) for path in files]
    licence = crate['license'] or ''
    origin = (f"The package {crate['name']} {crate['version']} ships no licence file.\n"
              f"Authors: {', '.join(crate['authors']) or 'not stated'}\n"
              f"Source: {crate['repository'] or 'not stated'}\n")
    if 'Apache-2.0' in licence:
        return [('Apache-2.0', f'{origin}It is used under the Apache License 2.0:\n\n{apache}')]
    if licence == 'CC0-1.0':
        return [('CC0-1.0', f'{origin}It is dedicated to the public domain under CC0 1.0:\n'
                            'https://creativecommons.org/publicdomain/zero/1.0/legalcode')]
    raise ValueError(f"no licence text for {crate['name']} {crate['version']} ({licence or 'no licence stated'})")


def render(crates: list[dict], extra: list[tuple[str, str]], apache: str) -> str:
    """Return the notice file for the crates and the extra (label, text) pairs.

    Each crate also holds programs, the names of the programs that link it. Identical
    texts appear once, with everything they apply to.
    """
    texts: dict[str, list[str]] = {}
    lines = ['THIRD-PARTY LICENCES', '',
             'Nexa programs contain the following third-party code.', '']
    for crate in sorted(crates, key=lambda item: (item['name'], item['version'])):
        lines.append(f"  {crate['name']} {crate['version']}  [{crate['license'] or 'see text'}]  "
                     f"in: {', '.join(crate['programs'])}")
        for file_name, text in crate_texts(crate, apache):
            texts.setdefault(text, []).append(f"{crate['name']} {crate['version']} ({file_name})")
    for label, text in extra:
        lines.append(f'  {label}')
        texts.setdefault(text, []).append(label)
    for text, owners in sorted(texts.items(), key=lambda item: item[1][0]):
        lines += ['', '=' * 78, *owners, '-' * 78, '', text]
    return '\n'.join(lines) + '\n'


def cargo(*args: str) -> str:
    """Run a locked, offline cargo query in the repository and return its output."""
    done = subprocess.run(['cargo', *args, '--locked', '--offline'], cwd=ROOT,
                          capture_output=True, text=True)
    if done.returncode:
        raise ValueError(f'cargo {args[0]} failed (run `cargo fetch` first):\n{done.stderr.strip()}')
    return done.stdout


def host_target() -> str:
    """Return the target triple of the installed Rust compiler."""
    output = subprocess.run(['rustc', '-vV'], cwd=ROOT, capture_output=True, text=True, check=True).stdout
    return next(line[len('host: '):] for line in output.splitlines() if line.startswith('host: '))


def collect(target: str) -> tuple[list[dict], list[tuple[str, str]]]:
    """Return the linked crates and bundled C licences for the programs built for target."""
    packages: dict[tuple[str, str], dict] = {}
    for triple in (target, WASM_TARGET):
        metadata = json.loads(cargo('metadata', '--format-version', '1', '--filter-platform', triple))
        packages.update({(p['name'], p['version']): p for p in metadata['packages']})
    linked: dict[tuple[str, str], list[str]] = {}
    for package, program, is_wasm in PROGRAMS:
        tree = cargo('tree', '-p', package, '--target', WASM_TARGET if is_wasm else target,
                     '--edges', 'normal,no-proc-macro', '--prefix', 'none', '--format', '{p}')
        for line in tree.splitlines():
            found = re.match(r'(\S+) v(\S+)', line)
            if not found or not packages[found.group(1, 2)]['source']:
                continue
            programs = linked.setdefault(found.group(1, 2), [])
            if program not in programs:
                programs.append(program)

    def directory(package: dict) -> pathlib.Path:
        return pathlib.Path(package['manifest_path']).parent

    crates = [{'name': name, 'version': version, 'programs': programs,
               'license': packages[name, version]['license'],
               'authors': packages[name, version]['authors'],
               'repository': packages[name, version]['repository'],
               'directory': directory(packages[name, version])}
              for (name, version), programs in linked.items()]
    names = {name for name, _ in linked}
    extra = []
    for needed, holder, path in BUNDLED:
        if needed not in names:
            continue
        for (name, version), package in sorted(packages.items()):
            if name == holder:
                extra.append((f'C code in {name} {version}: {path}', read_text(directory(package) / path)))
    return crates, extra


def main() -> None:
    """Write the notice file; exit with a message if a licence text is missing."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--out', required=True, type=pathlib.Path, help='file to write')
    parser.add_argument('--target', help='target triple; default: this computer')
    args = parser.parse_args()
    try:
        sysroot = subprocess.run(['rustc', '--print', 'sysroot'], cwd=ROOT,
                                 capture_output=True, text=True, check=True).stdout.strip()
        apache = read_text(pathlib.Path(sysroot) / 'share/doc/rust/licenses/Apache-2.0.txt')
        crates, extra = collect(args.target or host_target())
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(render(crates, extra, apache), encoding='utf-8')
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'third-party licences failed: {error}\n')
    print(f'{args.out}: {len(crates)} crates, {len(extra)} bundled C licences', file=sys.stderr)


if __name__ == '__main__':
    main()
