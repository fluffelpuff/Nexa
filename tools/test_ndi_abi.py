"""Compile an independent NDI provider and exercise the existing patch wire format."""
import ctypes as C
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


@unittest.skipUnless(sys.platform.startswith('linux') or sys.platform == 'darwin', 'Unix C fixture')
class NativeNdiAbiTest(unittest.TestCase):
    def test_patch_event_and_shutdown(self):
        self.exercise_provider(False)

    def test_delayed_patch_event_and_shutdown(self):
        self.exercise_provider(True)

    def exercise_provider(self, delayed):
        cc = os.environ.get('CC', 'cc')
        if shutil.which(cc) is None:
            self.skipTest('C compiler not installed')
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / ('libnxdisplay.dylib' if sys.platform == 'darwin' else 'libnxdisplay.so')
            subprocess.run([cc, '-std=c11', '-Wall', '-Wextra', '-Werror', '-fPIC',
                            '-dynamiclib' if sys.platform == 'darwin' else '-shared',
                            *(['-DNEXA_TEST_DELAYED_NSI'] if delayed else []),
                            '-I', str(ROOT / 'include'), str(ROOT / 'tests/fixtures/ndi_provider.c'),
                            '-o', str(path)], check=True)
            library = C.CDLL(str(path))
            dispatch = library.nexa_ndi_v1
            dispatch.argtypes = [C.c_uint32, C.c_char_p, C.c_size_t, C.POINTER(C.c_void_p), C.POINTER(C.c_size_t)]
            dispatch.restype = C.c_int32

            def call(op, payload=b''):
                output, size = C.c_void_p(), C.c_size_t()
                status = dispatch(op, payload, len(payload), C.byref(output), C.byref(size))
                return status, C.string_at(output, size.value) if size.value else b''

            def id128(value):
                return value.to_bytes(16, 'little')

            def batch(*patches):
                return struct.pack('<QQ', 1, len(patches)) + b''.join(patches)

            def text(value):
                return b'\x02' + bytes(8) + id128(30006) + b'\x03\x0b' + bytes([len(value)]) + value

            self.assertEqual(call(0)[0], 0)
            self.assertIn(b'event 30005 30008 click -', call(0)[1])
            self.assertEqual(call(1, b'bad'), (-1, b''))
            create = b'\x01' + bytes(8) + id128(30005) + b'\xff' * 8 + bytes(17)
            listen = b'\x03' + bytes(8) + id128(30008)
            self.assertEqual(call(1, batch(create, text(b'before'), listen)), (0, b''))
            self.assertEqual(call(3, struct.pack('<QQQ', 1, 0, 0)), (0, b''))
            self.assertEqual(call(2), (0, b'\x00' + struct.pack('<QQ', 1, 0) + id128(30008)))
            if delayed:
                self.assertEqual(call(2), (1, b''))
            self.assertEqual(call(1, batch(text(b'after'))), (0, b''))
            self.assertEqual(call(2), (0, b'\x01'))
            self.assertEqual(call(1, batch(b'\x00')), (0, b''))
            self.assertEqual(call(3, struct.pack('<Q', 1)), (0, b''))
            self.assertEqual(call(4), (0, b''))


@unittest.skipUnless(sys.platform.startswith('linux'), 'Linux X11 reference renderer')
class X11NdiAbiTest(unittest.TestCase):
    def test_graphical_reference(self):
        cc = os.environ.get('CC', 'cc')
        if not all(shutil.which(x) for x in (cc, 'pkg-config', 'xvfb-run', 'Xvfb', 'xauth')):
            self.skipTest('X11 compiler or virtual display tools unavailable')
        if subprocess.run(['pkg-config', '--exists', 'x11']).returncode:
            self.skipTest('X11 development libraries unavailable')
        import shlex
        flags = shlex.split(subprocess.check_output(['pkg-config', '--cflags', '--libs', 'x11'], text=True))
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / 'ndi-x11-test'
            subprocess.run([cc, '-std=c11', '-Wall', '-Wextra', '-Werror', '-I', str(ROOT / 'include'),
                            str(ROOT / 'examples/ndi-x11/display.c'), str(ROOT / 'tests/fixtures/ndi_x11_test.c'),
                            '-o', str(path), *flags], check=True)
            subprocess.run(['xvfb-run', '-a', str(path)], check=True, timeout=30)
