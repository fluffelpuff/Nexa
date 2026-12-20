#!/usr/bin/env python3
"""Discover and compile trusted in-tree Nexa libraries into a Rust byte catalog."""

import argparse
import re
import subprocess
import tomllib
from pathlib import Path
from sync_abi import limit_values

MODULE = re.compile(r"[A-Za-z_][A-Za-z_0-9]*(?:/[A-Za-z_][A-Za-z_0-9]*)*\Z")


def local_files(root: Path, patterns: list[str], suffix: str | tuple[str, ...]) -> list[Path]:
    """Resolve relative glob patterns under root, returning sorted unique regular files.

    Raises ValueError for escaping paths, symlinks, wrong suffixes or unmatched patterns.
    Raises OSError on inaccessible files. Does not modify files.
    """
    suffixes = (suffix,) if isinstance(suffix, str) else suffix
    found = set()
    for pattern in patterns:
        if not isinstance(pattern, str) or Path(pattern).is_absolute() or '..' in Path(pattern).parts or '\\' in pattern:
            raise ValueError(f"unsafe pattern: {pattern!r}")
        matches = sorted(root.glob(pattern))
        if not matches:
            raise ValueError(f"unmatched pattern: {root / pattern}")
        for path in matches:
            relative = path.relative_to(root)
            if any((root / Path(*relative.parts[:i])).is_symlink() for i in range(1, len(relative.parts) + 1)):
                raise ValueError(f"symlink not permitted: {path}")
            if not path.is_file() or path.suffix not in suffixes:
                raise ValueError(f"unexpected file: {path}")
            found.add(path)
    return sorted(found)


def discover(root: Path) -> dict:
    """Read library manifests recursively under root and return a module-indexed mapping.

    Raises ValueError for invalid/duplicate modules, invalid manifests or resource limits;
    OSError or TOMLDecodeError for unreadable/malformed input. No files are changed.
    """
    max_path = limit_values(Path(__file__).resolve().parents[1])["MAX_PATH"]
    modules = {}
    for manifest in sorted(root.rglob('library.toml')):
        relative = manifest.relative_to(root)
        if any((root / Path(*relative.parts[:i])).is_symlink() for i in range(1, len(relative.parts) + 1)):
            raise ValueError(f"symlink manifest: {manifest}")
        with manifest.open('rb') as stream:
            data = tomllib.load(stream)
        library, build = data['library'], data['build']
        name, version = library['module'], library['version']
        if not isinstance(name, str) or len(name) > max_path or not MODULE.fullmatch(name) or name.split('/')[0] in ('std', 'core') or name in modules:
            raise ValueError(f"invalid or duplicate module: {name}")
        if not isinstance(version, str) or not re.fullmatch(r'\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?', version):
            raise ValueError(f"invalid version: {version}")
        if 'contracts' in build:
            raise ValueError(f"contract files are not used; declare host needs with #registry: {manifest}")
        for key in ('sources', 'dependencies'):
            if not isinstance(build[key], list) or not all(isinstance(item, str) for item in build[key]):
                raise ValueError(f"invalid {key}: {manifest}")
        sources = local_files(manifest.parent, build['sources'], ('.nxsh', '.nxpp'))
        if len({path.suffix for path in sources}) > 1:
            raise ValueError(f"cannot mix NX# and NX++ source files: {manifest}")
        deps = build['dependencies']
        if not sources or len(set(deps)) != len(deps):
            raise ValueError(f"invalid sources or dependencies: {manifest}")
        modules[name] = (sources, deps)
    # Fail explicitly when a dropped source tree has no usable manifest instead of silently omitting code.
    claimed = {path for sources, _ in modules.values() for path in sources}
    for path in sorted(root.rglob('*')):
        if path.suffix in ('.nxsh', '.nxpp') and path not in claimed:
            raise ValueError(f"source is not covered by a library manifest: {path}")
    return modules


def order(modules: dict) -> list[str]:
    """Return deterministic dependency-first module names; reject missing dependencies or cycles.

    Raises ValueError on an invalid graph. Does not change the supplied mapping.
    """
    result, active, done = [], set(), set()
    for name in sorted(modules):
        if name in done:
            continue
        # Explicit DFS stack preserves dependency-first ordering without Python recursion.
        pending = [(name, False)]
        while pending:
            item, complete = pending.pop()
            if complete:
                active.remove(item)
                done.add(item)
                result.append(item)
            elif item not in done:
                if item in active or item not in modules:
                    raise ValueError(f"cyclic or missing dependency: {item}")
                active.add(item)
                pending.append((item, True))
                pending.extend((dep, False) for dep in sorted(modules[item][1], reverse=True))
    return result



def build(root: Path, cli: Path, output: Path, fingerprint: str) -> None:
    """Compile and verify discovered libraries with the bootstrap CLI, then write a Rust catalog.

    Raises ValueError, OSError or CalledProcessError on invalid input or compiler failure.
    Writes generated artifacts under output; publishes bundle.rs only after successful validation.
    """
    modules = discover(root)
    names = order(modules)
    output.mkdir(parents=True, exist_ok=True)
    catalog = output / 'bundle.rs'
    catalog.unlink(missing_ok=True)
    compiled = {}
    for index, name in enumerate(names):
        sources, deps = modules[name]
        # Pass only the declared transitive closure, not every earlier module.
        closure = set(deps)
        pending = list(deps)
        while pending:
            for dep in modules[pending.pop()][1]:
                if dep not in closure:
                    closure.add(dep)
                    pending.append(dep)
        binary = output / f'{index:02}.nxdynlb'
        binary.unlink(missing_ok=True)
        command = [str(cli), 'compile', '--library', '--module', name, '--out', str(binary)]
        for dep in sorted(closure):
            command.extend(['--lib', str(compiled[dep])])
        subprocess.run(command + [str(p) for p in sources], check=True)
        subprocess.run([str(cli), 'verify', str(binary)], check=True)
        compiled[name] = binary
    # Emit only validated ASCII module names and byte literals; no manifest text becomes Rust code.
    rows = [f'// ABI-FINGERPRINT: {fingerprint}',
            'static EMBEDDED_LIBRARIES: &[(&str, &[u8])] = &[']
    for name, path in sorted(compiled.items()):
        rows.append(f'    ("{name}", &[')
        data = path.read_bytes()
        for start in range(0, len(data), 24):
            rows.append('        ' + ', '.join(str(n) for n in data[start:start + 24]) + ',')
        rows.append('    ]),')
    rows.append('];')
    temp = output / 'bundle.rs.tmp'
    temp.write_text('\n'.join(rows) + '\n', encoding='utf-8')
    temp.replace(catalog)


def main() -> None:
    """Parse command arguments and generate the embedded library catalog.

    Returns None on success; invalid arguments or build errors exit nonzero.
    """
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', type=Path, required=True)
    parser.add_argument('--cli', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--fingerprint', type=Path, required=True)
    args = parser.parse_args()
    fingerprint = args.fingerprint.read_text(encoding='ascii').strip()
    if not re.fullmatch(r'[0-9a-f]{64}', fingerprint):
        parser.error('invalid ABI fingerprint')
    build(args.root.resolve(), args.cli.resolve(), args.output.resolve(), fingerprint)


if __name__ == '__main__':
    main()
