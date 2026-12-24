"""Static workspace boundary and portable build orchestration tests; no Rust required."""

import os
import subprocess
import sys
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

import build_distribution

ROOT = Path(__file__).resolve().parents[1]


class WorkspaceTests(unittest.TestCase):
    """Check build selections and production dependency boundaries."""

    def test_compiler_not_in_runtime_dependency_graph(self) -> None:
        """Reject a production dependency on the compiler from the shared core or runtime."""
        core = tomllib.loads((ROOT / 'Cargo.toml').read_text())
        self.assertNotIn('nexa-compiler', core.get('dependencies', {}))
        self.assertNotIn('pub mod compiler;', (ROOT / 'src/lib.rs').read_text())
        for name in ['nexa-vm', 'nexa-wasm']:
            manifest = tomllib.loads((ROOT / 'crates' / name / 'Cargo.toml').read_text())
            self.assertNotIn('nexa-compiler', manifest.get('dependencies', {}))
            self.assertNotIn('nexa-compiler', manifest.get('build-dependencies', {}))
        compiler = tomllib.loads((ROOT / 'crates/nexa-compiler/Cargo.toml').read_text())
        self.assertFalse(compiler['dependencies']['nexa']['default-features'])
        self.assertNotIn('runtime', compiler['dependencies']['nexa'].get('features', []))

    def test_shared_cli_recognizes_other_role_without_enabling_it(self) -> None:
        """The shared CLI's opposite cfg value is known, but never a Cargo feature."""
        for name, role, other, extra in [('nexa-vm', 'runtime-cli', 'compiler-cli', ['jit']),
                                         ('nexa-compiler', 'compiler-cli', 'runtime-cli', [])]:
            manifest = tomllib.loads((ROOT / 'crates' / name / 'Cargo.toml').read_text())
            self.assertEqual(manifest['features']['default'], [role, 'stdlib-backends', *extra])
            self.assertNotIn(other, manifest['features'])
            lint = manifest['lints']['rust']['unexpected_cfgs']
            self.assertEqual(lint['level'], 'warn')
            self.assertIn(f'cfg(feature, values("{other}"))', lint['check-cfg'])

    def test_build_uses_shared_catalog(self) -> None:
        """Ensure the bootstrap has no catalog and final native/WASM builds share one catalog."""
        calls = []

        def record(args: list[str], env: dict[str, str]) -> None:
            """Capture a command and environment snapshot without launching a subprocess."""
            calls.append((args, env.copy()))

        with patch.dict(os.environ, {'NEXA_BUNDLE_RS': 'stale'}), patch.object(build_distribution, 'run', side_effect=record):
            build_distribution.build('all')
        cargo = [(args, env) for args, env in calls if args[:2] == ['cargo', 'build']]
        self.assertEqual([args[args.index('-p') + 1] for args, _ in cargo],
                         ['nexa-compiler', 'nexa-compiler', 'nexa-vm', 'nexa-wasm'])
        self.assertNotIn('NEXA_BUNDLE_RS', cargo[0][1])
        self.assertEqual({env['NEXA_BUNDLE_RS'] for _, env in cargo[1:]},
                         {str(ROOT / 'target/embedded/bundle.rs')})
        self.assertNotIn('--target', cargo[0][0])
        self.assertIn('wasm32-unknown-unknown', cargo[-1][0])
        native_args = cargo[2][0]
        self.assertEqual([native_args[i + 1] for i, arg in enumerate(native_args) if arg == '--bin'], ['nxvm', 'nxldd'])
        manifest = tomllib.loads((ROOT / 'crates/nexa-vm/Cargo.toml').read_text())
        self.assertEqual({b['name'] for b in manifest['bin']}, {'nxvm', 'nxldd'})

    def test_web_build_does_not_build_native_distribution(self) -> None:
        """Require only a host bootstrap and the final WASM guest for Angular preparation."""
        with patch.object(build_distribution, 'run') as run:
            build_distribution.build('wasm')
        cargo = [call.args[0] for call in run.call_args_list if call.args[0][:2] == ['cargo', 'build']]
        self.assertEqual([args[args.index('-p') + 1] for args in cargo],
                         ['nexa-compiler', 'nexa-wasm'])

    def test_native_foreign_features_forwarded_without_enabling_wasm(self):
        features = ('scriptrun-python', 'vmrun-java')
        with patch.object(build_distribution, 'run') as run:
            build_distribution.build('all', features)
        cargo = [call.args[0] for call in run.call_args_list if call.args[0][:2] == ['cargo', 'build']]
        self.assertNotIn('--features', cargo[0])  # common standard catalog
        for args in cargo[1:3]:
            self.assertEqual(args[args.index('--features')+1], ','.join(features))
        self.assertNotIn('--features', cargo[3])  # WebAssembly
        with patch.object(build_distribution, 'run') as run:
            with self.assertRaisesRegex(ValueError, 'WebAssembly'):
                build_distribution.build('wasm', features)
            run.assert_not_called()

    def test_native_sdk_feature_profile_uses_existing_cargo_switches(self):
        from build_feature_profile import command
        for package in ('nexa-compiler', 'nexa-vm'):
            manifest = tomllib.loads((ROOT / 'crates' / package / 'Cargo.toml').read_text())
            self.assertFalse(set(build_distribution.FOREIGN_FEATURES) & set(manifest['features']['default']))
            args = command(package, [], ['--lib'], ['scriptrun-php'])
            selected = set(args[args.index('--features')+1].split(','))
            self.assertEqual(selected & set(build_distribution.FOREIGN_FEATURES), {'scriptrun-php'})
        for package in ('nexa-wasm', 'nexa-core'):
            with self.assertRaises(ValueError):
                command(package, [], [], ['scriptrun-php'])

    def test_cargo_preparation_preserves_ready_lockfile(self) -> None:
        """A complete cached checkout never enters unlocked resolution."""
        with patch.object(build_distribution, 'run') as run:
            build_distribution.build('native')
        commands = [call.args[0] for call in run.call_args_list]
        self.assertEqual(commands[:4], [
            ['cargo', '--version'], ['rustc', '--version'],
            ['cargo', 'fetch', '--locked', '--offline'],
            [sys.executable, 'tools/sync_abi.py', '--write'],
        ])
        builds = [args for args in commands if args[:2] == ['cargo', 'build']]
        self.assertTrue(builds)
        for args in builds:
            self.assertIn('--locked', args)
            self.assertIn('--offline', args)

    def test_cargo_preparation_downloads_without_changing_the_lockfile(self) -> None:
        """Missing crates are downloaded for the locked versions only."""
        commands = []

        def record(args, env):
            commands.append(args)
            if args == ['cargo', 'fetch', '--locked', '--offline']:
                raise subprocess.CalledProcessError(101, args)

        with patch.object(build_distribution, 'run', side_effect=record):
            build_distribution.build('native')
        self.assertEqual(commands[2:5], [
            ['cargo', 'fetch', '--locked', '--offline'],
            ['cargo', 'fetch', '--locked'],
            [sys.executable, 'tools/sync_abi.py', '--write'],
        ])

    def test_cargo_preparation_failure_stops_build(self) -> None:
        """A stale lockfile is never repaired, fingerprinted or built from."""
        commands = []

        def record(args, env):
            commands.append(args)
            if args[:2] == ['cargo', 'fetch']:
                raise subprocess.CalledProcessError(101, args)

        with patch.object(build_distribution, 'run', side_effect=record):
            with self.assertRaises(subprocess.CalledProcessError):
                build_distribution.build('native')
        self.assertEqual(commands, [
            ['cargo', '--version'], ['rustc', '--version'],
            ['cargo', 'fetch', '--locked', '--offline'],
            ['cargo', 'fetch', '--locked'],
        ])

    def test_pinned_toolchain_and_manifest_msrv_agree(self) -> None:
        pin = tomllib.loads((ROOT / 'rust-toolchain.toml').read_text())['toolchain']
        self.assertEqual(pin['channel'], '1.88.0')
        self.assertIn('wasm32-unknown-unknown', pin['targets'])
        self.assertEqual(set(pin['components']), {'rustfmt', 'clippy'})
        for path in [ROOT / 'Cargo.toml', *(ROOT / 'crates').glob('*/Cargo.toml')]:
            manifest = tomllib.loads(path.read_text())
            self.assertEqual(manifest['package']['rust-version'], '1.88')

    def test_rsa_uses_patched_backend_without_implicit_entropy(self) -> None:
        manifest = tomllib.loads((ROOT / 'Cargo.toml').read_text())
        rsa = manifest['dependencies']['rsa']
        self.assertEqual(rsa['version'], '=0.10.0')
        self.assertFalse(rsa['default-features'])
        self.assertEqual(rsa['features'], ['encoding'])
        config = tomllib.loads((ROOT / '.cargo/config.toml').read_text())
        self.assertEqual(config['resolver']['incompatible-rust-versions'], 'fallback')
