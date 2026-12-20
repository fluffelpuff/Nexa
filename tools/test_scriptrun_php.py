#!/usr/bin/env python3
"""Exercise the PHP NBP peer over a private inherited Unix socket."""
import contextlib
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import unittest
from test_scriptrun_python import HELLO, ix, symbol, contract, configuration, frame, integer, string, call, read_exact, receive, name_bytes, record_type, collection, ref, EXTENDED_FORMATS, float_patterns

ADAPTER = Path(__file__).resolve().parents[1] / 'src/bridge/adapters/php.php'
PHP = shutil.which('php')


@contextlib.contextmanager
def peer(source):
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / 'foreign.php'
        path.write_text("<?php\ndeclare(strict_types=1);\n" + source, encoding='utf-8')
        host, child = socket.socketpair()
        with host, child:
            host.settimeout(3)
            with subprocess.Popen([PHP, str(ADAPTER), str(child.fileno()), str(path)],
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


@unittest.skipUnless(PHP and sys.platform != 'win32', 'PHP and Unix inherited descriptor required')
class PHPAdapterTests(unittest.TestCase):
    def configure(self, host, functions, callbacks=()):
        host.sendall(frame(2, 0, configuration(functions, callbacks)))

    def close(self, host, process):
        host.sendall(frame(10, 0))
        self.assertEqual(process.wait(timeout=3), 0)

    def test_typed_calls_exact_int64_and_multiple_frames(self):
        with peer('return ["Add" => fn($a,$b) => $a+$b];') as (host, process, _):
            self.configure(host, [contract(1, 'Add', [1,1], 1)])
            host.sendall(call(1, 1, integer(2**63-2), integer(1)) + call(257, 1, integer(-2**63), integer(0)))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(2**63-1)))
            self.assertEqual(receive(host), (4, 257, b'\x01'+integer(-2**63)))
            self.close(host, process)

    def test_callback_and_nested_call(self):
        with peer('return ["Outer" => fn($a) => $nexa["Double"]($a)+1, "Inner" => fn($a) => $a*2];') as (host, process, _):
            self.configure(host, [contract(1, 'Outer', [1], 1), contract(2, 'Inner', [1], 1)], [contract(3, 'Double', [1], 1)])
            host.sendall(call(1, 1, integer(20)))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(3)+ix(1)+integer(20)))
            host.sendall(call(3, 2, integer(20)))
            self.assertEqual(receive(host), (4, 3, b'\x01'+integer(40)))
            host.sendall(frame(6, 2, b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(41)))
            self.close(host, process)

    def test_void_callback_unicode(self):
        with peer('return ["Log" => function($s) use ($nexa) { $nexa["Print"]($s); }];') as (host, process, _):
            self.configure(host, [contract(1, 'Log', [3], 0)], [contract(2, 'Print', [3], 0)])
            host.sendall(call(1, 1, string('\ufeffGrüße 😃')))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(1)+string('\ufeffGrüße 😃')))
            host.sendall(frame(6, 2, b'\x00'))
            self.assertEqual(receive(host), (4, 1, b'\x00'))
            self.close(host, process)

    def test_scalar_values(self):
        for ty, value in [(2,b'\x02\x01'), (11,b'\x0b\xff'), (9,b'\x09\x00'), (9,b'\x09\x01\x01\x00x'), (12,b'\x0c'+struct.pack('<d',1.25)), (3,string('é'))]:
            with self.subTest(ty=ty), peer('return ["Echo" => fn($v) => $v];') as (host, process, _):
                self.configure(host, [contract(1, 'Echo', [ty], ty)])
                host.sendall(call(1, 1, value))
                self.assertEqual(receive(host), (4, 1, b'\x01'+value))
                self.close(host, process)

    def test_foreign_error_and_ungranted_callback(self):
        with peer('return ["Bad" => fn() => $nexa["Forbidden"](), "Wrong" => fn() => "42", "Fine" => fn() => 42];') as (host, process, _):
            self.configure(host, [contract(1,'Bad',[],1), contract(2,'Wrong',[],1), contract(3,'Fine',[],1)])
            for call_id, sym in [(1,1),(3,2)]:
                host.sendall(call(call_id, sym))
                self.assertEqual(receive(host)[:2], (7, call_id))
            host.sendall(call(5, 3))
            self.assertEqual(receive(host), (4, 5, b'\x01'+integer(42)))
            self.close(host, process)

    def test_callback_error_is_recoverable(self):
        with peer('return ["F" => function() use ($nexa) { try { return $nexa["Fail"](); } catch (\\Throwable $e) { return 7; } }];') as (host, process, _):
            self.configure(host, [contract(1,'F',[],1)], [contract(2,'Fail',[],1)])
            host.sendall(call(1, 1))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(7, 2, ix(4)+b'fail'))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(7)))
            self.close(host, process)

    def test_reject_undeclared_export_and_wrong_types(self):
        for request in [call(1,9,integer(1)), call(1,1,b'\x02\x01'), call(2,1,integer(1))]:
            with self.subTest(request=request), peer('return ["Echo" => fn($v) => $v];') as (host, process, _):
                self.configure(host, [contract(1,'Echo',[1],1)])
                host.sendall(request)
                self.assertNotEqual(process.wait(timeout=3), 0)
                self.assertEqual(host.recv(1), b'')

    def test_unsupported_configuration_before_module_execution(self):
        for declaration in [contract(1,'Echo',[255],255), contract(1,'Echo\n',[1],1)]:
            with self.subTest(declaration=declaration), peer('file_put_contents(__FILE__.".ran", ""); return ["Echo" => fn($v) => $v];') as (host, process, path):
                self.configure(host, [declaration])
                self.assertNotEqual(process.wait(timeout=3), 0)
                self.assertFalse(Path(str(path)+'.ran').exists())

    def test_cancel_during_callback_even_if_foreign_catches(self):
        with peer('return ["F" => function() use ($nexa) { try { return $nexa["Wait"](); } catch (\\Throwable $e) { return 9; } }];') as (host, process, _):
            self.configure(host, [contract(1,'F',[],1)], [contract(2,'Wait',[],1)])
            host.sendall(call(1, 1))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(8, 1))
            self.assertEqual(process.wait(timeout=3), 0)
            self.assertEqual(host.recv(1), b'')

    def test_replay_rejected(self):
        with peer('return ["F" => fn() => 42];') as (host, process, _):
            self.configure(host, [contract(1,'F',[],1)])
            host.sendall(call(1, 1))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(42)))
            host.sendall(call(1, 1))
            self.assertNotEqual(process.wait(timeout=3), 0)

    def test_malformed_header_rejected(self):
        for header in [b'\x02\x22\x00\x00\x0b\x00', b'\x02\x23\x01\x00\x80\x00\x0b\x00']:
            with self.subTest(header=header), peer('') as (host, process, _):
                host.sendall(header)
                self.assertNotEqual(process.wait(timeout=3), 0)

    def test_invalid_export_signature(self):
        for source in ['return ["F" => function() { yield 42; }];', 'return ["F" => fn($a) => $a];', 'return ["F" => "strlen"];']:
            with self.subTest(source=source), peer(source) as (host, process, _):
                self.configure(host, [contract(1,'F',[],1)])
                self.assertNotEqual(process.wait(timeout=3), 0)

    def test_malformed_callback_reply_is_fatal(self):
        with peer('return ["F" => function() use ($nexa) { try { return $nexa["Wait"](); } catch (\\Throwable $e) { return 9; } }];') as (host, process, _):
            self.configure(host, [contract(1,'F',[],1)], [contract(2,'Wait',[],1)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(6,2,b'\x01\x02\x01'))
            self.assertNotEqual(process.wait(timeout=3), 0)
            self.assertEqual(host.recv(1), b'')


    def test_uint64_call_ids(self):
        with peer('return ["F" => fn() => 42];') as (host, process, _):
            self.configure(host, [contract(1, 'F', [], 1)])
            for call_id in (2**63-1, 2**63+1, 2**64-1):
                body = symbol(1)+ix(0)
                host.sendall(b'\x03'+ix(len(body))+b'\x24'+struct.pack('<Q', call_id)+body)
                self.assertEqual(receive(host), (4, call_id, b'\x01'+integer(42)))
            self.close(host, process)

    def test_noncanonical_values(self):
        for ty, value in [(2,b'\x02\x02'), (3,b'\x03\x01\x00\xff'), (12,b'\x0c'+struct.pack('<d',-0.0)), (12,b'\x0c'+struct.pack('<d',float('inf')))]:
            with self.subTest(ty=ty,value=value), peer('return ["Echo" => fn($v) => $v];') as (host, process, _):
                self.configure(host, [contract(1, 'Echo', [ty], ty)])
                host.sendall(call(1,1,value))
                self.assertNotEqual(process.wait(timeout=3), 0)
                self.assertEqual(host.recv(1), b'')

    def test_async_and_sync_exports(self):
        source = 'return ["Add" => function($a,$b) { yield from []; return $a+$b; }, "Sync" => fn() => 7];'
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'Add',[1,1],1,True), contract(2,'Sync',[],1)])
            host.sendall(call(1,1,integer(20),integer(22)) + call(3,2))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(42)))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(7)))
            self.close(host, process)

    def test_async_callback_and_nested_async_call(self):
        source = '''return ["Outer" => function($a) use ($nexa) {
            return (yield from $nexa["Double"]($a))+1;
        }, "Inner" => function($a) use ($nexa) { return yield from $nexa["Double"]($a); }];'''
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'Outer',[1],1,True), contract(2,'Inner',[1],1,True)],
                           [contract(3,'Double',[1],1,True)])
            host.sendall(call(1,1,integer(20)))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(3)+ix(1)+integer(20)))
            host.sendall(call(3,2,integer(20)))
            self.assertEqual(receive(host), (5,4,ix(3)+symbol(3)+ix(1)+integer(20)))
            host.sendall(frame(6,4,b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(40)))
            host.sendall(frame(6,2,b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(41)))
            self.close(host, process)

    def test_async_parent_sync_callback(self):
        source = 'return ["Outer" => function($a) use ($nexa) { yield from []; return $nexa["Double"]($a); }];'
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'Outer',[1],1,True)], [contract(2,'Double',[1],1)])
            host.sendall(call(1,1,integer(21)))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(1)+integer(21)))
            host.sendall(frame(6,2,b'\x01'+integer(42)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(42)))
            self.close(host, process)

    def test_sync_parent_nested_async_export(self):
        source = 'return ["Outer" => fn() => $nexa["Sync"](), "Inner" => function() use ($nexa) { return yield from $nexa["Wait"](); }];'
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'Outer',[],1), contract(2,'Inner',[],1,True)],
                           [contract(3,'Sync',[],1), contract(4,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(3)+ix(0)))
            host.sendall(call(3,2))
            self.assertEqual(receive(host), (5,4,ix(3)+symbol(4)+ix(0)))
            host.sendall(frame(6,4,b'\x01'+integer(41)))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(41)))
            host.sendall(frame(6,2,b'\x01'+integer(42)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(42)))
            self.close(host, process)

    def test_async_export_mode_mismatch(self):
        for source, asynchronous in [('return ["F" => fn() => 42];', True),
                                     ('return ["F" => function() { yield from []; return 42; }];', False)]:
            with self.subTest(asynchronous=asynchronous), peer(source) as (host, process, _):
                self.configure(host, [contract(1,'F',[],1,asynchronous)])
                self.assertNotEqual(process.wait(timeout=3), 0)
                self.assertEqual(host.recv(1), b'')

    def test_async_callback_forbidden_under_sync_parent(self):
        with peer('return ["F" => fn() => $nexa["Wait"]()];') as (host, process, _):
            self.configure(host, [contract(1,'F',[],1)], [contract(2,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host)[:2], (7,1))
            self.close(host, process)

    def test_async_errors_and_callback_error_recovery(self):
        source = r'''return ["F" => function() { yield from []; throw new \RuntimeException("failure"); },
        "G" => function() use ($nexa) {
            try { return yield from $nexa["Wait"](); } catch (\RuntimeException $e) { return 42; }
        }];'''
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'F',[],1,True), contract(2,'G',[],1,True)],
                           [contract(3,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host)[:2], (7,1))
            host.sendall(call(3,2))
            self.assertEqual(receive(host), (5,2,ix(3)+symbol(3)+ix(0)))
            host.sendall(frame(7,2,ix(4)+b'fail'))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(42)))
            self.close(host, process)

    def test_async_callback_cannot_outlive_parent(self):
        source = '''$saved = null;
        return ["F" => function() use ($nexa, &$saved) {
            $saved = $nexa["Wait"](); yield from []; return 1;
        }, "G" => function() use (&$saved) { return yield from $saved; }];'''
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'F',[],1,True), contract(2,'G',[],1,True)],
                           [contract(3,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(1)))
            host.sendall(call(3,2))
            self.assertEqual(receive(host)[:2], (7,3))
            self.close(host, process)

    def test_async_cancel_and_malformed_reply(self):
        source = r'return ["F" => function() use ($nexa) { try { return yield from $nexa["Wait"](); } catch (\Throwable $e) { return 42; } }];'
        for reply, status in [(frame(8,1), 0), (frame(10,0), 0), (frame(6,2,b'\x01\x02\x01'), 1)]:
            with self.subTest(reply=reply), peer(source) as (host, process, _):
                self.configure(host, [contract(1,'F',[],1,True)], [contract(2,'Wait',[],1,True)])
                host.sendall(call(1,1))
                self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(0)))
                host.sendall(reply)
                self.assertEqual(process.wait(timeout=3), status)
                self.assertEqual(host.recv(1), b'')

    def test_unsupported_suspension_and_foreign_fiber(self):
        source = r'''return ["F" => function() { yield 42; return 7; },
        "G" => function() use ($nexa) {
            yield from []; $fiber = new \Fiber(fn() => $nexa["Wait"]()); $fiber->start(); return 7;
        }, "H" => function() use ($nexa) {
            yield from []; $fiber = new \Fiber(fn() => $nexa["Sync"]()); $fiber->start(); return 7;
        }, "Fine" => fn() => 42];'''
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'F',[],1,True), contract(2,'G',[],1,True),
                                  contract(3,'H',[],1,True), contract(4,'Fine',[],1)],
                           [contract(5,'Wait',[],1,True), contract(6,'Sync',[],1)])
            for call_id, sym in [(1,1),(3,2),(5,3)]:
                host.sendall(call(call_id,sym))
                self.assertEqual(receive(host)[:2], (7,call_id))
            host.sendall(call(7,4))
            self.assertEqual(receive(host), (4,7,b'\x01'+integer(42)))
            self.close(host, process)

    def test_aggregate_roundtrip_and_mutation(self):
        ty = record_type('Example', [('fixed', b'\x04\x02\x00\x0b'), ('list', b'\x05\x01'),
                                    ('fields', b'\x06\x03\x07\x01'), ('pair', b'\x0a\x02\x00\x02\x09')])
        before = collection(collection(b'\x01', b'\x02'), collection(integer(9)[1:]),
                            collection(string('a')[1:]+b'\0', string('z')[1:]+b'\1'+integer(3)[1:]), collection(b'\1', b'\0'))
        after = collection(collection(b'\x01', b'\x02'), collection(integer(9)[1:], integer(42)[1:]),
                           collection(string('a')[1:]+b'\1'+integer(7)[1:], string('z')[1:]+b'\0'), collection(b'\1', b'\0'))
        source = r'''return ["Echo" => function($v) {
            if ($v['pair'] !== [true,null]) throw new \RuntimeException();
            $v['list'][] = 42; $v['fields'] = [['z',[]],['a',[7]]]; return $v;
        }];'''
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'Echo',[ty],ty)])
            host.sendall(call(1,1,ty+before))
            self.assertEqual(receive(host), (4,1,b'\1'+ty+after))
            self.close(host, process)

    def test_direct_and_null_reference_roundtrip(self):
        with peer('return ["Echo" => fn($v) => $v];') as (host, process, _):
            self.configure(host, [contract(1,'Echo',[26],26)])
            for call_id, body in [(1,ref(257)),(3,ref(None)),(5,b'\1\x24'+struct.pack('<Q',2**64-1))]:
                value = b'\x1a'+body
                host.sendall(call(call_id,1,value))
                self.assertEqual(receive(host), (4,call_id,b'\1'+value))
            self.close(host, process)

    def test_typed_reference_descriptors(self):
        version = struct.pack('<QQ',1,0)
        descriptors = [b'\x0d\x00'+name_bytes('Context')+version,
                       b'\x0e\x01'+name_bytes('app/worker')+name_bytes('Work')+version,
                       b'\x0f\x01\x01\x00\x01\x07\x1a', b'\x12'+record_type('Instance',[('value',1)])]
        descriptors += [bytes([tag]) for tag in (16,17,*range(26,34))]
        with peer('return ['+','.join(f'"Echo{i}" => fn($v) => $v' for i in range(len(descriptors)))+'];') as (host, process, _):
            self.configure(host, [contract(i+1,f'Echo{i}',[ty],ty) for i,ty in enumerate(descriptors)])
            for i,ty in enumerate(descriptors):
                value = ty+ref(i+1)
                host.sendall(call(i*2+1,i+1,value))
                self.assertEqual(receive(host),(4,i*2+1,b'\1'+value))
            self.close(host, process)

    def test_nested_reference_callback_and_result(self):
        ty = b'\x0a\x02\x00'+record_type('Nested',[('data',b'\x06\x0b\x07\x04\x02\x00\x1a')])+b'\x01'
        def value(handle):
            return ty+collection(collection(collection(b'\x01\x01'+collection(ref(handle),ref(None)))),integer(42)[1:])
        source = r'''return ["Outer" => function($v) use ($nexa) {
            if ($v[0]['data'][0][1][0][1] !== null) throw new \RuntimeException();
            return yield from $nexa['Echo']($v);
        }];'''
        with peer(source) as (host, process, _):
            self.configure(host,[contract(1,'Outer',[ty],ty,True)],[contract(2,'Echo',[ty],ty,True)])
            host.sendall(call(1,1,value(1)))
            self.assertEqual(receive(host),(5,2,ix(1)+symbol(2)+ix(1)+value(1)))
            host.sendall(frame(6,2,b'\1'+value(2)))
            self.assertEqual(receive(host),(4,1,b'\1'+value(2)))
            self.close(host, process)

    def test_reference_scope_and_forgery(self):
        source = r'''$saved = null; return ["Save" => function($v) use (&$saved) { $saved=$v; return $v; },
            "Stale" => function() use (&$saved) { return $saved; },
            "Forged" => fn($v) => new \NexaBridgePHP\Reference(), "WrongType" => fn($v) => $v,
            "Cloned" => fn($v) => clone $v];'''
        with peer(source) as (host,process,_):
            self.configure(host,[contract(1,'Save',[26],26),contract(2,'Stale',[],26),
                                 contract(3,'Forged',[26],26),contract(4,'WrongType',[26],27),contract(5,'Cloned',[26],26)])
            host.sendall(call(1,1,b'\x1a'+ref(1)))
            self.assertEqual(receive(host),(4,1,b'\1\x1a'+ref(1)))
            for call_id,sym,args in [(3,2,[]),(5,3,[b'\x1a'+ref(2)]),(7,4,[b'\x1a'+ref(3)]),(9,5,[b'\x1a'+ref(4)])]:
                host.sendall(call(call_id,sym,*args))
                self.assertEqual(receive(host)[:2],(7,call_id))
            self.close(host,process)

    def test_nested_call_cannot_use_parent_reference(self):
        source = '''$saved = null; return ["Outer" => function($v) use (&$saved,$nexa) {
            $saved=$v; $nexa['Wait'](); return $v;
        }, "Inner" => function() use (&$saved) { return $saved; }];'''
        with peer(source) as (host,process,_):
            self.configure(host,[contract(1,'Outer',[26],26),contract(2,'Inner',[],26)],[contract(3,'Wait',[],0)])
            value = b'\x1a'+ref(1)
            host.sendall(call(1,1,value))
            self.assertEqual(receive(host),(5,2,ix(1)+symbol(3)+ix(0)))
            host.sendall(call(3,2))
            self.assertEqual(receive(host)[:2],(7,3))
            host.sendall(frame(6,2,b'\0'))
            self.assertEqual(receive(host),(4,1,b'\1'+value))
            self.close(host,process)

    def test_invalid_aggregate_and_reference_messages(self):
        for ty,value in [(b'\x04\x02\x00\x0b', b'\x04\x02\x00\x0b'+collection(b'\x01')),
                         (b'\x06\x0b\x0b', b'\x06\x0b\x0b'+collection(b'\x02\x01',b'\x01\x01')),
                         (b'\x06\x0b\x0b', b'\x06\x0b\x0b'+collection(b'\x01\x01',b'\x01\x02')),
                         (26,b'\x1a'+ref(0)),(26,b'\x1b'+ref(1)),
                         (b'\x0a\x02\x00\x1a\x1b',b'\x0a\x02\x00\x1a\x1b'+collection(ref(1),ref(1)))]:
            with self.subTest(ty=ty,value=value),peer('return ["Echo" => fn($v) => $v];') as (host,process,_):
                self.configure(host,[contract(1,'Echo',[ty],ty)])
                host.sendall(call(1,1,value))
                self.assertNotEqual(process.wait(timeout=3),0)
                self.assertEqual(host.recv(1),b'')

    def test_optional_null_reference_and_enum(self):
        enum = b'\x13'+name_bytes('Choice')+b'\x0b'+collection(name_bytes('One')+b'\1',name_bytes('Two')+b'\2')
        ty = b'\x0a\x02\x00\x07\x1a'+enum
        with peer(r'return ["Echo" => function($v) { if ($v !== [[null],2]) throw new \RuntimeException(); return $v; }];') as (host,process,_):
            self.configure(host,[contract(1,'Echo',[ty],ty)])
            value = ty+collection(b'\1\0',b'\2')
            host.sendall(call(1,1,value))
            self.assertEqual(receive(host),(4,1,b'\1'+value))
            self.close(host,process)

    def test_map_key_types_order_and_reference_identity(self):
        ty = b'\x06\x03\x1a'
        keys = ['10','2','\ue000','\U00010000']
        value = ty+collection(*(string(k)[1:]+ref(1) for k in keys))
        source = r'''return ["Echo" => function($v) {
            if ($v[0][0] !== '10' || $v[1][0] !== '2' || $v[0][1] !== $v[3][1]) throw new \RuntimeException();
            return array_reverse($v);
        }, "BoolMap" => function($v) {
            if ($v !== [[false,1],[true,2]]) throw new \RuntimeException(); return array_reverse($v);
        }];'''
        bool_ty = b'\x06\x02\x0b'
        with peer(source) as (host,process,_):
            self.configure(host,[contract(1,'Echo',[ty],ty),contract(2,'BoolMap',[bool_ty],bool_ty)])
            host.sendall(call(1,1,value))
            self.assertEqual(receive(host),(4,1,b'\1'+value))
            bool_value = bool_ty+collection(b'\0\1',b'\1\2')
            host.sendall(call(3,2,bool_value))
            self.assertEqual(receive(host),(4,3,b'\1'+bool_value))
            self.close(host,process)

    def test_invalid_aggregate_results_and_type_depth(self):
        with peer('return ["Bad" => fn() => [1=>1], "Good" => fn() => [1], "Duplicate" => fn() => [[1,2],[1,3]]];') as (host,process,_):
            ty = b'\x05\x0b'
            self.configure(host,[contract(1,'Bad',[],ty),contract(2,'Good',[],ty),contract(3,'Duplicate',[],b'\x06\x0b\x0b')])
            host.sendall(call(1,1))
            self.assertEqual(receive(host)[:2],(7,1))
            host.sendall(call(3,2))
            self.assertEqual(receive(host),(4,3,b'\1'+ty+collection(b'\1')))
            host.sendall(call(5,3))
            self.assertEqual(receive(host)[:2],(7,5))
            self.close(host,process)
        with peer('return ["Echo" => fn($v) => $v];') as (host,process,_):
            self.configure(host,[contract(1,'Echo',[b'\x07'*64+b'\x01'],1)])
            self.assertNotEqual(process.wait(timeout=3),0)

    def test_explicit_release_and_alias_invalidation(self):
        with peer('return ["Drop" => function($v) use ($nexaReleaseReference) { $nexaReleaseReference($v[0]); try { $nexaReleaseReference($v[1]); } catch (\\ValueError $e) { return 42; } throw new \\RuntimeException(\'duplicate release accepted\'); }, "Return" => function($v) use ($nexaReleaseReference) { $nexaReleaseReference($v); return $v; }];') as (host, process, _):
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
        with peer('$saved=null; return ["Outer" => function($v) use (&$saved,$nexa,$nexaReleaseReference) { $saved=$v; $nexa["Wait"](); $nexaReleaseReference($v); }, "Inner" => function() use (&$saved,$nexaReleaseReference) { $nexaReleaseReference($saved); }];') as (host, process, _):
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
        with peer('return ["Drop" => function($v) use ($nexa,$nexaReleaseReference) { $r=yield from $nexa["Echo"]($v); $nexaReleaseReference($r); return $v; }];') as (host, process, _):
            self.configure(host,[contract(1,'Drop',[26],26,True)],[contract(2,'Echo',[26],26,True)])
            value=b'\x1a'+ref(1)
            host.sendall(call(1,1,value))
            self.assertEqual(receive(host),(5,2,ix(1)+symbol(2)+ix(1)+value))
            host.sendall(frame(6,2,b'\1\x1a'+ref(2)))
            self.assertEqual(receive(host),(9,0,ix(2)))
            self.assertEqual(receive(host),(4,1,b'\1'+value))
            self.close(host,process)

    def test_explicit_release_reissued_handle_rejected(self):
        with peer('return ["Drop" => function($v) use ($nexa,$nexaReleaseReference) { $nexaReleaseReference($v); return $nexa["Echo"](); }];') as (host, process, _):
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
            with self.subTest(ty=ty), peer('return ["Echo" => fn($v) => $v, "Bad" => fn($v) => "", "BadBits" => fn($v) => str_repeat("\\0", strlen($v)-1)."\\x80"];' ) as (host, process, _):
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
                with self.subTest(ty=ty, raw=raw), peer('return ["Echo" => fn($v) => $v, "Bad" => fn($v) => "", "BadBits" => fn($v) => str_repeat("\\0", strlen($v)-1)."\\x80"];' ) as (host, process, _):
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
        with peer('return ["Outer" => function($v) use ($nexa) { return yield from $nexa["Echo"]($v); }];' ) as (host, process, _):
            self.configure(host, [contract(1,'Outer',[ty],ty,True)], [contract(2,'Echo',[ty],ty,True)])
            host.sendall(call(1, 1, value))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(1)+value))
            host.sendall(frame(6, 2, b'\1'+value))
            self.assertEqual(receive(host), (4, 1, b'\1'+value))
            self.close(host, process)


if __name__ == '__main__':
    unittest.main()
