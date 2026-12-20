"""Portable ELF template validation and standalone build order checks."""
import os
import platform
import struct
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
import build_distribution as build


def fixture(target: int, machine: int, fingerprint: bytes) -> bytes:
    data = bytearray(512)
    data[:7] = b'\x7fELF\x02\x01\x01'
    struct.pack_into('<HHIQQQIHHHHHH', data, 16, 3, machine, 1, 0, 0, 64, 0, 64, 0, 0, 64, 4, 1)
    names = b'\0.shstrtab\0.nxhdr\0.nxpay\0'
    for i, name, kind, start, size in [(1, 1, 3, 320, len(names)), (2, 11, 1, 352, 120), (3, 18, 1, 480, 1)]:
        struct.pack_into('<IIQQQQIIQQ', data, 64+i*64, name, kind, 0, 0, start, size, 0, 0, 1, 0)
    data[320:320+len(names)] = names
    data[352:472] = b'NXPAY001' + struct.pack('<IIQ', 1, target, 0) + bytes(32) + fingerprint
    return bytes(data)


class StandaloneTests(unittest.TestCase):
    def test_validate_rejects_stale_wrong_and_truncated_templates(self):
        fingerprint = b'1' * 64
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'template'
            data = fixture(1, 62, fingerprint)
            path.write_bytes(data)
            build.validate_elf_template(path, 1, 62, fingerprint)
            for target, machine, digest in [(2, 62, fingerprint), (1, 183, fingerprint), (1, 62, b'2'*64)]:
                with self.assertRaises(ValueError):
                    build.validate_elf_template(path, target, machine, digest)
            for invalid in [data[:63], data[:450], data[:480]+b'1'+data[481:]]:
                path.write_bytes(invalid)
                with self.assertRaises(ValueError):
                    build.validate_elf_template(path, 1, 62, fingerprint)

    def test_cross_build_all_elf_templates_before_final_compiler(self):
        calls = []
        with tempfile.TemporaryDirectory() as directory:
            dest = Path(directory)
            def run(args, env):
                calls.append((args, env.copy()))
                if '--features' in args and 'payload-cli' in args:
                    triple = args[args.index('--target')+1]
                    _, _, target, machine = next(t for t in build.ELF_TARGETS if t[1] == triple)
                    path = dest / 'payload-build' / triple / 'release' / 'nxvm'
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes(fixture(target, machine, (build.ROOT / 'ABI-FINGERPRINT').read_bytes().strip()))
            with patch.object(build, 'TARGET', dest), patch.object(build, 'run', side_effect=run):
                build.build('standalone-elf')
            cargo = [(args, env) for args, env in calls if args[:2] == ['cargo', 'build']]
            self.assertEqual(len(cargo), 11) # bootstrap + 8 payloads + compiler + normal VM
            self.assertNotIn('NEXA_PAYLOAD_TEMPLATES', cargo[0][1])
            for (args, env), (name, triple, _, _) in zip(cargo[1:9], build.ELF_TARGETS):
                self.assertIn(triple, args)
                self.assertIn('payload-cli', args)
                self.assertNotIn('NEXA_PAYLOAD_TEMPLATES', env)
                self.assertTrue((dest/'payload-templates'/name).is_file())
            self.assertEqual(cargo[9][0][cargo[9][0].index('-p')+1], 'nexa-compiler')
            self.assertEqual(cargo[9][1]['NEXA_PAYLOAD_TEMPLATES'], str(dest/'payload-templates'))
            self.assertNotIn('payload-cli', cargo[10][0])


@unittest.skipUnless(os.environ.get('NEXA_TEST_STANDALONE_COMPILER'),
                     'requires a built standalone compiler with all four foreign features')
class StandaloneForeignTests(unittest.TestCase):
    """Run real payload executables, not a separate NXVM or an IPC test host.

    Set NEXA_TEST_STANDALONE_COMPILER to the compiler containing native payload
    templates and all four language features. The four host runtimes (Java JDK
    17+) must be installed. An explicitly requested run fails on missing tools.
    """

    @classmethod
    def setUpClass(cls):
        cls.compiler = Path(os.environ['NEXA_TEST_STANDALONE_COMPILER']).resolve(strict=True)
        os_name = {'Darwin': 'macos', 'Linux': 'linux', 'Windows': 'windows',
                   'FreeBSD': 'freebsd', 'NetBSD': 'netbsd'}[platform.system()]
        arch = {'x86_64': 'x86_64', 'amd64': 'x86_64',
                'aarch64': 'arm64', 'arm64': 'arm64'}[platform.machine().lower()]
        cls.target = f'{os_name}-{arch}'

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.sources = self.root / 'sources'
        self.sources.mkdir()
        self.run_dir = self.root / 'run'
        self.run_dir.mkdir()
        self.workspaces = self.root / 'temp'
        self.workspaces.mkdir()
        self.empty_path = self.root / 'empty-path'
        self.empty_path.mkdir()
        self.executable = self.run_dir / ('app.exe' if os.name == 'nt' else 'app')
        self.env = dict(os.environ, TMPDIR=str(self.workspaces),
                        TMP=str(self.workspaces), TEMP=str(self.workspaces))

    def compile(self, source, output, *options):
        result = subprocess.run([str(self.compiler), 'compile', *options,
                                 '--out', str(output), str(source)],
                                cwd=self.sources, capture_output=True, text=True, timeout=120)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertTrue(output.is_file())

    def source(self, name, contents):
        path = self.sources / name
        path.write_text(contents, encoding='utf-8')
        return path

    def standalone(self, source, *options):
        # Compare the embedded root against the ordinary compiler output. The
        # payload stores its module length followed by the unchanged NXBF bytes.
        binary = self.sources / 'expected.nxb'
        self.compile(source, binary, *options)
        expected = binary.read_bytes()
        self.assertEqual(expected[:4], b'NXBF')
        self.compile(source, self.executable, '--standalone', '--target', self.target, *options)
        self.assertIn(struct.pack('<Q', len(expected)) + expected, self.executable.read_bytes())
        binary.unlink()

    def execute(self, missing_runtime=None):
        env = self.env.copy()
        if missing_runtime is not None:
            # The native runtime resolver only searches absolute PATH entries.
            env['PATH'] = str(self.empty_path)
        result = subprocess.run([str(self.executable)], cwd=self.run_dir, env=env,
                                stdin=subprocess.DEVNULL, capture_output=True,
                                text=True, timeout=120)
        if missing_runtime is None:
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.strip(), '42')
        else:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(f'runtime {missing_runtime} not found', result.stderr)
            self.assertEqual(result.stdout, '')
        self.assertEqual(list(self.workspaces.glob('nexa-foreign-*')), [],
                         'foreign source workspace was not cleaned up')

    @staticmethod
    def entry(expression):
        return ('fn Main() {\n\tint result = ' + expression + ';\n'
                '\tif result == 42 {\n\t\ttext::PrintLine("42");\n\t}\n}\n')

    def direct(self, directive, body, runtime):
        source = self.source('app.nxpp', '@use text\n' + directive +
                             ' Calculator callbacks(Callback)\n\t#export fn Next() int;\n' +
                             body + '\n#end\nfn Callback(int value) int {\n\treturn value + 1;\n}\n' +
                             self.entry('Calculator::Next()'))
        self.standalone(source)
        # Only the standalone executable remains in the execution directory.
        source.unlink()
        self.assertEqual(list(self.run_dir.iterdir()), [self.executable])
        self.execute()
        self.execute(missing_runtime=runtime)

    def test_python_standalone_callback_and_missing_runtime(self):
        self.direct('#scriptrun python', '\tdef Next(): return nexa.Callback(41)', 'python3')

    def test_nodejs_standalone_callback_and_missing_runtime(self):
        self.direct('#scriptrun nodejs', '\texports.Next = () => nexa.Callback(41n);', 'node')

    def test_php_standalone_callback_and_missing_runtime(self):
        self.direct('#scriptrun php', '\treturn ["Next" => fn() => $nexa["Callback"](41)];', 'php')

    def test_java_standalone_callback_and_missing_runtime(self):
        self.direct('#vmrun java', '\timport nexa.bridge.NexaBridge;\n'
                    '\tpublic class Calculator {\n'
                    '\t\tpublic static long Next() throws Exception { return (long)NexaBridge.callback("Callback", 41L); }\n'
                    '\t}', 'java')

    def test_transitive_dynlib_and_multifile_without_external_sources(self):
        helper = self.source('helper.py', 'def value(): return 41\n')
        foreign = self.source('foreign.nxpp', '#scriptrun python Calculator callbacks(Callback)\n'
                              '\t#export fn Next() int;\n\t#file from "helper.py"\n'
                              '\t#file "Calculator.py"\n\tfrom helper import value\n'
                              '\tdef Next(): return nexa.Callback(value())\n#end\n'
                              'fn Callback(int value) int {\n\treturn value + 1;\n}\n'
                              'export fn Run() int {\n\treturn Calculator::Next();\n}\n')
        leaf = self.sources / 'leaf.nxdynlb'
        self.compile(foreign, leaf, '--library', '--module', 'demo/leaf')
        middle_source = self.source('middle.nxpp', '@use demo::leaf\n'
                                    'export fn Forward() int {\n\treturn leaf::Run();\n}\n')
        middle = self.sources / 'middle.nxdynlb'
        self.compile(middle_source, middle, '--library', '--module', 'demo/middle', '--lib', str(leaf))
        app = self.source('app.nxpp', '@use text\n@use demo::middle\n' + self.entry('middle::Forward()'))
        self.standalone(app, '--lib', str(leaf), '--lib', str(middle))
        # Even the library's original foreign files are unavailable at run time.
        for path in (helper, foreign, leaf, middle_source, middle, app):
            path.unlink()
        self.assertEqual(list(self.sources.iterdir()), [])
        self.execute()
        self.execute(missing_runtime='python3')


if __name__ == '__main__':
    unittest.main()
