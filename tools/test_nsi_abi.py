"""Compile and exercise the C provider ABI without requiring the Rust toolchain."""
import ctypes as C
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


@unittest.skipUnless(sys.platform.startswith('linux') or sys.platform == 'darwin', 'Unix C fixture')
class NativeNsiAbiTest(unittest.TestCase):
    def test_native_provider(self):
        self.exercise_provider(False)

    def test_delayed_native_provider(self):
        self.exercise_provider(True)

    def exercise_provider(self, delayed):
        cc = os.environ.get('CC', 'cc')
        if shutil.which(cc) is None:
            self.skipTest('C compiler not installed')
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / ('fixture.dylib' if sys.platform == 'darwin' else 'fixture.so')
            subprocess.run([cc, '-std=c11', '-Wall', '-Wextra', '-Werror', '-fPIC',
                            '-dynamiclib' if sys.platform == 'darwin' else '-shared',
                            *(['-DNEXA_TEST_DELAYED_NSI'] if delayed else []),
                            '-I', str(ROOT / 'include'), str(ROOT / 'tests/fixtures/nsi_provider.c'),
                            '-o', str(path)], check=True)
            library = C.CDLL(str(path))
            dispatch = library.nexa_nsi_v1
            dispatch.argtypes = [C.c_uint32, C.c_uint64, C.c_char_p, C.c_size_t,
                                 C.c_char_p, C.c_size_t, C.POINTER(C.c_void_p), C.POINTER(C.c_size_t)]
            dispatch.restype = C.c_int32

            def call(op, token=0, row=b'', payload=b''):
                output, size = C.c_void_p(), C.c_size_t()
                status = dispatch(op, token, row, len(row), payload, len(payload), C.byref(output), C.byref(size))
                return status, C.string_at(output, size.value) if size.value else b''

            status, manifest = call(0)
            self.assertEqual(status, 0)
            echo, later, ready, host_ready = manifest.splitlines()
            value = b'\x01' + (-17).to_bytes(8, 'little', signed=True)
            self.assertEqual(call(1, 1, echo, value), (0, value))
            self.assertEqual(call(1, 2, later, value), (1, b''))
            if delayed:
                self.assertEqual(call(2, 2, later), (1, b''))
            self.assertEqual(call(2, 2, later), (0, value))
            self.assertEqual(call(2, 2, later), (-1, b''))
            self.assertEqual(call(1, 3, later, value), (1, b''))
            self.assertEqual(call(3, 3, later), (0, b''))
            self.assertEqual(call(2, 3, later), (-1, b''))
            self.assertEqual(call(4, 1, ready), (0, b''))
            self.assertEqual(call(6, 1, ready), (0, b'\x01' + (42).to_bytes(8, 'little')))
            self.assertEqual(call(6, 1, ready), (1, b''))
            self.assertEqual(call(5, 1, ready), (0, b''))
            self.assertEqual(call(6, 1, ready), (-1, b''))
            self.assertEqual(call(4, 2, host_ready), (0, b''))
            self.assertEqual(call(6, 2, ready), (-1, b''))
            self.assertEqual(call(6, 2, host_ready), (0, b'\x01' + (43).to_bytes(8, 'little')))
            self.assertEqual(call(6, 2, host_ready), (1, b''))
            self.assertEqual(call(5, 2, host_ready), (0, b''))
            self.assertEqual(call(6, 2, host_ready), (-1, b''))
            self.assertEqual(call(1, 4, echo, b'bad'), (-1, b''))
            self.assertEqual(call(7), (0, b''))
