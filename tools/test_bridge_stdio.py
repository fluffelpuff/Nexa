#!/usr/bin/env python3
"""Exercise the explicit stdio NBP launch mode with real process pipes on POSIX."""
import contextlib
import os
from pathlib import Path
import select
import shutil
import subprocess
import sys
import tempfile
import unittest

from test_scriptrun_python import HELLO, call, configuration, contract, frame, integer, ix, read_exact, receive, string, symbol

ADAPTERS = Path(__file__).resolve().parents[1] / 'src/bridge/adapters'


class PipeHost:
    def __init__(self, process):
        self.process = process

    def sendall(self, data):
        while data:
            count = os.write(self.process.stdin.fileno(), data)
            if not count:
                raise EOFError('peer closed')
            data = data[count:]

    def recv(self, size):
        fd = self.process.stdout.fileno()
        if not select.select([fd], [], [], 5)[0]:
            raise TimeoutError('NBP pipe read timed out')
        return os.read(fd, size)


@contextlib.contextmanager
def peer(executable, adapter, filename, source):
    with tempfile.TemporaryDirectory() as directory:
        module = Path(directory) / filename
        module.write_text(source, encoding='utf-8')
        with subprocess.Popen([executable, str(ADAPTERS / adapter), '--stdio', str(module)],
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, bufsize=0) as process:
            try:
                yield PipeHost(process), process
            finally:
                if process.poll() is None:
                    process.kill()
                process.communicate(timeout=5)


@unittest.skipIf(sys.platform == 'win32', 'POSIX pipe test harness')
class StdioTests(unittest.TestCase):
    def exercise(self, executable, adapter, filename, source):
        if not shutil.which(executable):
            self.skipTest(f'{executable} not installed')
        with peer(executable, adapter, filename, source) as (host, process):
            host.sendall(HELLO)
            self.assertEqual(read_exact(host, len(HELLO)), HELLO)
            functions = [contract(1, 'Echo', [1], 1), contract(2, 'Outer', [1], 1, True),
                         contract(3, 'Bad', [], 1), contract(5, 'EchoText', [3], 3)]
            callbacks = [contract(4, 'Double', [1], 1, True)]
            # The prior arbitrary 256-contract and 256-argument ceilings
            # must not reject valid declarations in the existing wire format.
            callbacks.extend(contract(n, f'Extra{n}', [1] * 300 if n == 100 else [], 0)
                             for n in range(100, 400))
            host.sendall(frame(2, 0, configuration(functions, callbacks)))
            host.sendall(call(1, 1, integer(20)))
            self.assertEqual(receive(host), (4, 1, b'\1' + integer(20)))
            host.sendall(call(3, 2, integer(21)))
            self.assertEqual(receive(host), (5, 2, ix(3) + symbol(4) + ix(1) + integer(21)))
            # Nested invocation while the foreign async callback awaits its reply.
            host.sendall(call(5, 1, integer(22)))
            self.assertEqual(receive(host), (4, 5, b'\1' + integer(22)))
            host.sendall(frame(6, 2, b'\1' + integer(42)))
            self.assertEqual(receive(host), (4, 3, b'\1' + integer(42)))
            host.sendall(call(7, 3))
            self.assertEqual(receive(host)[:2], (7, 7))
            text = string('x' * 60000)
            host.sendall(call(9, 5, text))
            self.assertEqual(receive(host), (4, 9, b'\1' + text))
            host.sendall(frame(10, 0))
            self.assertEqual(process.wait(timeout=5), 0)
            self.assertEqual(host.recv(1), b'')
            output = process.stderr.read()
            self.assertIn(b'module output', output)
            self.assertIn(b'function output', output)

    def test_python(self):
        self.exercise(sys.executable, 'python.py', 'foreign.py', '''print('module output')
def Echo(v):
    print('function output')
    return v
def EchoText(v):
    return v
async def Outer(v):
    return await nexa.Double(v)
def Bad():
    raise ValueError('bad')
''')

    def test_node(self):
        self.exercise('node', 'nodejs.cjs', 'foreign.cjs', '''console.log('module output');
exports.Echo = v => { process.stdout.write('function output\\n'); return v; };
exports.EchoText = v => v;
exports.Outer = async v => await nexa.Double(v);
exports.Bad = () => { throw new Error('bad'); };
''')

    def test_php(self):
        self.exercise('php', 'php.php', 'foreign.php', '''<?php
 echo "module output\\n";
 return ["Echo" => function($v) { print "function output\\n"; return $v; },
 "EchoText" => fn($v) => $v,
 "Outer" => function($v) use ($nexa) { return yield from $nexa["Double"]($v); },
 "Bad" => function() { throw new \\RuntimeException("bad"); }];
''')

    def test_invalid_handshake(self):
        for executable, adapter, filename in [(sys.executable, 'python.py', 'foreign.py'),
                                               ('node', 'nodejs.cjs', 'foreign.cjs'),
                                               ('php', 'php.php', 'foreign.php')]:
            if not shutil.which(executable):
                continue
            with self.subTest(adapter=adapter), peer(executable, adapter, filename, '') as (host, process):
                host.sendall(frame(10, 0))
                self.assertNotEqual(process.wait(timeout=5), 0)
                self.assertEqual(host.recv(1), b'')


if __name__ == '__main__':
    unittest.main()
