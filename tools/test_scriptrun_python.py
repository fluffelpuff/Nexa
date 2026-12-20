#!/usr/bin/env python3
"""Exercise the Python NBP peer over a private inherited Unix socket."""
import contextlib
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import unittest

ADAPTER = Path(__file__).resolve().parents[1] / 'src/bridge/adapters/python.py'
HELLO = b'\x01\x0b\x05\x0b\x00NBP\x01\x00'


def ix(n):
    if n < 256:
        return b'\x0b' + bytes([n])
    if n < 65536:
        return b'\x22' + struct.pack('<H', n)
    return b'\x23' + struct.pack('<I', n)


def symbol(n):
    return n.to_bytes(16, 'little')


def type_bytes(ty):
    return bytes([ty]) if isinstance(ty, int) else ty


def name_bytes(name):
    raw = name.encode('utf-8')
    return struct.pack('<H', len(raw)) + raw


def record_type(name, fields):
    return b'\x08' + name_bytes(name) + struct.pack('<H', len(fields)) + b''.join(
        name_bytes(field) + type_bytes(ty) for field, ty in fields)


def collection(*items):
    return struct.pack('<H', len(items)) + b''.join(items)


def ref(handle):
    return b'\0' if handle is None else b'\1' + ix(handle)


EXTENDED_FORMATS = [(20, 1, 5), (21, 2, 5), (22, 4, 8), (23, 16, 15), (24, 32, 19), (25, 64, 23)]


def float_patterns(width, exponent):
    fraction = width * 8 - exponent - 1
    sign = 1 << (width * 8 - 1)
    special = ((1 << exponent) - 1) << fraction
    valid = [0, 1, (1 << fraction) - 1, 1 << fraction,
             ((1 << (exponent - 1)) - 1) << fraction | 1,
             special - 1, sign | 1, sign | (special - 1)]
    invalid = [sign, special, sign | special, special | 1]
    return ([v.to_bytes(width, 'little') for v in valid],
            [v.to_bytes(width, 'little') for v in invalid])


def contract(n, name, args, result, asynchronous=False):
    name = name.encode()
    return symbol(n) + ix(len(name)) + name + bytes([asynchronous]) + struct.pack('<H', len(args)) + b''.join(type_bytes(t) for t in args) + type_bytes(result)


def configuration(functions, callbacks=()):
    return ix(len(functions)) + b''.join(functions) + ix(len(callbacks)) + b''.join(callbacks)


def frame(tag, identity, body=b''):
    return bytes([tag]) + ix(len(body)) + ix(identity) + body


def integer(n):
    return b'\x01' + struct.pack('<q', n)


def string(value):
    value = value.encode('utf-8')
    return b'\x03' + struct.pack('<H', len(value)) + value


def call(identity, n, *args):
    return frame(3, identity, symbol(n) + ix(len(args)) + b''.join(args))


def read_exact(sock, size):
    data = b''
    while len(data) < size:
        part = sock.recv(size-len(data))
        if not part:
            raise EOFError('peer closed')
        data += part
    return data


def read_index(sock):
    tag = read_exact(sock, 1)[0]
    return int.from_bytes(read_exact(sock, {11: 1, 34: 2, 35: 4, 36: 8}[tag]), 'little')


def receive(sock):
    tag = read_exact(sock, 1)[0]
    size = read_index(sock)
    identity = read_index(sock)
    return tag, identity, read_exact(sock, size)


@contextlib.contextmanager
def peer(source):
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / 'foreign.py'
        path.write_text(source, encoding='utf-8')
        host, child = socket.socketpair()
        with host, child:
            host.settimeout(3)
            with subprocess.Popen([sys.executable, str(ADAPTER), str(child.fileno()), str(path)],
                                  pass_fds=(child.fileno(),), stdout=subprocess.DEVNULL,
                                  stderr=subprocess.PIPE) as process:
                child.close()
                try:
                    host.sendall(HELLO)
                    assert read_exact(host, len(HELLO)) == HELLO
                    yield host, process, path
                finally:
                    if process.poll() is None:
                        process.kill()
                    process.communicate(timeout=3)


@unittest.skipUnless(sys.platform != 'win32', 'Unix inherited descriptor test')
class PythonAdapterTests(unittest.TestCase):
    def configure(self, host, functions, callbacks=()):
        host.sendall(frame(2, 0, configuration(functions, callbacks)))

    def close(self, host, process):
        host.sendall(frame(10, 0))
        self.assertEqual(process.wait(timeout=3), 0)

    def test_typed_call_and_multiple_frames(self):
        with peer('def Add(a,b): return a+b\n') as (host, process, _):
            self.configure(host, [contract(1, 'Add', [1,1], 1)])
            host.sendall(call(1, 1, integer(20), integer(22)) + call(257, 1, integer(-5), integer(2)))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(42)))
            self.assertEqual(receive(host), (4, 257, b'\x01'+integer(-3)))
            self.close(host, process)

    def test_callback_and_nested_call(self):
        with peer('def Outer(a): return nexa.Double(a)+1\ndef Inner(a): return a*2\n') as (host, process, _):
            self.configure(host, [contract(1, 'Outer', [1], 1), contract(2, 'Inner', [1], 1)], [contract(3, 'Double', [1], 1)])
            host.sendall(call(1, 1, integer(20)))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(3)+ix(1)+integer(20)))
            host.sendall(call(3, 2, integer(20)))
            self.assertEqual(receive(host), (4, 3, b'\x01'+integer(40)))
            host.sendall(frame(6, 2, b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(41)))
            self.close(host, process)

    def test_void_callback_unicode(self):
        with peer('def Log(s): nexa.Print(s)\n') as (host, process, _):
            self.configure(host, [contract(1, 'Log', [3], 0)], [contract(2, 'Print', [3], 0)])
            host.sendall(call(1, 1, string('Grüße')))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(1)+string('Grüße')))
            host.sendall(frame(6, 2, b'\x00'))
            self.assertEqual(receive(host), (4, 1, b'\x00'))
            self.close(host, process)

    def test_scalar_values(self):
        with peer('def Echo(v): return v\n') as (host, process, _):
            # one configuration per named function; bool, byte, float64 and error
            self.configure(host, [contract(1, 'Echo', [12], 12)])
            v = b'\x0c'+struct.pack('<d', 1.25)
            host.sendall(call(1, 1, v))
            self.assertEqual(receive(host), (4, 1, b'\x01'+v))
            self.close(host, process)
        for ty, v in [(2, b'\x02\x01'), (11, b'\x0b\xff'), (9, b'\x09\x00'), (9, b'\x09\x01\x01\x00x')]:
            with self.subTest(ty=ty, value=v), peer('def Echo(v): return v\n') as (host, process, _):
                self.configure(host, [contract(1, 'Echo', [ty], ty)])
                host.sendall(call(1, 1, v))
                self.assertEqual(receive(host), (4, 1, b'\x01'+v))
                self.close(host, process)

    def test_foreign_error_and_ungranted_callback(self):
        with peer('def Bad(): return nexa.Forbidden()\ndef Wrong(): return True\ndef Fine(): return 42\n') as (host, process, _):
            self.configure(host, [contract(1, 'Bad', [], 1), contract(2, 'Wrong', [], 1), contract(3, 'Fine', [], 1)])
            for call_id, sym in [(1,1),(3,2)]:
                host.sendall(call(call_id, sym))
                self.assertEqual(receive(host)[:2], (7, call_id))
            host.sendall(call(5, 3))
            self.assertEqual(receive(host), (4, 5, b'\x01'+integer(42)))
            self.close(host, process)

    def test_reject_undeclared_export_and_wrong_types(self):
        for request in [call(1, 9, integer(1)), call(1, 1, b'\x02\x01'), call(2, 1, integer(1))]:
            with self.subTest(request=request), peer('def Echo(v): return v\n') as (host, process, _):
                self.configure(host, [contract(1, 'Echo', [1], 1)])
                host.sendall(request)
                self.assertNotEqual(process.wait(timeout=3), 0)
                self.assertEqual(host.recv(1), b'')

    def test_unsupported_configuration_before_module_execution(self):
        for declaration in [contract(1, 'Echo', [255], 255)]:
            with self.subTest(declaration=declaration), peer('from pathlib import Path\nPath(__file__+".ran").touch()\ndef Echo(v): return v\n') as (host, process, path):
                self.configure(host, [declaration])
                self.assertNotEqual(process.wait(timeout=3), 0)
                self.assertFalse(Path(str(path)+'.ran').exists())

    def test_aggregate_roundtrip_and_mutation(self):
        # Struct { fixed: byte[2], list: int[], fields: map[string, ?int], pair: (bool, error) }
        ty = record_type('Example', [('fixed', b'\x04\x02\x00\x0b'), ('list', b'\x05\x01'),
                                    ('fields', b'\x06\x03\x07\x01'), ('pair', b'\x0a\x02\x00\x02\x09')])
        before = (collection(b'\x01', b'\x02') + collection(integer(9)[1:]) +
                  collection(string('a')[1:] + b'\0', string('z')[1:] + b'\1' + integer(3)[1:]) +
                  collection(b'\x01', b'\0'))
        after = (collection(b'\x01', b'\x02') + collection(integer(9)[1:], integer(42)[1:]) +
                 collection(string('a')[1:] + b'\1' + integer(7)[1:], string('z')[1:] + b'\0') +
                 collection(b'\x01', b'\0'))
        source = ("def Echo(v):\n assert v['fixed']==[1,2] and v['pair']==(True,None)\n"
                  " assert v['fields']=={'a':(), 'z':(3,)}\n v['list'].append(42)\n"
                  " v['fields']={'z':(), 'a':(7,)}\n return v\n")
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1, 'Echo', [ty], ty)])
            host.sendall(call(1, 1, ty + struct.pack('<H', 4) + before))
            self.assertEqual(receive(host), (4, 1, b'\1' + ty + struct.pack('<H', 4) + after))
            self.close(host, process)

    def test_direct_and_null_reference_roundtrip(self):
        with peer('def Echo(v): return v\n') as (host, process, _):
            self.configure(host, [contract(1, 'Echo', [26], 26)])
            for call_id, handle in [(1, 257), (3, None)]:
                value = b'\x1a' + ref(handle)
                host.sendall(call(call_id, 1, value))
                self.assertEqual(receive(host), (4, call_id, b'\1' + value))
            self.close(host, process)

    def test_typed_reference_descriptors(self):
        version = struct.pack('<QQ', 1, 0)
        types = [b'\x0d\x00' + name_bytes('Context') + version,
                 b'\x0e\x01' + name_bytes('app/worker') + name_bytes('Work') + version,
                 b'\x0f\x01\x01\x00\x01\x07\x1a',
                 b'\x12' + record_type('Instance', [('value', 1)])]
        types += [bytes([tag]) for tag in (16, 17, *range(26, 34))]
        source = '\n'.join(f'def Echo{i}(v): return v' for i in range(len(types)))
        with peer(source) as (host, process, _):
            self.configure(host, [contract(i+1, f'Echo{i}', [ty], ty) for i, ty in enumerate(types)])
            for i, ty in enumerate(types):
                value = ty + ref(i+1)
                host.sendall(call(i*2+1, i+1, value))
                self.assertEqual(receive(host), (4, i*2+1, b'\1' + value))
            self.close(host, process)

    def test_nested_reference_callback_and_result(self):
        # The type and value layouts follow the Rust NBP nested grant test.
        ty = b'\x0a\x02\x00' + record_type('Nested', [('data', b'\x06\x0b\x07\x04\x02\x00\x1a')]) + b'\x01'
        def value(handle):
            data = collection(b'\x01\x01' + collection(ref(handle), ref(None)))
            return ty + collection(collection(data), integer(42)[1:])
        source = ('async def Outer(v):\n assert v[0]["data"][1][0][1] is None\n'
                  ' return await nexa.Echo(v)\n')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1, 'Outer', [ty], ty, True)], [contract(2, 'Echo', [ty], ty, True)])
            host.sendall(call(1, 1, value(1)))
            self.assertEqual(receive(host), (5, 2, ix(1) + symbol(2) + ix(1) + value(1)))
            host.sendall(frame(6, 2, b'\1' + value(2)))
            self.assertEqual(receive(host), (4, 1, b'\1' + value(2)))
            self.close(host, process)

    def test_reference_scope_and_forgery(self):
        source = ('saved=None\ndef Save(v):\n global saved\n saved=v\n return v\n'
                  'def Stale(): return saved\ndef Forged(v): return type(v)()\n'
                  'def WrongType(v): return v\n')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1, 'Save', [26], 26), contract(2, 'Stale', [], 26),
                                  contract(3, 'Forged', [26], 26), contract(4, 'WrongType', [26], 27)])
            host.sendall(call(1, 1, b'\x1a' + ref(1)))
            self.assertEqual(receive(host), (4, 1, b'\1\x1a' + ref(1)))
            for call_id, sym, args in [(3, 2, []), (5, 3, [b'\x1a' + ref(2)]), (7, 4, [b'\x1a' + ref(3)])]:
                host.sendall(call(call_id, sym, *args))
                self.assertEqual(receive(host)[:2], (7, call_id))
            self.close(host, process)

    def test_nested_call_cannot_use_parent_reference(self):
        source = ('saved=None\ndef Outer(v):\n global saved\n saved=v\n nexa.Wait()\n return v\n'
                  'def Inner(): return saved\n')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1, 'Outer', [26], 26), contract(2, 'Inner', [], 26)],
                           [contract(3, 'Wait', [], 0)])
            value = b'\x1a' + ref(1)
            host.sendall(call(1, 1, value))
            self.assertEqual(receive(host), (5, 2, ix(1) + symbol(3) + ix(0)))
            host.sendall(call(3, 2))
            self.assertEqual(receive(host)[:2], (7, 3))
            host.sendall(frame(6, 2, b'\0'))
            self.assertEqual(receive(host), (4, 1, b'\1' + value))
            self.close(host, process)

    def test_invalid_aggregate_and_reference_messages(self):
        for ty, value in [(b'\x04\x02\x00\x0b', b'\x04\x02\x00\x0b' + collection(b'\x01')),
                          (b'\x06\x0b\x0b', b'\x06\x0b\x0b' + collection(b'\x02\x01', b'\x01\x01')),
                          (b'\x06\x0b\x0b', b'\x06\x0b\x0b' + collection(b'\x01\x01', b'\x01\x02')),
                          (26, b'\x1a' + ref(0)), (26, b'\x1b' + ref(1))]:
            with self.subTest(ty=ty,value=value), peer('def Echo(v): return v\n') as (host, process, _):
                self.configure(host, [contract(1, 'Echo', [ty], ty)])
                host.sendall(call(1, 1, value))
                self.assertNotEqual(process.wait(timeout=3), 0)
                self.assertEqual(host.recv(1), b'')

    def test_optional_null_reference_and_enum(self):
        enum = b'\x13' + name_bytes('Choice') + b'\x0b' + collection(name_bytes('One') + b'\x01', name_bytes('Two') + b'\x02')
        ty = b'\x0a\x02\x00\x07\x1a' + enum
        with peer('def Echo(v):\n assert v == ((None,), 2)\n return v\n') as (host, process, _):
            self.configure(host, [contract(1, 'Echo', [ty], ty)])
            value = ty + collection(b'\1\0', b'\2')
            host.sendall(call(1, 1, value))
            self.assertEqual(receive(host), (4, 1, b'\1' + value))
            self.close(host, process)

    def test_async_export_and_sync_export(self):
        source = 'import asyncio\nasync def Add(a,b):\n await asyncio.sleep(0.01)\n return a+b\ndef Sync(): return 7\n'
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1, 'Add', [1,1], 1, True), contract(2, 'Sync', [], 1)])
            host.sendall(call(1, 1, integer(20), integer(22)) + call(3, 2))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(42)))
            self.assertEqual(receive(host), (4, 3, b'\x01'+integer(7)))
            self.close(host, process)

    def test_async_callback_and_nested_async_call(self):
        source = ('import asyncio\nasync def Outer(a): return (await nexa.Double(a))+1\n'
                  'async def Inner(a):\n await asyncio.sleep(0)\n return a*2\n')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1, 'Outer', [1], 1, True), contract(2, 'Inner', [1], 1, True)],
                           [contract(3, 'Double', [1], 1, True)])
            host.sendall(call(1, 1, integer(20)))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(3)+ix(1)+integer(20)))
            host.sendall(call(3, 2, integer(20)))
            self.assertEqual(receive(host), (4, 3, b'\x01'+integer(40)))
            host.sendall(frame(6, 2, b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(41)))
            self.close(host, process)

    def test_async_parent_sync_callback(self):
        with peer('async def Outer(a): return nexa.Double(a)\n') as (host, process, _):
            self.configure(host, [contract(1, 'Outer', [1], 1, True)], [contract(2, 'Double', [1], 1)])
            host.sendall(call(1, 1, integer(21)))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(1)+integer(21)))
            host.sendall(frame(6, 2, b'\x01'+integer(42)))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(42)))
            self.close(host, process)

    def test_async_export_mode_mismatch(self):
        for source, asynchronous in [('def F(): return 42\n', True), ('async def F(): return 42\n', False)]:
            with self.subTest(asynchronous=asynchronous), peer(source) as (host, process, _):
                self.configure(host, [contract(1, 'F', [], 1, asynchronous)])
                self.assertNotEqual(process.wait(timeout=3), 0)
                self.assertEqual(host.recv(1), b'')

    def test_async_callback_forbidden_under_sync_parent(self):
        with peer('import asyncio\ndef F(): return asyncio.run(nexa.Wait())\n') as (host, process, _):
            self.configure(host, [contract(1, 'F', [], 1)], [contract(2, 'Wait', [], 1, True)])
            host.sendall(call(1, 1))
            self.assertEqual(receive(host)[:2], (7, 1))
            self.close(host, process)

    def test_async_error_and_callback_error(self):
        source = ('async def F(): raise RuntimeError("failed")\n'
                  'async def G():\n try: return await nexa.Wait()\n except RuntimeError: return 42\n')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1, 'F', [], 1, True), contract(2, 'G', [], 1, True)],
                           [contract(3, 'Wait', [], 1, True)])
            host.sendall(call(1, 1))
            self.assertEqual(receive(host)[:2], (7, 1))
            host.sendall(call(3, 2))
            self.assertEqual(receive(host), (5, 2, ix(3)+symbol(3)+ix(0)))
            host.sendall(frame(7, 2, ix(4)+b'fail'))
            self.assertEqual(receive(host), (4, 3, b'\x01'+integer(42)))
            self.close(host, process)

    def test_async_callback_cannot_outlive_parent(self):
        source = ('saved = None\nasync def F():\n global saved\n saved = nexa.Wait()\n return 1\n'
                  'async def G(): return await saved\n')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1, 'F', [], 1, True), contract(2, 'G', [], 1, True)],
                           [contract(3, 'Wait', [], 1, True)])
            host.sendall(call(1, 1))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(1)))
            host.sendall(call(3, 2))
            self.assertEqual(receive(host)[:2], (7, 3))
            self.close(host, process)

    def test_async_self_cancellation_and_foreign_thread_callback(self):
        source = ('import asyncio\nasync def F(): raise asyncio.CancelledError()\n'
                  'async def G(): return await asyncio.to_thread(nexa.Sync)\n'
                  'def H(): return 42\n')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1, 'F', [], 1, True), contract(2, 'G', [], 1, True),
                                  contract(3, 'H', [], 1)], [contract(4, 'Sync', [], 1)])
            for call_id, sym in [(1, 1), (3, 2)]:
                host.sendall(call(call_id, sym))
                self.assertEqual(receive(host)[:2], (7, call_id))
            host.sendall(call(5, 3))
            self.assertEqual(receive(host), (4, 5, b'\x01'+integer(42)))
            self.close(host, process)

    def test_async_cancel_cannot_return_stale_reply(self):
        source = ('async def F():\n try: return await nexa.Wait()\n'
                  ' except BaseException: return 42\n')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1, 'F', [], 1, True)], [contract(2, 'Wait', [], 1, True)])
            host.sendall(call(1, 1))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(8, 1))
            self.assertEqual(process.wait(timeout=3), 0)
            self.assertEqual(host.recv(1), b'')

    def test_cancel_during_callback_closes_without_stale_reply(self):
        with peer('def Outer(): return nexa.Wait()\n') as (host, process, _):
            self.configure(host, [contract(1, 'Outer', [], 1)], [contract(2, 'Wait', [], 1)])
            host.sendall(call(1, 1))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(8, 1))
            self.assertEqual(process.wait(timeout=3), 0)
            self.assertEqual(host.recv(1), b'')

    def test_replay_rejected(self):
        with peer('def F(): return 42\n') as (host, process, _):
            self.configure(host, [contract(1, 'F', [], 1)])
            host.sendall(call(1, 1))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(42)))
            host.sendall(call(1, 1))
            self.assertNotEqual(process.wait(timeout=3), 0)

    def test_malformed_header_rejected(self):
        for header in [b'\x02\x22\x00\x00\x0b\x00', b'\x02\x23\x01\x00\x80\x00\x0b\x00']:
            with self.subTest(header=header), peer('') as (host, process, _):
                host.sendall(header)
                self.assertNotEqual(process.wait(timeout=3), 0)


    def test_explicit_release_and_alias_invalidation(self):
        with peer("def Drop(v):\n nexa_release_reference(v[0])\n try: nexa_release_reference(v[1])\n except ValueError: return 42\n raise AssertionError('duplicate release accepted')\ndef Return(v):\n nexa_release_reference(v)\n return v\n") as (host, process, _):
            ty=b'\x0a\x02\x00\x1a\x1a'
            self.configure(host,[contract(1,'Drop',[ty],1),contract(2,'Return',[26],26)])
            host.sendall(call(1,1,ty+collection(ref(257),ref(257))))
            self.assertEqual(receive(host),(9,0,ix(257)))
            self.assertEqual(receive(host),(4,1,b'\1'+integer(42)))
            host.sendall(call(3,2,b'\x1a'+ref(258)))
            self.assertEqual(receive(host),(9,0,ix(258)))
            self.assertEqual(receive(host)[:2],(7,3))
            host.sendall(call(5,2,b'\x1a'+ref(None)))
            self.assertEqual(receive(host)[:2],(7,5))
            self.close(host,process)

    def test_explicit_release_nested_scope(self):
        with peer('saved=None\ndef Outer(v):\n global saved\n saved=v\n nexa.Wait()\n nexa_release_reference(v)\ndef Inner(): nexa_release_reference(saved)\n') as (host, process, _):
            self.configure(host,[contract(1,'Outer',[26],0),contract(2,'Inner',[],0)],[contract(3,'Wait',[],0)])
            host.sendall(call(1,1,b'\x1a'+ref(1)))
            self.assertEqual(receive(host),(5,2,ix(1)+symbol(3)+ix(0)))
            host.sendall(call(3,2))
            self.assertEqual(receive(host)[:2],(7,3))
            host.sendall(frame(6,2,b'\0'))
            self.assertEqual(receive(host),(9,0,ix(1)))
            self.assertEqual(receive(host),(4,1,b'\0'))
            host.sendall(call(5,2))
            self.assertEqual(receive(host)[:2],(7,5))
            self.close(host,process)

    def test_explicit_release_async_callback_result(self):
        with peer('async def Drop(v):\n r=await nexa.Echo(v)\n nexa_release_reference(r)\n return v\n') as (host, process, _):
            self.configure(host,[contract(1,'Drop',[26],26,True)],[contract(2,'Echo',[26],26,True)])
            value=b'\x1a'+ref(1)
            host.sendall(call(1,1,value))
            self.assertEqual(receive(host),(5,2,ix(1)+symbol(2)+ix(1)+value))
            host.sendall(frame(6,2,b'\1\x1a'+ref(2)))
            self.assertEqual(receive(host),(9,0,ix(2)))
            self.assertEqual(receive(host),(4,1,b'\1'+value))
            self.close(host,process)

    def test_explicit_release_reissued_handle_rejected(self):
        with peer('def Drop(v):\n nexa_release_reference(v)\n return nexa.Echo()\n') as (host, process, _):
            self.configure(host,[contract(1,'Drop',[26],26)],[contract(2,'Echo',[],26)])
            value=b'\x1a'+ref(1)
            host.sendall(call(1,1,value))
            self.assertEqual(receive(host),(9,0,ix(1)))
            self.assertEqual(receive(host),(5,2,ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(6,2,b'\1'+value))
            self.assertNotEqual(process.wait(timeout=3),0)
            self.assertEqual(host.recv(1),b'')


    def test_extended_float_roundtrip_and_invalid_results(self):
        for ty, width, exponent in EXTENDED_FORMATS:
            with self.subTest(ty=ty), peer('def Echo(v): return v\ndef Bad(v): return b""\ndef BadBits(v): return bytes(len(v)-1)+b"\\x80"\n') as (host, process, _):
                self.configure(host, [contract(1,'Echo',[ty],ty), contract(2,'Bad',[ty],ty), contract(3,'BadBits',[ty],ty)])
                valid, _ = float_patterns(width, exponent)
                for i, raw in enumerate(valid):
                    value = bytes([ty]) + raw
                    host.sendall(call(2*i+1, 1, value))
                    self.assertEqual(receive(host), (4, 2*i+1, b'\1'+value))
                for identity, sym in [(17,2),(19,3)]:
                    host.sendall(call(identity, sym, bytes([ty])+valid[0]))
                    self.assertEqual(receive(host)[:2], (7, identity))
                host.sendall(call(21, 1, bytes([ty])+valid[-1]))
                self.assertEqual(receive(host), (4, 21, b'\1'+bytes([ty])+valid[-1]))
                self.close(host, process)

    def test_extended_float_invalid_input(self):
        for ty, width, exponent in EXTENDED_FORMATS:
            _, invalid = float_patterns(width, exponent)
            for raw in invalid + [bytes(width-1)]:
                with self.subTest(ty=ty, raw=raw), peer('def Echo(v): return v\ndef Bad(v): return b""\ndef BadBits(v): return bytes(len(v)-1)+b"\\x80"\n') as (host, process, _):
                    self.configure(host, [contract(1,'Echo',[ty],ty)])
                    host.sendall(call(1, 1, bytes([ty])+raw))
                    self.assertNotEqual(process.wait(timeout=5), 0)
                    self.assertEqual(host.recv(1), b'')

    def test_extended_float_nested_async_callback(self):
        # Tuple of all six float widths inside a slice, passed both ways.
        types = bytes(ty for ty, _, _ in EXTENDED_FORMATS)
        ty = b'\x05\x0a\x06\x00' + types
        raw = collection(collection(*(float_patterns(w,e)[0][-1] for _,w,e in EXTENDED_FORMATS)))
        value = ty + raw
        with peer('async def Outer(v): return await nexa.Echo(v)\n') as (host, process, _):
            self.configure(host, [contract(1,'Outer',[ty],ty,True)], [contract(2,'Echo',[ty],ty,True)])
            host.sendall(call(1, 1, value))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(1)+value))
            host.sendall(frame(6, 2, b'\1'+value))
            self.assertEqual(receive(host), (4, 1, b'\1'+value))
            self.close(host, process)


if __name__ == '__main__':
    unittest.main()
