#!/usr/bin/env python3
"""Exercise the Node.js NBP peer over a private inherited Unix socket."""
import contextlib
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import unittest
from test_scriptrun_python import HELLO, ix, symbol, contract, configuration, frame, integer, string, call, read_exact, receive, name_bytes, record_type, collection, ref, EXTENDED_FORMATS, float_patterns

ADAPTER = Path(__file__).resolve().parents[1] / 'src/bridge/adapters/nodejs.cjs'
NODE = shutil.which('node')


@contextlib.contextmanager
def peer(source):
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / 'foreign.cjs'
        path.write_text(source, encoding='utf-8')
        host, child = socket.socketpair()
        with host, child:
            host.settimeout(3)
            with subprocess.Popen([NODE, str(ADAPTER), str(child.fileno()), str(path)],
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


@unittest.skipUnless(NODE and sys.platform != 'win32', 'Node.js and Unix inherited descriptor required')
class NodeAdapterTests(unittest.TestCase):
    def configure(self, host, functions, callbacks=()):
        host.sendall(frame(2, 0, configuration(functions, callbacks)))

    def close(self, host, process):
        host.sendall(frame(10, 0))
        self.assertEqual(process.wait(timeout=3), 0)

    def test_typed_calls_exact_int64_and_multiple_frames(self):
        with peer('exports.Add = (a,b) => a+b;') as (host, process, _):
            self.configure(host, [contract(1, 'Add', [1,1], 1)])
            host.sendall(call(1, 1, integer(2**63-2), integer(1)) + call(257, 1, integer(-2**63), integer(0)))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(2**63-1)))
            self.assertEqual(receive(host), (4, 257, b'\x01'+integer(-2**63)))
            self.close(host, process)

    def test_callback_and_nested_call(self):
        with peer('exports.Outer = a => nexa.Double(a)+1n; exports.Inner = a => a*2n;') as (host, process, _):
            self.configure(host, [contract(1, 'Outer', [1], 1), contract(2, 'Inner', [1], 1)], [contract(3, 'Double', [1], 1)])
            host.sendall(call(1, 1, integer(20)))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(3)+ix(1)+integer(20)))
            host.sendall(call(3, 2, integer(20)))
            self.assertEqual(receive(host), (4, 3, b'\x01'+integer(40)))
            host.sendall(frame(6, 2, b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(41)))
            self.close(host, process)

    def test_void_callback_unicode(self):
        with peer('exports.Log = s => { nexa.Print(s); };') as (host, process, _):
            self.configure(host, [contract(1, 'Log', [3], 0)], [contract(2, 'Print', [3], 0)])
            host.sendall(call(1, 1, string('\ufeffGrüße 😃')))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(1)+string('\ufeffGrüße 😃')))
            host.sendall(frame(6, 2, b'\x00'))
            self.assertEqual(receive(host), (4, 1, b'\x00'))
            self.close(host, process)

    def test_scalar_values(self):
        for ty, value in [(2,b'\x02\x01'), (11,b'\x0b\xff'), (9,b'\x09\x00'), (9,b'\x09\x01\x01\x00x'), (12,b'\x0c'+struct.pack('<d',1.25)), (3,string('é'))]:
            with self.subTest(ty=ty), peer('exports.Echo = v => v;') as (host, process, _):
                self.configure(host, [contract(1, 'Echo', [ty], ty)])
                host.sendall(call(1, 1, value))
                self.assertEqual(receive(host), (4, 1, b'\x01'+value))
                self.close(host, process)

    def test_foreign_error_and_ungranted_callback(self):
        with peer('exports.Bad = () => nexa.Forbidden(); exports.Wrong = () => 42; exports.Fine = () => 42n;') as (host, process, _):
            self.configure(host, [contract(1,'Bad',[],1), contract(2,'Wrong',[],1), contract(3,'Fine',[],1)])
            for call_id, sym in [(1,1),(3,2)]:
                host.sendall(call(call_id, sym))
                self.assertEqual(receive(host)[:2], (7, call_id))
            host.sendall(call(5, 3))
            self.assertEqual(receive(host), (4, 5, b'\x01'+integer(42)))
            self.close(host, process)

    def test_callback_error_is_recoverable(self):
        with peer('exports.F = () => { try { return nexa.Fail(); } catch { return 7n; } };') as (host, process, _):
            self.configure(host, [contract(1,'F',[],1)], [contract(2,'Fail',[],1)])
            host.sendall(call(1, 1))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(7, 2, ix(4)+b'fail'))
            self.assertEqual(receive(host), (4, 1, b'\x01'+integer(7)))
            self.close(host, process)

    def test_reject_undeclared_export_and_wrong_types(self):
        for request in [call(1,9,integer(1)), call(1,1,b'\x02\x01'), call(2,1,integer(1))]:
            with self.subTest(request=request), peer('exports.Echo = v => v;') as (host, process, _):
                self.configure(host, [contract(1,'Echo',[1],1)])
                host.sendall(request)
                self.assertNotEqual(process.wait(timeout=3), 0)
                self.assertEqual(host.recv(1), b'')

    def test_unsupported_configuration_before_module_execution(self):
        for declaration in [contract(1,'Echo',[255],255), contract(1,'Echo',[1],1,2), contract(1,'Echo\n',[1],1)]:
            with self.subTest(declaration=declaration), peer('require("node:fs").writeFileSync(__filename+".ran", ""); exports.Echo = v => v;') as (host, process, path):
                self.configure(host, [declaration])
                self.assertNotEqual(process.wait(timeout=3), 0)
                self.assertFalse(Path(str(path)+'.ran').exists())

    def test_cancel_during_callback_even_if_foreign_catches(self):
        with peer('exports.F = () => { try { return nexa.Wait(); } catch { return 9n; } };') as (host, process, _):
            self.configure(host, [contract(1,'F',[],1)], [contract(2,'Wait',[],1)])
            host.sendall(call(1, 1))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(8, 1))
            self.assertEqual(process.wait(timeout=3), 0)
            self.assertEqual(host.recv(1), b'')

    def test_replay_rejected(self):
        with peer('exports.F = () => 42n;') as (host, process, _):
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
        for source in ['exports.F = async () => 42n;', 'exports.F = a => a;', 'module.exports = Object.create({F: () => 42n});']:
            with self.subTest(source=source), peer(source) as (host, process, _):
                self.configure(host, [contract(1,'F',[],1)])
                self.assertNotEqual(process.wait(timeout=3), 0)

    def test_malformed_callback_reply_is_fatal(self):
        with peer('exports.F = () => { try { return nexa.Wait(); } catch { return 9n; } };') as (host, process, _):
            self.configure(host, [contract(1,'F',[],1)], [contract(2,'Wait',[],1)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(6,2,b'\x01\x02\x01'))
            self.assertNotEqual(process.wait(timeout=3), 0)
            self.assertEqual(host.recv(1), b'')


    def test_async_and_sync_exports(self):
        source = ('exports.Add = async (a,b) => { await new Promise(r => setTimeout(r, 10)); return a+b; }; '
                  'exports.Sync = () => 7n;')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'Add',[1,1],1,True), contract(2,'Sync',[],1)])
            host.sendall(call(1,1,integer(20),integer(22))+call(3,2))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(42)))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(7)))
            self.close(host, process)

    def test_async_nested_callbacks(self):
        source = ('exports.Outer = async a => (await nexa.Double(a))+1n; '
                  'exports.Inner = async a => { await new Promise(r => setTimeout(r, 10)); return await nexa.Again(a); };')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'Outer',[1],1,True), contract(2,'Inner',[1],1,True)],
                           [contract(3,'Double',[1],1,True), contract(4,'Again',[1],1,True)])
            host.sendall(call(1,1,integer(20)))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(3)+ix(1)+integer(20)))
            host.sendall(call(3,2,integer(20)))
            self.assertEqual(receive(host), (5,4,ix(3)+symbol(4)+ix(1)+integer(20)))
            host.sendall(frame(6,4,b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(40)))
            host.sendall(frame(6,2,b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(41)))
            self.close(host, process)

    def test_async_callback_does_not_block_event_loop(self):
        source = ('exports.F = async () => { const p = nexa.Wait(); '
                  'setTimeout(() => require("node:fs").writeFileSync(__filename+".timer", ""), 10); return await p; };')
        with peer(source) as (host, process, path):
            self.configure(host, [contract(1,'F',[],1,True)], [contract(2,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(0)))
            marker = Path(str(path)+'.timer')
            deadline = time.monotonic()+2
            while not marker.exists() and time.monotonic() < deadline:
                time.sleep(0.01)
            self.assertTrue(marker.exists())
            host.sendall(frame(6,2,b'\x01'+integer(42)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(42)))
            self.close(host, process)

    def test_sync_callback_under_async_parent_and_nested_sync_call(self):
        source = 'exports.Outer = async a => nexa.Double(a)+1n; exports.Inner = a => a*2n;'
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'Outer',[1],1,True), contract(2,'Inner',[1],1)], [contract(3,'Double',[1],1)])
            host.sendall(call(1,1,integer(20)))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(3)+ix(1)+integer(20)))
            host.sendall(call(3,2,integer(20)))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(40)))
            host.sendall(frame(6,2,b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(41)))
            self.close(host, process)

    def test_async_nested_call_under_sync_callback_rejected(self):
        source = 'exports.Outer = () => nexa.Wait(); exports.Inner = async () => 1n;'
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'Outer',[],1), contract(2,'Inner',[],1,True)], [contract(3,'Wait',[],1)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(3)+ix(0)))
            host.sendall(call(3,2))
            self.assertEqual(receive(host)[:2], (7,3))
            host.sendall(frame(6,2,b'\x01'+integer(42)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(42)))
            host.sendall(call(5,2))
            self.assertEqual(receive(host), (4,5,b'\x01'+integer(1)))
            self.close(host, process)

    def test_async_contract_mode_mismatch_and_sync_parent(self):
        with peer('exports.F = () => 42n;') as (host, process, _):
            self.configure(host, [contract(1,'F',[],1,True)])
            self.assertNotEqual(process.wait(timeout=3), 0)
        with peer('exports.F = () => nexa.Wait(); exports.G = () => 42n;') as (host, process, _):
            self.configure(host, [contract(1,'F',[],1), contract(2,'G',[],1)], [contract(3,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host)[:2], (7,1))
            host.sendall(call(3,2))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(42)))
            self.close(host, process)

    def test_async_errors_and_callback_error(self):
        source = ('exports.F = async () => { throw Error("failed"); }; '
                  'exports.G = async () => { try { return await nexa.Wait(); } catch { return 42n; } };')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'F',[],1,True), contract(2,'G',[],1,True)], [contract(3,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host)[:2], (7,1))
            host.sendall(call(3,2))
            self.assertEqual(receive(host), (5,2,ix(3)+symbol(3)+ix(0)))
            host.sendall(frame(7,2,ix(4)+b'fail'))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(42)))
            self.close(host, process)

    def test_detached_callback_cannot_outlive_parent(self):
        with peer('exports.F = async () => { nexa.Wait(); return 1n; };') as (host, process, _):
            self.configure(host, [contract(1,'F',[],1,True)], [contract(2,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(0)))
            self.assertNotEqual(process.wait(timeout=3), 0)
            self.assertEqual(host.recv(1), b'')

    def test_late_callback_cannot_attach_to_next_call(self):
        source = ('let resume, late; exports.F = async () => { late = new Promise(r => { resume=r; }).then(async () => { '
                  'try { await nexa.Wait(); return 0n; } catch { return 42n; } }); return 1n; }; '
                  'exports.G = async () => { resume(); return await late; };')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'F',[],1,True), contract(2,'G',[],1,True)], [contract(3,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(1)))
            host.sendall(call(3,2))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(42)))
            self.close(host, process)

    def test_concurrent_callback_rejected_without_second_frame(self):
        source = ('exports.F = async () => { const first = nexa.Wait(); '
                  'try { await nexa.Wait(); } catch { return await first; } };')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'F',[],1,True)], [contract(2,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(6,2,b'\x01'+integer(42)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(42)))
            self.close(host, process)

    def test_async_cancel_and_invalid_reply_are_fatal_even_if_caught(self):
        source = 'exports.F = async () => { try { return await nexa.Wait(); } catch { return 42n; } };'
        for reply, status in [(frame(8,1),0), (frame(6,2,b'\x01\x02\x01'),1)]:
            with self.subTest(status=status), peer(source) as (host, process, _):
                self.configure(host, [contract(1,'F',[],1,True)], [contract(2,'Wait',[],1,True)])
                host.sendall(call(1,1))
                self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(0)))
                host.sendall(reply)
                self.assertEqual(process.wait(timeout=3), status)
                self.assertEqual(host.recv(1), b'')

    def test_aggregate_roundtrip_and_mutation(self):
        ty = record_type('Example', [('fixed', b'\x04\x02\x00\x0b'), ('list', b'\x05\x01'),
                                    ('fields', b'\x06\x03\x07\x01'), ('pair', b'\x0a\x02\x00\x02\x09')])
        before = collection(collection(b'\x01', b'\x02'), collection(integer(9)[1:]),
                            collection(string('a')[1:]+b'\0', string('z')[1:]+b'\1'+integer(3)[1:]), collection(b'\1', b'\0'))
        after = collection(collection(b'\x01', b'\x02'), collection(integer(9)[1:], integer(42)[1:]),
                           collection(string('a')[1:]+b'\1'+integer(7)[1:], string('z')[1:]+b'\0'), collection(b'\1', b'\0'))
        source = ('exports.Echo = v => { require("node:assert/strict").deepEqual(v.pair,[true,null]); '
                  'v.list.push(42n); v.fields = new Map([["z",[]],["a",[7n]]]); return v; };')
        with peer(source) as (host, process, _):
            self.configure(host, [contract(1,'Echo',[ty],ty)])
            host.sendall(call(1,1,ty+before))
            self.assertEqual(receive(host), (4,1,b'\1'+ty+after))
            self.close(host, process)

    def test_direct_and_null_reference_roundtrip(self):
        with peer('exports.Echo = v => v;') as (host, process, _):
            self.configure(host, [contract(1,'Echo',[26],26)])
            for call_id, handle in [(1,257),(3,None)]:
                value = b'\x1a'+ref(handle)
                host.sendall(call(call_id,1,value))
                self.assertEqual(receive(host), (4,call_id,b'\1'+value))
            self.close(host, process)

    def test_typed_reference_descriptors(self):
        version = struct.pack('<QQ',1,0)
        descriptors = [b'\x0d\x00'+name_bytes('Context')+version,
                       b'\x0e\x01'+name_bytes('app/worker')+name_bytes('Work')+version,
                       b'\x0f\x01\x01\x00\x01\x07\x1a', b'\x12'+record_type('Instance',[('value',1)])]
        descriptors += [bytes([tag]) for tag in (16,17,*range(26,34))]
        with peer(' '.join(f'exports.Echo{i} = v => v;' for i in range(len(descriptors)))) as (host, process, _):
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
        source = 'exports.Outer = async v => { if (v[0].data.get(1)[0][1] !== null) throw Error(); return await nexa.Echo(v); };'
        with peer(source) as (host, process, _):
            self.configure(host,[contract(1,'Outer',[ty],ty,True)],[contract(2,'Echo',[ty],ty,True)])
            host.sendall(call(1,1,value(1)))
            self.assertEqual(receive(host),(5,2,ix(1)+symbol(2)+ix(1)+value(1)))
            host.sendall(frame(6,2,b'\1'+value(2)))
            self.assertEqual(receive(host),(4,1,b'\1'+value(2)))
            self.close(host, process)

    def test_reference_scope_and_forgery(self):
        source = ('let saved; exports.Save = v => { saved=v; return v; }; exports.Stale = () => saved; '
                  'exports.Forged = v => new v.constructor(); exports.WrongType = v => v;')
        with peer(source) as (host,process,_):
            self.configure(host,[contract(1,'Save',[26],26),contract(2,'Stale',[],26),
                                 contract(3,'Forged',[26],26),contract(4,'WrongType',[26],27)])
            host.sendall(call(1,1,b'\x1a'+ref(1)))
            self.assertEqual(receive(host),(4,1,b'\1\x1a'+ref(1)))
            for call_id,sym,args in [(3,2,[]),(5,3,[b'\x1a'+ref(2)]),(7,4,[b'\x1a'+ref(3)])]:
                host.sendall(call(call_id,sym,*args))
                self.assertEqual(receive(host)[:2],(7,call_id))
            self.close(host,process)

    def test_nested_call_cannot_use_parent_reference(self):
        source = 'let saved; exports.Outer = v => { saved=v; nexa.Wait(); return v; }; exports.Inner = () => saved;'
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
            with self.subTest(ty=ty,value=value),peer('exports.Echo = v => v;') as (host,process,_):
                self.configure(host,[contract(1,'Echo',[ty],ty)])
                host.sendall(call(1,1,value))
                self.assertNotEqual(process.wait(timeout=3),0)
                self.assertEqual(host.recv(1),b'')

    def test_optional_null_reference_and_enum(self):
        enum = b'\x13'+name_bytes('Choice')+b'\x0b'+collection(name_bytes('One')+b'\1',name_bytes('Two')+b'\2')
        ty = b'\x0a\x02\x00\x07\x1a'+enum
        with peer('exports.Echo = v => { require("node:assert/strict").deepEqual(v,[[null],2]); return v; };') as (host,process,_):
            self.configure(host,[contract(1,'Echo',[ty],ty)])
            value = ty+collection(b'\1\0',b'\2')
            host.sendall(call(1,1,value))
            self.assertEqual(receive(host),(4,1,b'\1'+value))
            self.close(host,process)

    def test_unicode_map_order_and_reference_identity(self):
        ty = b'\x06\x03\x1a'
        value = ty+collection(string('\ue000')[1:]+ref(1),string('\U00010000')[1:]+ref(1))
        source = ('exports.Echo = v => { const entries = [...v]; '
                  'if (entries[0][1] !== entries[1][1]) throw Error(); return new Map(entries.reverse()); };')
        with peer(source) as (host,process,_):
            self.configure(host,[contract(1,'Echo',[ty],ty)])
            host.sendall(call(1,1,value))
            self.assertEqual(receive(host),(4,1,b'\1'+value))
            self.close(host,process)

    def test_invalid_aggregate_results_and_type_depth(self):
        with peer('exports.Bad = () => Array(1); exports.Good = () => [1];') as (host,process,_):
            ty = b'\x05\x0b'
            self.configure(host,[contract(1,'Bad',[],ty),contract(2,'Good',[],ty)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host)[:2],(7,1))
            host.sendall(call(3,2))
            self.assertEqual(receive(host),(4,3,b'\1'+ty+collection(b'\1')))
            self.close(host,process)
        with peer('exports.Echo = v => v;') as (host,process,_):
            self.configure(host,[contract(1,'Echo',[b'\x07'*64+b'\x01'],1)])
            self.assertNotEqual(process.wait(timeout=3),0)

    def test_explicit_release_and_alias_invalidation(self):
        with peer("exports.Drop = v => { nexa_release_reference(v[0]); try { nexa_release_reference(v[1]); } catch(e) { if(e instanceof TypeError) return 42n; throw e; } throw Error('duplicate release accepted'); }; exports.Return = v => { nexa_release_reference(v); return v; };") as (host, process, _):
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
        with peer('let saved; exports.Outer = v => { saved=v; nexa.Wait(); nexa_release_reference(v); }; exports.Inner = () => { nexa_release_reference(saved); };') as (host, process, _):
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
        with peer('exports.Drop = async v => { const r=await nexa.Echo(v); nexa_release_reference(r); return v; };') as (host, process, _):
            self.configure(host,[contract(1,'Drop',[26],26,True)],[contract(2,'Echo',[26],26,True)])
            value=b'\x1a'+ref(1)
            host.sendall(call(1,1,value))
            self.assertEqual(receive(host),(5,2,ix(1)+symbol(2)+ix(1)+value))
            host.sendall(frame(6,2,b'\1\x1a'+ref(2)))
            self.assertEqual(receive(host),(9,0,ix(2)))
            self.assertEqual(receive(host),(4,1,b'\1'+value))
            self.close(host,process)

    def test_explicit_release_reissued_handle_rejected(self):
        with peer('exports.Drop = v => { nexa_release_reference(v); return nexa.Echo(); };') as (host, process, _):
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
            with self.subTest(ty=ty), peer('exports.Echo = v => v; exports.Bad = v => Buffer.alloc(0); exports.BadBits = v => { const b=Buffer.alloc(v.length); b[b.length-1]=128; return b; };') as (host, process, _):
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
                with self.subTest(ty=ty, raw=raw), peer('exports.Echo = v => v; exports.Bad = v => Buffer.alloc(0); exports.BadBits = v => { const b=Buffer.alloc(v.length); b[b.length-1]=128; return b; };') as (host, process, _):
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
        with peer('exports.Outer = async v => await nexa.Echo(v);') as (host, process, _):
            self.configure(host, [contract(1,'Outer',[ty],ty,True)], [contract(2,'Echo',[ty],ty,True)])
            host.sendall(call(1, 1, value))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(1)+value))
            host.sendall(frame(6, 2, b'\1'+value))
            self.assertEqual(receive(host), (4, 1, b'\1'+value))
            self.close(host, process)


if __name__ == '__main__':
    unittest.main()
