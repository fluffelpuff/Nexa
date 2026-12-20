#!/usr/bin/env python3
"""Build a Nexa target with only the backends needed by enabled datatypes."""
import argparse
import os
import sys
from pathlib import Path
import shlex
import subprocess
import tomllib
from build_distribution import FOREIGN_FEATURES, foreign_selection

ROOT = Path(__file__).resolve().parents[1]
# Each alternative lists the datatypes required by an existing dispatch arm.
BACKENDS = {'bigint': [('error', 'int', 'string', 'tuple'), ('error', 'string', 'tuple')],
 'regex': [('bool', 'error', 'string', 'tuple'),
           ('bool', 'string'),
           ('error', 'slice', 'string', 'tuple'),
           ('error', 'string', 'tuple')],
 'compression': [('byte', 'error', 'int', 'map', 'slice', 'string', 'tuple'),
                 ('byte', 'error', 'int', 'slice', 'tuple'),
                 ('byte', 'error', 'map', 'slice', 'string', 'tuple'),
                 ('byte', 'error', 'slice', 'tuple')],
 'hash': [('byte', 'error', 'int', 'slice', 'tuple'), ('byte', 'slice')],
 'blake2': [('byte', 'slice')],
 'ripemd': [('byte', 'slice')],
 'blake3': [('byte', 'slice')],
 'subtle': [('bool', 'byte', 'slice')],
 'bitcoin': [('bool', 'byte', 'error', 'slice', 'string', 'tuple'),
             ('bool', 'string'),
             ('byte', 'error', 'int', 'slice', 'string', 'tuple'),
             ('byte', 'error', 'slice', 'string', 'tuple'),
             ('error', 'int', 'slice', 'string', 'tuple'),
             ('error', 'int', 'string', 'tuple'),
             ('error', 'string', 'tuple')],
 'wallet': [('bool', 'byte', 'error', 'slice', 'string', 'tuple'),
            ('bool', 'byte', 'slice'),
            ('bool', 'string'),
            ('byte', 'error', 'int', 'slice', 'string', 'tuple'),
            ('byte', 'error', 'slice', 'string', 'tuple'),
            ('byte', 'error', 'slice', 'tuple'),
            ('error', 'int', 'string', 'tuple'),
            ('error', 'string', 'tuple')],
 'ed25519': [('bool', 'byte', 'slice'),
             ('byte', 'error', 'slice', 'string', 'tuple'),
             ('byte', 'error', 'slice', 'tuple')],
 'pqc': [('bool', 'byte', 'slice'), ('byte', 'error', 'slice', 'tuple')],
 'symmetric': [('byte', 'error', 'slice', 'tuple')],
 'kdf': [('bool', 'byte', 'error', 'slice', 'tuple'),
         ('byte', 'error', 'int', 'slice', 'tuple'),
         ('byte', 'error', 'slice', 'tuple')],
 'ecc': [('bool', 'byte', 'slice'),
         ('byte', 'error', 'slice', 'string', 'tuple'),
         ('byte', 'error', 'slice', 'tuple')],
 'rsa': [],
 'jose': [('byte', 'error', 'int', 'slice', 'string', 'tuple'),
          ('byte', 'error', 'slice', 'string', 'tuple')],
 'x25519': [('byte', 'error', 'slice', 'string', 'tuple'), ('byte', 'error', 'slice', 'tuple')],
 'documents': [('bool', 'string'), ('error', 'string', 'tuple')],
 'xml': [('bool', 'string'), ('error', 'string', 'tuple')],
 'markdown': [('error', 'slice', 'string', 'tuple'), ('error', 'string', 'tuple')],
 'url': [('error', 'int', 'string', 'tuple'), ('error', 'string', 'tuple')],
 'uuid': [('error', 'int', 'string', 'tuple'), ('error', 'string', 'tuple')],
 'unicode': [('bool', 'string'),
             ('error', 'int', 'string', 'tuple'),
             ('error', 'slice', 'string', 'tuple'),
             ('error', 'string', 'tuple')]}


def command(package: str, excluded: list[str], extra: list[str], enabled: list[str] | tuple[str, ...] = ()) -> list[str]:
    manifest = ROOT / ("Cargo.toml" if package == "nexa-core" else f"crates/{package}/Cargo.toml")
    features = tomllib.loads(manifest.read_text())["features"]
    disabled = {"without-" + name.replace(".", "-") for name in excluded}
    if disabled - features.keys():
        raise ValueError(f"unknown exclusions: {', '.join(sorted(disabled - features.keys()))}")
    foreign = set(foreign_selection(enabled))
    if foreign and package not in ('nexa-compiler', 'nexa-vm'):
        raise ValueError('foreign build features require a native compiler or VM')
    if foreign - features.keys():
        raise ValueError('foreign features unavailable in selected package')
    selected = (set(features.get("default", [])) - {"stdlib-backends"}) | disabled | foreign
    for backend, alternatives in BACKENDS.items():
        if any(not (set(required) & set(excluded)) for required in alternatives):
            selected.add("backend-" + backend)
    args = ["cargo", "build", "--locked", "-p", package, "--no-default-features"]
    if selected:
        args += ["--features", ",".join(sorted(selected))]
    return args + extra


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("-p", "--package", required=True, choices=["nexa-core", "nexa-compiler", "nexa-vm", "nexa-wasm"])
    parser.add_argument("--disable-feature", action="append", default=[])
    parser.add_argument("--enable-feature", action="append", choices=FOREIGN_FEATURES, default=[])
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("cargo_args", nargs=argparse.REMAINDER, help="additional cargo build arguments after --")
    args = parser.parse_args()
    if args.enable_feature:
        parser.error('VMScript (ScriptRun/VMRun) is not part of Nexa 1.0.0 Beta 1')
    extra = args.cargo_args
    if extra and extra[0] == "--":
        extra = extra[1:]
    if any(x == "--all-features" or x in ("--features", "-F", "--package", "-p", "--workspace") or x.startswith(("--features=", "--package=", "-F")) for x in extra):
        parser.error("package and feature selection belong to this profile helper")
    try:
        cmd = command(args.package, args.disable_feature, extra, args.enable_feature)
    except ValueError as error:
        parser.error(str(error))
    if args.dry_run:
        print(shlex.join(cmd))
    else:
        # Use the existing distribution lockfile preparation before the ABI check.
        from build_distribution import prepare_cargo
        env = os.environ.copy()
        env["NEXA_PYTHON"] = sys.executable
        prepare_cargo(env)
        subprocess.run([sys.executable, "tools/sync_abi.py", "--write"], cwd=ROOT, env=env, check=True)
        subprocess.run(cmd, cwd=ROOT, env=env, check=True)


if __name__ == "__main__":
    main()
