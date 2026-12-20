"""Unit tests for manifest discovery and the bootstrap orchestration (no Rust required)."""

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import bundle


class BundleTests(unittest.TestCase):
    """Exercise the builder's input and dependency boundaries using isolated fixtures."""

    def setUp(self) -> None:
        """Create an isolated source tree and arrange cleanup; returns None."""
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name) / 'stdlib'
        self.root.mkdir()

    def module(self, folder: str, name: str, deps: str = '[]') -> Path:
        """Write a minimal manifest and source; return the new module directory.

        folder and name identify the fixture; deps is a TOML array literal.
        Raises OSError on failure and changes only the temporary source tree.
        """
        path = self.root / folder
        path.mkdir(parents=True)
        (path / 'source.nxsh').write_text('export fn Example() int { return 42 }\n')
        (path / 'library.toml').write_text(
            f'[library]\nmodule = "{name}"\nversion = "0.1.0"\n'
            f'[build]\nsources = ["*.nxsh"]\ndependencies = {deps}\n'
        )
        return path

    def test_empty_distribution(self) -> None:
        """Require an empty source directory to produce an empty catalog without compile calls."""
        output = self.root.parent / 'output'
        self.assertEqual(bundle.discover(self.root), {})
        with patch.object(bundle.subprocess, 'run') as run:
            bundle.build(self.root, Path('/mock/nexa'), output, '0' * 64)
        self.assertEqual(run.call_args_list, [])
        self.assertIn('= &[\n];', (output / 'bundle.rs').read_text())

    def test_source_file_count_and_bytes(self) -> None:
        """Allow more than 1024 source files and source bytes above the former ceiling."""
        path = self.module('many', 'lib/many')
        for i in range(1100):
            (path / f'empty{i}.nxsh').touch()
        self.assertEqual(len(bundle.discover(self.root)['lib/many'][0]), 1101)
        with (path / 'source.nxsh').open('r+b') as source:
            source.truncate(8 * 1024 * 1024 + 1)
        self.assertEqual(len(bundle.discover(self.root)['lib/many'][0]), 1101)

    def test_catalog_count_and_bytes(self) -> None:
        """Independent modules have no fixed catalog-count or aggregate compiled-byte ceiling."""
        for i in range(130):
            self.module(f'm{i}', f'lib/m{i}')
        output = self.root.parent / 'output'
        self.assertEqual(len(bundle.discover(self.root)), 130)

        def run(args: list[str], check: bool) -> None:
            self.assertTrue(check)
            if args[1] == 'compile':
                Path(args[args.index('--out') + 1]).write_bytes(b'fake-NXBC')

        with patch.object(bundle.subprocess, 'run', side_effect=run):
            bundle.build(self.root, Path('/mock/nexa'), output, '0' * 64)
            self.assertEqual((output / 'bundle.rs').read_text().count('("lib/m'), 130)

    def test_catalog_dependency_depth(self) -> None:
        """Resolve dependency chains beyond the former depth limit without recursion."""
        for i in range(128):
            deps = f'["lib/m{i+1:03}"]' if i < 127 else '[]'
            self.module(f'm{i:03}', f'lib/m{i:03}', deps)
        ordered = bundle.order(bundle.discover(self.root))
        self.assertEqual(len(ordered), 128)
        self.assertEqual(ordered[0], 'lib/m127')
        self.assertEqual(ordered[-1], 'lib/m000')

    def test_unclaimed_source(self) -> None:
        """Reject dropped source files that are not declared by a module manifest."""
        (self.root / 'orphan.nxsh').write_text('export fn Example() int { return 42 }\n')
        with self.assertRaisesRegex(ValueError, 'not covered by a library manifest'):
            bundle.discover(self.root)

    def test_plus_plus_source(self) -> None:
        """Discover NX++ sources only in a homogeneous declared module."""
        path = self.module('logic', 'lib/logic')
        (path / 'source.nxsh').rename(path / 'source.nxpp')
        manifest = path / 'library.toml'
        manifest.write_text(manifest.read_text().replace('*.nxsh', '*.nxpp'))
        self.assertEqual(bundle.discover(self.root)['lib/logic'][0], [path / 'source.nxpp'])
        (path / 'other.nxsh').touch()
        manifest.write_text(manifest.read_text().replace('"*.nxpp"', '"*.nxpp", "*.nxsh"'))
        with self.assertRaisesRegex(ValueError, 'cannot mix'):
            bundle.discover(self.root)

    def test_unclaimed_plus_plus_source(self) -> None:
        (self.root / 'orphan.nxpp').touch()
        with self.assertRaisesRegex(ValueError, 'not covered by a library manifest'):
            bundle.discover(self.root)

    def test_dependency_order(self) -> None:
        """Require deterministic dependency-first discovery independent of folder order."""
        self.module('a', 'lib/a', '["lib/z"]')
        self.module('z', 'lib/z')
        self.assertEqual(bundle.order(bundle.discover(self.root)), ['lib/z', 'lib/a'])

    def test_duplicate_identity(self) -> None:
        """Reject two source modules claiming the same identity."""
        self.module('a', 'lib/a')
        self.module('b', 'lib/a')
        with self.assertRaises(ValueError):
            bundle.discover(self.root)

    def test_reserved_identity(self) -> None:
        """Reject attempts to replace native standard-library packages."""
        self.module('a', 'std/strings')
        with self.assertRaises(ValueError):
            bundle.discover(self.root)

    def test_cycle(self) -> None:
        """Reject cyclic dependency manifests."""
        self.module('a', 'lib/a', '["lib/b"]')
        self.module('b', 'lib/b', '["lib/a"]')
        with self.assertRaises(ValueError):
            bundle.order(bundle.discover(self.root))

    def test_missing_dependency(self) -> None:
        """Reject references to unavailable modules."""
        self.module('a', 'lib/a', '["lib/missing"]')
        with self.assertRaises(ValueError):
            bundle.order(bundle.discover(self.root))

    def test_escape(self) -> None:
        """Reject glob patterns that escape their module directory."""
        with self.assertRaises(ValueError):
            bundle.local_files(self.root, ['../*.nxsh'], '.nxsh')

    def test_contract_files_are_refused(self) -> None:
        """A manifest that still lists contract files is reported instead of ignored."""
        path = self.module('a', 'lib/a')
        manifest = path / 'library.toml'
        manifest.write_text(manifest.read_text() + 'contracts = []\n')
        with self.assertRaisesRegex(ValueError, '#registry'):
            bundle.discover(self.root)

    def test_mock_compilation(self) -> None:
        """Check compiler invocation order, dependencies and generated output determinism.

        Uses synthetic bytes and a mocked subprocess, not a real Nexa compiler.
        """
        self.module('a', 'lib/a', '["lib/b"]')
        self.module('b', 'lib/b')
        output = self.root.parent / 'output'
        calls = []

        def run(args: list[str], check: bool) -> None:
            """Record mock commands and create synthetic output for compile calls.

            args are the CLI arguments and check must be True. Returns None.
            """
            self.assertTrue(check)
            calls.append(args)
            if args[1] == 'compile':
                Path(args[args.index('--out') + 1]).write_bytes(b'fake-NXBC')

        with patch.object(bundle.subprocess, 'run', side_effect=run):
            bundle.build(self.root, Path('/mock/nexa'), output, '0' * 64)
            first = (output / 'bundle.rs').read_bytes()
            bundle.build(self.root, Path('/mock/nexa'), output, '0' * 64)
            self.assertEqual(first, (output / 'bundle.rs').read_bytes())
        compiles = [args for args in calls if args[1] == 'compile']
        self.assertEqual([args[args.index('--module') + 1] for args in compiles], ['lib/b', 'lib/a'] * 2)
        self.assertIn(str(output / "00.nxdynlb"), compiles[1])


if __name__ == '__main__':
    unittest.main()
