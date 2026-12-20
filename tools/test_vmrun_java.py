#!/usr/bin/env python3
"""Exercise the Java NBP peer over a private inherited Unix socket."""
import contextlib
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import unittest
from test_scriptrun_python import HELLO, ix, symbol, contract, configuration, frame, integer, string, call, read_exact, receive, record_type, name_bytes, collection, ref, EXTENDED_FORMATS, float_patterns

ADAPTER = Path(__file__).resolve().parents[1] / 'src/bridge/adapters/NexaBridge.java'
JAVA, JAVAC = shutil.which('java'), shutil.which('javac')


def wide_ix(n):
    return ix(n) if n < 2**32 else b'\x24' + struct.pack('<Q', n)


@unittest.skipUnless(JAVA and JAVAC and sys.platform != 'win32', 'Java 17+ and Unix connected socket required')
class JavaAdapterTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        directory = tempfile.TemporaryDirectory()
        cls.addClassCleanup(directory.cleanup)
        cls.classes = Path(directory.name)
        subprocess.run([JAVAC, '--release', '17', '-d', str(cls.classes), str(ADAPTER)], check=True, timeout=30)
        # Compile independent foreign fixtures once; select one class per session.
        fixtures = {
            'Calls': '''public static long Add(long a,long b) { return a+b; }
                public static long F() { return 42L; }''',
            'Nested': '''public static long Outer(long a) throws Exception { return (long)NexaBridge.callback("Double",a)+1; }
                public static long Inner(long a) { return a*2; }''',
            'Log': '''public static void Log(String s) throws Exception { System.out.println("foreign log"); NexaBridge.callback("Print",s); }''',
            'Scalars': '''public static boolean Bool(boolean v) { return v; }
                public static int Byte(int v) { return v; }
                public static String Text(String v) { return v; }
                public static double Float(double v) { return v; }
                public static double Zero() { return -0.0; }''',
            'Errors': '''public static long Bad() throws Exception { return (long)NexaBridge.callback("Forbidden"); }
                public static int Wrong() { return 256; }
                public static long Fine() { return 42L; }
                public static String InvalidText() { return "\\uD800"; }''',
            'Wait': '''public static long F() { try { return (long)NexaBridge.callback("Wait"); } catch (Exception e) { return 9L; } }''',
            'Invalid': '''static { System.out.println("INITIALIZED"); }
                public long Instance() { return 1L; }
                private static long Private() { return 1L; }
                public static int Wrong() { return 1; }
                public static long Argument(long a) { return a; }''',
            'Async': '''public static CompletionStage<Long> Add(long a,long b) {
                    return CompletableFuture.supplyAsync(() -> a+b); }
                public static CompletionStage<Void> Empty() { return CompletableFuture.completedFuture(null); }
                public static CompletionStage<Long> Bad() { return CompletableFuture.failedFuture(new IllegalStateException("failed")); }
                public static CompletionStage<String> Wrong() { return CompletableFuture.completedFuture("wrong"); }
                public static CompletionStage<Long> Null() { return null; }
                public static CompletionStage<Object> Outer(long a) { return NexaBridge.callbackAsync("Double",a).thenCompose(v -> NexaBridge.callbackAsync("Double",v)).thenApply(v -> (long)v+1); }
                public static CompletionStage<Long> Inner(long a) { return CompletableFuture.completedFuture(a*2); }
                public static long SyncOuter(long a) throws Exception { return (long)NexaBridge.callback("Sync",a); }
                public static CompletionStage<Long> SyncCallback(long a) throws Exception { return CompletableFuture.completedFuture((long)NexaBridge.callback("Sync",a)); }
                public static CompletionStage<Object> Recover() { return NexaBridge.callbackAsync("Wait").exceptionally(e -> 9L); }
                public static CompletionStage<Object> Forbidden() { return NexaBridge.callbackAsync("Forbidden"); }
                public static long WrongParent() { NexaBridge.callbackAsync("Wait"); return 0L; }
                public static CompletionStage<Long> WrongMode() throws Exception { NexaBridge.callback("Wait"); return CompletableFuture.completedFuture(0L); }
                public static CompletionStage<Object> WrongAsyncMode() { return NexaBridge.callbackAsync("Sync",1L); }
                public static CompletionStage<Long> Abandon() {
                    NexaBridge.callbackAsync("Wait").whenComplete((v,e) -> NexaBridge.callbackAsync("Wait"));
                    return CompletableFuture.completedFuture(42L); }
                public static CompletionStage<Object> Concurrent() { NexaBridge.callbackAsync("Wait"); return NexaBridge.callbackAsync("Wait"); }
                public static CompletionStage<Long> ForeignThread() { return CompletableFuture.supplyAsync(() -> {
                    try { NexaBridge.callbackAsync("Wait"); return 0L; } catch (IllegalStateException e) { return 1L; } }); }''',
            'Aggregates': '''public static java.util.Map Mutate(java.util.Map v) {
                    if (!v.get("fixed").equals(java.util.List.of(1,2))) throw new IllegalArgumentException();
                    ((java.util.List)v.get("list")).add(42L);
                    java.util.Map fields = new java.util.LinkedHashMap();
                    fields.put("z",java.util.List.of()); fields.put("a",java.util.List.of(7L)); v.put("fields",fields); return v; }
                public static java.util.List ListEcho(java.util.List v) { return v; }
                public static java.util.Map MapEcho(java.util.Map v) { return v; }
                public static int EnumByte(int v) { return v; }
                public static long EnumInt(long v) { return v; }
                public static int InvalidEnum(int v) { return 255; }
                public static java.util.Map Reverse(java.util.Map v) {
                    java.util.List keys = new java.util.ArrayList(v.keySet()); java.util.Collections.reverse(keys);
                    java.util.Map result = new java.util.LinkedHashMap(); for (Object k: keys) result.put(k,v.get(k)); return result; }
                public static java.util.List InvalidList(java.util.List v) { return java.util.List.of("wrong"); }''',
            'References': '''static NexaBridge.Reference saved;
                public static NexaBridge.Reference Echo(NexaBridge.Reference v) { return v; }
                public static NexaBridge.Reference Save(NexaBridge.Reference v) { saved=v; return v; }
                public static NexaBridge.Reference Stale() { return saved; }
                public static NexaBridge.Reference Forged(NexaBridge.Reference v) throws Exception {
                    var constructor = NexaBridge.Reference.class.getDeclaredConstructor(); constructor.setAccessible(true); return constructor.newInstance(); }
                public static NexaBridge.Reference Outer(NexaBridge.Reference v) throws Exception { saved=v; NexaBridge.callback("Wait"); return v; }
                public static java.util.List Pair(java.util.List v) {
                    if (v.get(0)!=v.get(1)) throw new IllegalArgumentException(); return v; }
                public static CompletionStage<Object> Async(java.util.List v) { return NexaBridge.callbackAsync("Echo",v); }
                public static NexaBridge.Reference Sync(NexaBridge.Reference v) throws Exception { return (NexaBridge.Reference)NexaBridge.callback("Echo",v); }''',
            'Release': '''static NexaBridge.Reference saved;
                public static long Drop(java.util.List v) throws Exception {
                    NexaBridge.releaseReference((NexaBridge.Reference)v.get(0));
                    try { NexaBridge.releaseReference((NexaBridge.Reference)v.get(1)); }
                    catch(IllegalArgumentException e) { return 42L; }
                    throw new IllegalStateException("duplicate release accepted"); }
                public static NexaBridge.Reference Return(NexaBridge.Reference v) throws Exception { NexaBridge.releaseReference(v); return v; }
                public static void Outer(NexaBridge.Reference v) throws Exception { saved=v; NexaBridge.callback("Wait"); NexaBridge.releaseReference(v); }
                public static void Inner() throws Exception { NexaBridge.releaseReference(saved); }
                public static CompletionStage<Object> Async(NexaBridge.Reference v) { return NexaBridge.callbackAsync("Echo",v).thenApply(r -> {
                    try { NexaBridge.releaseReference((NexaBridge.Reference)r); return v; }
                    catch(java.io.IOException e) { throw new CompletionException(e); } }); }
                public static NexaBridge.Reference Reissue(NexaBridge.Reference v) throws Exception {
                    NexaBridge.releaseReference(v); return (NexaBridge.Reference)NexaBridge.callback("Echo"); }''',
            'ExtendedFloats': '''public static byte[] Echo(byte[] v) { return v; }
                public static byte[] Bad(byte[] v) { return new byte[0]; }
                public static byte[] BadBits(byte[] v) { byte[] b=new byte[v.length]; b[b.length-1]=(byte)128; return b; }
                public static CompletionStage<Object> Outer(java.util.List v) { return NexaBridge.callbackAsync("Echo",v); }''',
            'Threaded': '''public static long F() throws Exception {
                long[] result = {0}; Thread t = new Thread(() -> { try { NexaBridge.callback("Wait"); } catch(Exception e) { result[0]=1; } });
                t.start(); t.join(); return result[0]; }''',
        }
        files = []
        for name, body in fixtures.items():
            path = cls.classes / (name + '.java')
            path.write_text('import nexa.bridge.NexaBridge; import java.util.concurrent.*; public class ' + name + ' { ' + body + ' }', encoding='utf-8')
            files.append(str(path))
        subprocess.run([JAVAC, '--release', '17', '-cp', str(cls.classes), '-d', str(cls.classes), *files], check=True, timeout=30)

    @contextlib.contextmanager
    def peer(self, name):
        host, child = socket.socketpair()
        with host, child:
            host.settimeout(5)
            with subprocess.Popen([JAVA, '-cp', str(self.classes), 'nexa.bridge.NexaBridge', name],
                                  stdin=child, stdout=child, stderr=subprocess.PIPE) as process:
                child.close()
                try:
                    host.sendall(HELLO)
                    self.assertEqual(read_exact(host, len(HELLO)), HELLO)
                    yield host, process
                finally:
                    if process.poll() is None:
                        process.kill()
                    process.communicate(timeout=5)

    def configure(self, host, functions, callbacks=()):
        host.sendall(frame(2, 0, configuration(functions, callbacks)))

    def close(self, host, process):
        host.sendall(frame(10, 0))
        self.assertEqual(process.wait(timeout=5), 0)

    def failed(self, host, process, unread_header=False):
        self.assertNotEqual(process.wait(timeout=5), 0)
        try:
            self.assertEqual(host.recv(1), b'')
        except ConnectionResetError:
            if not unread_header:
                raise

    def test_exact_int64_and_unsigned_call_ids(self):
        with self.peer('Calls') as (host, process):
            self.configure(host, [contract(1, 'Add', [1,1], 1)])
            host.sendall(call(1,1,integer(2**63-2),integer(1)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(2**63-1)))
            for identity in [257, 2**63+1, 2**64-1]:
                payload = symbol(1)+ix(2)+integer(-2**63)+integer(0)
                host.sendall(b'\x03'+ix(len(payload))+wide_ix(identity)+payload)
                self.assertEqual(receive(host), (4,identity,b'\x01'+integer(-2**63)))
            self.close(host, process)

    def test_contract_counts_above_previous_256_limit(self):
        with self.peer('Calls') as (host, process):
            callbacks = [contract(n, f'Extra{n}', [1] * 300 if n == 100 else [], 0)
                         for n in range(100, 400)]
            self.configure(host, [contract(1, 'Add', [1, 1], 1)], callbacks)
            host.sendall(call(1, 1, integer(20), integer(22)))
            self.assertEqual(receive(host), (4, 1, b'\1' + integer(42)))
            self.close(host, process)

    def test_nested_callback(self):
        with self.peer('Nested') as (host, process):
            self.configure(host, [contract(1,'Outer',[1],1),contract(2,'Inner',[1],1)], [contract(3,'Double',[1],1)])
            host.sendall(call(1,1,integer(20)))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(3)+ix(1)+integer(20)))
            host.sendall(call(3,2,integer(20)))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(40)))
            host.sendall(frame(6,2,b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(41)))
            self.close(host, process)

    def test_void_unicode_callback_and_stdout_separation(self):
        with self.peer('Log') as (host, process):
            self.configure(host, [contract(1,'Log',[3],0)], [contract(2,'Print',[3],0)])
            value = string('\ufeffGrüße 😃')
            host.sendall(call(1,1,value))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(1)+value))
            host.sendall(frame(6,2,b'\x00'))
            self.assertEqual(receive(host), (4,1,b'\x00'))
            self.close(host, process)
            self.assertIn(b'foreign log', process.stderr.read())

    def test_scalar_values(self):
        for name,ty,value in [('Bool',2,b'\x02\x01'),('Byte',11,b'\x0b\xff'),('Text',9,b'\x09\x00'),('Text',9,b'\x09\x01\x01\x00x'),('Float',12,b'\x0c'+struct.pack('<d',1.25)),('Text',3,string('é'))]:
            with self.subTest(ty=ty,value=value), self.peer('Scalars') as (host, process):
                self.configure(host, [contract(1,name,[ty],ty)])
                host.sendall(call(1,1,value))
                self.assertEqual(receive(host), (4,1,b'\x01'+value))
                self.close(host, process)

    def test_negative_zero_result_normalized(self):
        with self.peer('Scalars') as (host, process):
            self.configure(host, [contract(1,'Zero',[],12)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (4,1,b'\x01\x0c'+bytes(8)))
            self.close(host, process)

    def test_foreign_errors_and_ungranted_callback(self):
        with self.peer('Errors') as (host, process):
            self.configure(host, [contract(1,'Bad',[],1),contract(2,'Wrong',[],11),contract(3,'Fine',[],1),contract(4,'InvalidText',[],3)])
            for identity,sym in [(1,1),(3,2),(5,4)]:
                host.sendall(call(identity,sym))
                self.assertEqual(receive(host)[:2], (7,identity))
            host.sendall(call(7,3))
            self.assertEqual(receive(host), (4,7,b'\x01'+integer(42)))
            self.close(host, process)

    def test_callback_error_recoverable(self):
        with self.peer('Wait') as (host, process):
            self.configure(host, [contract(1,'F',[],1)], [contract(2,'Wait',[],1)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(7,2,ix(4)+b'fail'))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(9)))
            self.close(host, process)

    def test_reject_undeclared_export_and_wrong_types(self):
        for request in [call(1,9,integer(1),integer(2)),call(1,1,b'\x02\x01',integer(2)),call(2,1,integer(1),integer(2))]:
            with self.subTest(request=request), self.peer('Calls') as (host, process):
                self.configure(host, [contract(1,'Add',[1,1],1)])
                host.sendall(request)
                self.failed(host, process)

    def test_invalid_configuration_before_initialization(self):
        for decl in [contract(1,'F',[16],16),contract(1,'F',[],1,True),contract(1,'F\n',[],1),contract(1,'F',[0],1)]:
            with self.subTest(decl=decl), self.peer('Invalid') as (host, process):
                self.configure(host, [decl])
                self.failed(host, process)
                self.assertNotIn(b'INITIALIZED', process.stderr.read())

    def test_invalid_export_signature(self):
        for name in ['Instance','Private','Wrong','Argument']:
            with self.subTest(name=name), self.peer('Invalid') as (host, process):
                self.configure(host, [contract(1,name,[],1)])
                self.failed(host, process)
                self.assertNotIn(b'INITIALIZED', process.stderr.read())

    def test_cancel_during_callback_even_if_foreign_catches(self):
        with self.peer('Wait') as (host, process):
            self.configure(host, [contract(1,'F',[],1)], [contract(2,'Wait',[],1)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(8,1))
            self.assertEqual(process.wait(timeout=5), 0)
            self.assertEqual(host.recv(1), b'')

    def test_malformed_callback_reply_is_fatal(self):
        with self.peer('Wait') as (host, process):
            self.configure(host, [contract(1,'F',[],1)], [contract(2,'Wait',[],1)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(6,2,b'\x01\x02\x01'))
            self.failed(host, process)

    def test_replay_rejected(self):
        with self.peer('Calls') as (host, process):
            self.configure(host, [contract(1,'F',[],1)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(42)))
            host.sendall(call(1,1))
            self.failed(host, process)

    def test_malformed_header_rejected(self):
        for header in [b'\x02\x22\x00\x00\x0b\x00',b'\x02\x23\x01\x00\x80\x00\x0b\x00']:
            with self.subTest(header=header), self.peer('Calls') as (host, process):
                host.sendall(header)
                self.failed(host, process, unread_header=True)

    def test_noncanonical_values_rejected(self):
        for name,ty,value in [('Bool',2,b'\x02\x02'),('Text',3,b'\x03\x01\x00\xff'),('Float',12,b'\x0c'+struct.pack('<d',-0.0)),('Float',12,b'\x0c'+struct.pack('<d',float('inf')))]:
            with self.subTest(value=value), self.peer('Scalars') as (host, process):
                self.configure(host, [contract(1,name,[ty],ty)])
                host.sendall(call(1,1,value))
                self.failed(host, process)

    def test_callback_from_other_thread_rejected(self):
        with self.peer('Threaded') as (host, process):
            self.configure(host, [contract(1,'F',[],1)], [contract(2,'Wait',[],1)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(1)))
            self.close(host, process)

    def test_async_exports_and_typed_results(self):
        with self.peer('Async') as (host, process):
            self.configure(host, [contract(1,'Add',[1,1],1,True),contract(2,'Empty',[],0,True),
                                  contract(3,'Bad',[],1,True),contract(4,'Wrong',[],1,True),contract(5,'Null',[],1,True)])
            host.sendall(call(1,1,integer(20),integer(22)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(42)))
            host.sendall(call(3,2))
            self.assertEqual(receive(host), (4,3,b'\x00'))
            for identity,sym in [(5,3),(7,4),(9,5)]:
                host.sendall(call(identity,sym))
                self.assertEqual(receive(host)[:2], (7,identity))
            host.sendall(call(11,1,integer(1),integer(2)))
            self.assertEqual(receive(host), (4,11,b'\x01'+integer(3)))
            self.close(host, process)

    def test_chained_async_callbacks_and_nested_async_call(self):
        with self.peer('Async') as (host, process):
            self.configure(host, [contract(1,'Outer',[1],1,True),contract(2,'Inner',[1],1,True)],
                           [contract(3,'Double',[1],1,True)])
            host.sendall(call(1,1,integer(10)))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(3)+ix(1)+integer(10)))
            host.sendall(call(3,2,integer(10)))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(20)))
            host.sendall(frame(6,2,b'\x01'+integer(20)))
            self.assertEqual(receive(host), (5,4,ix(1)+symbol(3)+ix(1)+integer(20)))
            host.sendall(frame(6,4,b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(41)))
            self.close(host, process)

    def test_async_subcall_inside_sync_callback(self):
        with self.peer('Async') as (host, process):
            self.configure(host, [contract(1,'SyncOuter',[1],1),contract(2,'Outer',[1],1,True)],
                           [contract(3,'Sync',[1],1),contract(4,'Double',[1],1,True)])
            host.sendall(call(1,1,integer(10)))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(3)+ix(1)+integer(10)))
            host.sendall(call(3,2,integer(10)))
            self.assertEqual(receive(host), (5,4,ix(3)+symbol(4)+ix(1)+integer(10)))
            host.sendall(frame(6,4,b'\x01'+integer(20)))
            self.assertEqual(receive(host), (5,6,ix(3)+symbol(4)+ix(1)+integer(20)))
            host.sendall(frame(6,6,b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4,3,b'\x01'+integer(41)))
            host.sendall(frame(6,2,b'\x01'+integer(41)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(41)))
            self.close(host, process)

    def test_sync_callback_inside_async_export(self):
        with self.peer('Async') as (host, process):
            self.configure(host, [contract(1,'SyncCallback',[1],1,True)], [contract(2,'Sync',[1],1)])
            host.sendall(call(1,1,integer(20)))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(1)+integer(20)))
            host.sendall(frame(6,2,b'\x01'+integer(40)))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(40)))
            self.close(host, process)

    def test_async_callback_error_and_cancel(self):
        for cancel in [False, True]:
            with self.subTest(cancel=cancel), self.peer('Async') as (host, process):
                self.configure(host, [contract(1,'Recover',[],1,True)], [contract(2,'Wait',[],1,True)])
                host.sendall(call(1,1))
                self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(0)))
                if cancel:
                    host.sendall(frame(8,1))
                    self.assertEqual(process.wait(timeout=5), 0)
                    self.assertEqual(host.recv(1), b'')
                else:
                    host.sendall(frame(7,2,ix(4)+b'fail'))
                    self.assertEqual(receive(host), (4,1,b'\x01'+integer(9)))
                    self.close(host, process)

    def test_async_callback_wrong_mode_and_permissions(self):
        with self.peer('Async') as (host, process):
            self.configure(host, [contract(1,'Forbidden',[],1,True),contract(2,'WrongParent',[],1),
                                  contract(3,'WrongMode',[],1,True),contract(4,'WrongAsyncMode',[],1,True)],
                           [contract(5,'Wait',[],1,True),contract(6,'Sync',[1],1)])
            for identity,sym in [(1,1),(3,2),(5,3),(7,4)]:
                host.sendall(call(identity,sym))
                self.assertEqual(receive(host)[:2], (7,identity))
            self.close(host, process)

    def test_async_export_mode_mismatch(self):
        for name,decl in [('Calls',contract(1,'F',[],1,True)),('Async',contract(1,'Empty',[],0))]:
            with self.subTest(name=name), self.peer(name) as (host, process):
                self.configure(host, [decl])
                self.failed(host, process)

    def test_abandoned_and_concurrent_async_callbacks_not_sent(self):
        with self.peer('Async') as (host, process):
            self.configure(host, [contract(1,'Abandon',[],1,True),contract(2,'Concurrent',[],1,True),
                                  contract(3,'Recover',[],1,True)], [contract(4,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(42)))
            host.sendall(call(3,2))
            self.assertEqual(receive(host)[:2], (7,3))
            host.sendall(call(5,3))
            self.assertEqual(receive(host), (5,2,ix(5)+symbol(4)+ix(0)))
            host.sendall(frame(6,2,b'\x01'+integer(7)))
            self.assertEqual(receive(host), (4,5,b'\x01'+integer(7)))
            self.close(host, process)

    def test_async_callback_from_foreign_thread_rejected(self):
        with self.peer('Async') as (host, process):
            self.configure(host, [contract(1,'ForeignThread',[],1,True)], [contract(2,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (4,1,b'\x01'+integer(1)))
            self.close(host, process)

    def test_malformed_async_callback_reply_is_fatal(self):
        with self.peer('Async') as (host, process):
            self.configure(host, [contract(1,'Recover',[],1,True)], [contract(2,'Wait',[],1,True)])
            host.sendall(call(1,1))
            self.assertEqual(receive(host), (5,2,ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(6,2,b'\x01\x02\x01'))
            self.failed(host, process)


    def test_aggregate_roundtrip_and_mutation(self):
        ty = record_type('Example', [('fixed', b'\x04\x02\x00\x0b'), ('list', b'\x05\x01'),
                                    ('fields', b'\x06\x03\x07\x01'), ('pair', b'\x0a\x02\x00\x02\x09')])
        before = collection(collection(b'\x01', b'\x02'), collection(integer(9)[1:]),
                            collection(string('a')[1:] + b'\0', string('z')[1:] + b'\1' + integer(3)[1:]),
                            collection(b'\x01', b'\0'))
        after = collection(collection(b'\x01', b'\x02'), collection(integer(9)[1:], integer(42)[1:]),
                           collection(string('a')[1:] + b'\1' + integer(7)[1:], string('z')[1:] + b'\0'),
                           collection(b'\x01', b'\0'))
        with self.peer('Aggregates') as (host, process):
            self.configure(host, [contract(1,'Mutate',[ty],ty)])
            host.sendall(call(1,1,ty+before))
            self.assertEqual(receive(host),(4,1,b'\1'+ty+after))
            self.close(host,process)

    def test_unicode_and_scalar_map_key_order(self):
        for key_type, keys in [(3,[string('\ue000')[1:],string('\U00010000')[1:]]),
                               (1,[integer(-1)[1:],integer(2)[1:]]), (2,[b'\0',b'\1']), (11,[b'\x02',b'\xff'])]:
            ty = bytes([6,key_type,11]); value = ty+collection(keys[0]+b'\x01',keys[1]+b'\x02')
            with self.subTest(key_type=key_type), self.peer('Aggregates') as (host,process):
                self.configure(host,[contract(1,'Reverse',[ty],ty)])
                host.sendall(call(1,1,value))
                self.assertEqual(receive(host),(4,1,b'\1'+value)); self.close(host,process)

    def test_optional_null_and_enum_values(self):
        enum = b'\x13'+name_bytes('Choice')+b'\x0b'+collection(name_bytes('One')+b'\x01',name_bytes('Two')+b'\x02')
        wide = b'\x13'+name_bytes('Wide')+b'\x01'+collection(name_bytes('Negative')+integer(-7)[1:])
        ty = b'\x0a\x02\x00\x07\x1a'+enum
        with self.peer('Aggregates') as (host,process):
            self.configure(host,[contract(1,'ListEcho',[ty],ty),contract(2,'EnumByte',[enum],enum),contract(3,'EnumInt',[wide],wide),contract(4,'InvalidEnum',[enum],enum)])
            for call_id,sym,value in [(1,1,ty+collection(b'\1\0',b'\2')),(3,1,ty+collection(b'\0',b'\1')),(5,2,enum+b'\2'),(7,3,wide+integer(-7)[1:])]:
                host.sendall(call(call_id,sym,value)); self.assertEqual(receive(host),(4,call_id,b'\1'+value))
            host.sendall(call(9,4,enum+b'\1')); self.assertEqual(receive(host)[:2],(7,9)); self.close(host,process)

    def test_direct_and_typed_reference_roundtrip(self):
        version=struct.pack('<QQ',1,0)
        types=[b'\x0d\x00'+name_bytes('Context')+version,
               b'\x0e\x01'+name_bytes('app/worker')+name_bytes('Work')+version,
               b'\x0f\x01\x01\x00\x01\x07\x1a',b'\x12'+record_type('Instance',[('value',1)])]
        types += [bytes([tag]) for tag in (16,17,*range(26,34))]
        for ty in types:
            with self.subTest(ty=ty),self.peer('References') as (host,process):
                self.configure(host,[contract(1,'Echo',[ty],ty)])
                for call_id,body in [(1,ref(257)),(3,b'\1'+wide_ix(2**64-1)),(5,ref(None))]:
                    value=ty+body; host.sendall(call(call_id,1,value)); self.assertEqual(receive(host),(4,call_id,b'\1'+value))
                self.close(host,process)

    def test_reference_identity_and_type(self):
        ty=b'\x0a\x02\x00\x1a\x1a'; value=ty+collection(ref(1),ref(1))
        with self.peer('References') as (host,process):
            self.configure(host,[contract(1,'Pair',[ty],ty)])
            host.sendall(call(1,1,value)); self.assertEqual(receive(host),(4,1,b'\1'+value)); self.close(host,process)
        bad=b'\x0a\x02\x00\x1a\x1b'
        with self.peer('References') as (host,process):
            self.configure(host,[contract(1,'Pair',[bad],bad)])
            host.sendall(call(1,1,bad+collection(ref(1),ref(1)))); self.failed(host,process)

    def test_nested_reference_async_callback_and_result(self):
        ty=b'\x0a\x02\x00'+record_type('Nested',[('data',b'\x06\x0b\x07\x04\x02\x00\x1a')])+b'\x01'
        def value(handle):
            return ty+collection(collection(collection(b'\x01\x01'+collection(ref(handle),ref(None)))),integer(42)[1:])
        with self.peer('References') as (host,process):
            self.configure(host,[contract(1,'Async',[ty],ty,True)],[contract(2,'Echo',[ty],ty,True)])
            host.sendall(call(1,1,value(1))); self.assertEqual(receive(host),(5,2,ix(1)+symbol(2)+ix(1)+value(1)))
            host.sendall(frame(6,2,b'\1'+value(2))); self.assertEqual(receive(host),(4,1,b'\1'+value(2))); self.close(host,process)

    def test_sync_reference_callback(self):
        with self.peer('References') as (host,process):
            self.configure(host,[contract(1,'Sync',[26],26)],[contract(2,'Echo',[26],26)])
            value=b'\x1a'+ref(1); result=b'\x1a'+ref(2)
            host.sendall(call(1,1,value)); self.assertEqual(receive(host),(5,2,ix(1)+symbol(2)+ix(1)+value))
            host.sendall(frame(6,2,b'\1'+result)); self.assertEqual(receive(host),(4,1,b'\1'+result)); self.close(host,process)

    def test_stale_forged_and_mismatched_reference(self):
        with self.peer('References') as (host,process):
            self.configure(host,[contract(1,'Save',[26],26),contract(2,'Stale',[],26),contract(3,'Forged',[26],26),contract(4,'Echo',[26],27)])
            value=b'\x1a'+ref(1); host.sendall(call(1,1,value)); self.assertEqual(receive(host),(4,1,b'\1'+value))
            for call_id,sym,args in [(3,2,[]),(5,3,[value]),(7,4,[value])]:
                host.sendall(call(call_id,sym,*args)); self.assertEqual(receive(host)[:2],(7,call_id))
            self.close(host,process)

    def test_nested_scope_cannot_use_parent_reference(self):
        with self.peer('References') as (host,process):
            self.configure(host,[contract(1,'Outer',[26],26),contract(2,'Stale',[],26)],[contract(3,'Wait',[],0)])
            value=b'\x1a'+ref(1); host.sendall(call(1,1,value)); self.assertEqual(receive(host),(5,2,ix(1)+symbol(3)+ix(0)))
            host.sendall(call(3,2)); self.assertEqual(receive(host)[:2],(7,3))
            host.sendall(frame(6,2,b'\0')); self.assertEqual(receive(host),(4,1,b'\1'+value)); self.close(host,process)

    def test_invalid_aggregate_and_reference_messages(self):
        cases=[('Aggregates','ListEcho',b'\x04\x02\x00\x0b',b'\x04\x02\x00\x0b'+collection(b'\x01')),
               ('Aggregates','MapEcho',b'\x06\x0b\x0b',b'\x06\x0b\x0b'+collection(b'\x02\x01',b'\x01\x01')),
               ('Aggregates','MapEcho',b'\x06\x0b\x0b',b'\x06\x0b\x0b'+collection(b'\x01\x01',b'\x01\x02')),
               ('References','Echo',26,b'\x1a'+ref(0)),('References','Echo',26,b'\x1b'+ref(1))]
        for cls,name,ty,value in cases:
            with self.subTest(value=value),self.peer(cls) as (host,process):
                self.configure(host,[contract(1,name,[ty],ty)]); host.sendall(call(1,1,value)); self.failed(host,process)
        ty=b'\x05\x01'
        with self.peer('Aggregates') as (host,process):
            self.configure(host,[contract(1,'InvalidList',[ty],ty)]); host.sendall(call(1,1,ty+collection(integer(1)[1:])))
            self.assertEqual(receive(host)[:2],(7,1)); self.close(host,process)


    def test_explicit_release_and_alias_invalidation(self):
        with self.peer('Release') as (host, process):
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
        with self.peer('Release') as (host, process):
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
        with self.peer('Release') as (host, process):
            self.configure(host,[contract(1,'Async',[26],26,True)],[contract(2,'Echo',[26],26,True)])
            value=b'\x1a'+ref(1)
            host.sendall(call(1,1,value))
            self.assertEqual(receive(host),(5,2,ix(1)+symbol(2)+ix(1)+value))
            host.sendall(frame(6,2,b'\1\x1a'+ref(2)))
            self.assertEqual(receive(host),(9,0,ix(2)))
            self.assertEqual(receive(host),(4,1,b'\1'+value))
            self.close(host,process)

    def test_explicit_release_reissued_handle_rejected(self):
        with self.peer('Release') as (host, process):
            self.configure(host,[contract(1,'Reissue',[26],26)],[contract(2,'Echo',[],26)])
            value=b'\x1a'+ref(1)
            host.sendall(call(1,1,value))
            self.assertEqual(receive(host),(9,0,ix(1)))
            self.assertEqual(receive(host),(5,2,ix(1)+symbol(2)+ix(0)))
            host.sendall(frame(6,2,b'\1'+value))
            self.assertNotEqual(process.wait(timeout=3),0)
            self.assertEqual(host.recv(1),b'')


    def test_extended_float_roundtrip_and_invalid_results(self):
        for ty, width, exponent in EXTENDED_FORMATS:
            with self.subTest(ty=ty), self.peer('ExtendedFloats') as (host, process):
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
                with self.subTest(ty=ty, raw=raw), self.peer('ExtendedFloats') as (host, process):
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
        with self.peer('ExtendedFloats') as (host, process):
            self.configure(host, [contract(1,'Outer',[ty],ty,True)], [contract(2,'Echo',[ty],ty,True)])
            host.sendall(call(1, 1, value))
            self.assertEqual(receive(host), (5, 2, ix(1)+symbol(2)+ix(1)+value))
            host.sendall(frame(6, 2, b'\1'+value))
            self.assertEqual(receive(host), (4, 1, b'\1'+value))
            self.close(host, process)


if __name__ == '__main__':
    unittest.main()
