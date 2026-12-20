"""Python peer for NBP v1 (synchronous and asynchronous scalar, aggregate and reference contracts).

The trusted host supplies a connected IPC descriptor and an extracted module
path. No listener is created. Unsupported contracts fail before module loading.
"""
import asyncio
import inspect
import math
import os
import re
import runpy
import struct
import sys
import threading
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass

# BEGIN GENERATED LIMITS
MAX_PAYLOAD = 8388608
MAX_TEXT = 65535
MAX_CONTRACTS = 8388608
MAX_ARGUMENTS = 65535
MAX_TYPE_DEPTH = 64
MAX_PATH = 65535
# END GENERATED LIMITS
INDEX_TAGS = (11, 34, 35, 36, 37, 38, 39)
# Extended floats are exact little-endian wire bytes, not Python binary64.
FLOAT_FORMATS = {20: (1, 5), 21: (2, 5), 22: (4, 8), 23: (16, 15), 24: (32, 19), 25: (64, 23)}
SCALARS = {1, 2, 3, 9, 11, 12, *FLOAT_FORMATS}
REFERENCES = {13, 14, 15, 16, 17, 18, *range(26, 34)}


class ProtocolError(BaseException):
    """Fatal framing or state violation, not a foreign function error."""


class SessionClosed(BaseException):
    pass


def require(condition, message):
    if not condition:
        raise ProtocolError(message)


def read_exact(stream, size):
    result = bytearray()
    while len(result) < size:
        chunk = stream.read(size - len(result))
        if not chunk:
            raise ProtocolError("truncated NBP stream")
        result.extend(chunk)
    return bytes(result)


def read_index(stream):
    tag = read_exact(stream, 1)[0]
    require(tag in INDEX_TAGS, "invalid NBP UINT tag")
    width = 1 << INDEX_TAGS.index(tag)
    raw = read_exact(stream, width)
    require(width == 1 or any(raw[width // 2:]), "nonminimal NBP UINT")
    value = int.from_bytes(raw, "little")
    require(value < 1 << (struct.calcsize("P") * 8), "NBP UINT overflow")
    return value


def index(value):
    require(0 <= value < 1 << (struct.calcsize("P") * 8), "NBP UINT overflow")
    width = max(1, (value.bit_length() + 7) // 8)
    power = (width - 1).bit_length()
    return bytes([INDEX_TAGS[power]]) + value.to_bytes(1 << power, "little")


class Reader:
    def __init__(self, data):
        from io import BytesIO
        self.stream = BytesIO(data)

    def take(self, n):
        return read_exact(self.stream, n)

    def byte(self):
        return self.take(1)[0]

    def boolean(self):
        value = self.byte()
        require(value in (0, 1), "invalid NBP bool")
        return bool(value)

    def count(self):
        return int.from_bytes(self.take(2), "little")

    def index(self):
        return read_index(self.stream)

    def text(self, size):
        require(size <= MAX_TEXT, "NBP text limit")
        try:
            return self.take(size).decode("utf-8")
        except UnicodeError as error:
            raise ProtocolError("invalid NBP UTF-8") from error

    def identity(self):
        value = self.take(16)
        require(any(value), "invalid NBP symbol identity")
        return value

    def finish(self):
        require(not self.stream.read(1), "trailing NBP payload bytes")


def text(value, indexed=False):
    if type(value) is not str:
        raise ValueError("expected Nexa string")
    raw = value.encode("utf-8")
    if len(raw) > MAX_TEXT:
        raise ValueError("NBP text limit")
    return (index(len(raw)) if indexed else struct.pack("<H", len(raw))) + raw


def valid_extended_float(ty, raw):
    width, exponent = FLOAT_FORMATS[ty]
    if type(raw) is not bytes or len(raw) != width:
        return False
    bits = int.from_bytes(raw, 'little')
    mask = (1 << exponent) - 1
    return ((bits >> (width * 8 - exponent - 1)) & mask) != mask and bits != 1 << (width * 8 - 1)


def decode_scalar(reader, ty):
    if ty == 1:
        return struct.unpack("<q", reader.take(8))[0]
    if ty == 2:
        return reader.boolean()
    if ty == 3:
        return reader.text(reader.count())
    if ty == 9:
        return reader.text(reader.count()) if reader.boolean() else None
    if ty == 11:
        return reader.byte()
    if ty == 12:
        raw = reader.take(8)
        value = struct.unpack("<d", raw)[0]
        require(math.isfinite(value) and raw != b"\0" * 7 + b"\x80", "noncanonical NBP float")
        return value
    if ty in FLOAT_FORMATS:
        raw = reader.take(FLOAT_FORMATS[ty][0])
        require(valid_extended_float(ty, raw), "noncanonical NBP float")
        return raw
    raise ProtocolError("unsupported Python NBP type")


def encode_scalar(ty, value):
    if ty == 1 and type(value) is int and -(1 << 63) <= value < 1 << 63:
        body = struct.pack("<q", value)
    elif ty == 2 and type(value) is bool:
        body = bytes([value])
    elif ty == 3 and type(value) is str:
        body = text(value)
    elif ty == 9 and (value is None or type(value) is str):
        body = b"\0" if value is None else b"\1" + text(value)
    elif ty == 11 and type(value) is int and 0 <= value <= 255:
        body = bytes([value])
    elif ty == 12 and type(value) is float and math.isfinite(value):
        body = struct.pack("<d", 0.0 if value == 0 else value)
    elif ty in FLOAT_FORMATS and valid_extended_float(ty, value):
        body = value
    else:
        raise ValueError("NBP value type mismatch or out of range")
    return body


@dataclass(frozen=True)
class WireType:
    tag: int
    raw: bytes
    parts: tuple = ()


def read_type(reader, depth=0, allow_void=False):
    require(depth < MAX_TYPE_DEPTH, "Python NBP type depth limit")
    start = reader.stream.tell()
    tag = reader.byte()
    parts = ()

    def child(void=False):
        return read_type(reader, depth + 1, void)

    def name():
        value = reader.text(reader.count())
        require(re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*", value), "invalid NBP type name")
        return value

    if tag in SCALARS or tag in REFERENCES - {13, 14, 15, 18}:
        pass
    elif tag == 0 and allow_void:
        return None
    elif tag == 4:
        parts = (reader.count(), child())
    elif tag in (5, 7):
        parts = (child(),)
    elif tag == 6:
        parts = (child(), child())
        require(parts[0].tag in (1, 2, 3, 11), "invalid NBP map key type")
    elif tag == 8:
        name()
        fields = tuple((name(), child()) for _ in range(reader.count()))
        require(len({field for field, _ in fields}) == len(fields), "duplicate NBP struct field")
        parts = fields
    elif tag == 10:
        count = reader.count()
        require(count >= 2, "invalid NBP tuple arity")
        parts = tuple(child() for _ in range(count))
    elif tag in (13, 14):
        if reader.boolean():
            path = reader.text(reader.count())
            require(len(path) <= MAX_PATH and path.split('/')[0] not in ('std', 'core') and
                    all(re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*", part) for part in path.split('/')),
                    "invalid NBP reference path")
        name()
        reader.take(16)
    elif tag == 15:
        reader.boolean()
        for _ in range(reader.count()):
            child()
        child(True)
    elif tag == 18:
        require(child().tag == 8, "invalid NBP struct reference")
    elif tag == 19:
        name()
        base = reader.byte()
        require(base in (1, 11), "invalid NBP enum base")
        count = reader.count()
        require(count > 0, "empty NBP enum")
        members = tuple((name(), decode_scalar(reader, base)) for _ in range(count))
        require(len({n for n, _ in members}) == count and len({v for _, v in members}) == count,
                "duplicate NBP enum member")
        parts = (base, frozenset(v for _, v in members))
    else:
        raise ProtocolError("unsupported Python NBP type")
    end = reader.stream.tell()
    return WireType(tag, reader.stream.getvalue()[start:end], parts)


class Reference:
    """Opaque call-scoped Nexa reference; only received instances can be returned."""
    __slots__ = ()


class ReferenceScope:
    def __init__(self):
        self.handles = {}
        self.objects = {}
        self.released = set()

    def receive(self, ty, handle):
        require(handle != 0 and handle not in self.released, "invalid or released NBP handle")
        if handle in self.handles:
            value = self.handles[handle]
            require(self.objects[value][0] == ty, "NBP handle type mismatch")
            return value
        value = Reference()
        self.handles[handle] = value
        self.objects[value] = (ty, handle)
        return value

    def send(self, ty, value):
        if type(value) is not Reference or value not in self.objects or self.objects[value][0] != ty:
            raise ValueError("ungranted, stale or mismatched NBP reference")
        return self.objects[value][1]

    def release(self, value):
        if type(value) is not Reference or value not in self.objects:
            raise ValueError("ungranted or stale NBP reference")
        _, handle = self.objects.pop(value)
        del self.handles[handle]
        self.released.add(handle)
        return handle


class ValueBudget:
    def __init__(self, outgoing=False):
        self.remaining = MAX_PAYLOAD
        self.outgoing = outgoing

    def charge(self, amount=64):
        self.remaining -= amount
        if self.outgoing and self.remaining < 0:
            raise ValueError("NBP value memory limit")
        require(self.remaining >= 0, "NBP value memory limit")


def decode_body(reader, ty, scope, budget):
    budget.charge()
    tag, parts = ty.tag, ty.parts
    if tag in SCALARS:
        value = decode_scalar(reader, tag)
        if type(value) is str:
            budget.charge(len(value.encode('utf-8')))
        elif tag in FLOAT_FORMATS:
            budget.charge(len(value))
        return value
    if tag in REFERENCES:
        return scope.receive(ty, reader.index()) if reader.boolean() else None
    if tag == 19:
        value = decode_scalar(reader, parts[0])
        require(value in parts[1], "invalid NBP enum value")
        return value
    if tag == 7:
        return (decode_body(reader, parts[0], scope, budget),) if reader.boolean() else ()
    count = reader.count()
    if tag == 4:
        require(count == parts[0], "NBP array length")
    if tag in (4, 5):
        return [decode_body(reader, parts[-1], scope, budget) for _ in range(count)]
    if tag == 10:
        require(count == len(parts), "NBP tuple length")
        return tuple(decode_body(reader, child, scope, budget) for child in parts)
    if tag == 8:
        require(count == len(parts), "NBP struct length")
        return {name: decode_body(reader, child, scope, budget) for name, child in parts}
    if tag == 6:
        result = {}
        previous = None
        for _ in range(count):
            key = decode_body(reader, parts[0], scope, budget)
            require(previous is None or previous < key, "noncanonical NBP map keys")
            result[key] = decode_body(reader, parts[1], scope, budget)
            previous = key
        return result
    raise ProtocolError("unsupported Python NBP type")


def encode_body(ty, value, scope, budget):
    budget.charge()
    tag, parts = ty.tag, ty.parts
    def body(child, item):
        return encode_body(child, item, scope, budget)
    def count(n):
        if n > 65535:
            raise ValueError("NBP collection limit")
        return struct.pack('<H', n)
    if tag in SCALARS:
        raw = encode_scalar(tag, value)
        if type(value) is str:
            budget.charge(len(value.encode('utf-8')))
        elif tag in FLOAT_FORMATS:
            budget.charge(len(raw))
        return raw
    if tag in REFERENCES:
        return b'\0' if value is None else b'\1' + index(scope.send(ty, value))
    if tag == 19:
        raw = encode_scalar(parts[0], value)
        if value in parts[1]:
            return raw
    elif tag == 7 and type(value) is tuple and len(value) <= 1:
        return b'\1' + body(parts[0], value[0]) if value else b'\0'
    elif tag in (4, 5) and type(value) is list and (tag == 5 or len(value) == parts[0]):
        return count(len(value)) + b''.join(body(parts[-1], item) for item in value)
    elif tag == 10 and type(value) is tuple and len(value) == len(parts):
        return count(len(value)) + b''.join(body(child, item) for child, item in zip(parts, value))
    elif tag == 8 and type(value) is dict and value.keys() == {name for name, _ in parts}:
        return count(len(value)) + b''.join(body(child, value[name]) for name, child in parts)
    elif tag == 6 and type(value) is dict:
        prefix = count(len(value))
        keys = [(key, body(parts[0], key)) for key in value]
        keys.sort(key=lambda pair: pair[0])
        return prefix + b''.join(raw + body(parts[1], value[key]) for key, raw in keys)
    raise ValueError("NBP aggregate value type mismatch or out of range")


def decode_value(reader, ty, scope, budget):
    require(reader.take(len(ty.raw)) == ty.raw, "NBP value type mismatch")
    return decode_body(reader, ty, scope, budget)


def encode_value(ty, value, scope, budget):
    return ty.raw + encode_body(ty, value, scope, budget)


@dataclass(frozen=True)
class Contract:
    identity: bytes
    name: str
    args: tuple
    result: object
    asynchronous: bool


def contracts(reader, limit):
    count = reader.index()
    require(count <= limit, "NBP contract limit")
    result = {}
    names = set()
    for _ in range(count):
        identity = reader.identity()
        name = reader.text(reader.index())
        require(re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*", name) and name not in names and identity not in result,
                "invalid or duplicate NBP contract")
        asynchronous = reader.boolean()
        argc = reader.count()
        require(argc <= MAX_ARGUMENTS, "NBP argument limit")
        args = tuple(read_type(reader) for _ in range(argc))
        result_type = read_type(reader, allow_void=True)
        result[identity] = Contract(identity, name, args, result_type, asynchronous)
        names.add(name)
    return result


def decode_args(reader, contract, scope):
    require(reader.index() == len(contract.args), "NBP argument count mismatch")
    budget = ValueBudget()
    return [decode_value(reader, ty, scope, budget) for ty in contract.args]


def encode_args(contract, values, scope):
    if len(values) != len(contract.args):
        raise ValueError("NBP argument count mismatch")
    budget = ValueBudget(outgoing=True)
    return index(len(values)) + b"".join(encode_value(ty, value, scope, budget) for ty, value in zip(contract.args, values))


def encode_result(contract, value, scope):
    if contract.result:
        return b"\1" + encode_value(contract.result, value, scope, ValueBudget(outgoing=True))
    if value is not None:
        raise ValueError("void NBP function returned a value")
    return b"\0"


def decode_result(reader, contract, scope):
    require(reader.boolean() == bool(contract.result), "NBP result type mismatch")
    result = decode_value(reader, contract.result, scope, ValueBudget()) if contract.result else None
    reader.finish()
    return result


class Peer:
    def __init__(self, stream):
        self.stream = stream
        self.functions = {}
        self.callbacks = {}
        self.implementations = {}
        self.active = []
        self.active_async = []
        self.reference_scopes = []
        self.owner = threading.get_ident()
        self.fatal = None
        self.last_call = 0
        self.next_callback = 2

    def read(self):
        tag = read_exact(self.stream, 1)[0]
        size = read_index(self.stream)
        require(size <= MAX_PAYLOAD, "NBP payload limit")
        identity = read_index(self.stream)
        return tag, identity, Reader(read_exact(self.stream, size))

    def send(self, tag, identity, payload=b""):
        require(len(payload) <= MAX_PAYLOAD, "NBP payload limit")
        data = bytes([tag]) + index(len(payload)) + index(identity) + payload
        self.stream.write(data)
        self.stream.flush()

    def configure(self):
        tag, identity, reader = self.read()
        require(tag == 1 and identity == 0 and reader.take(5) == b"NBP\1\0", "invalid NBP hello")
        reader.finish()
        self.send(1, 0, b"NBP\1\0")
        tag, identity, reader = self.read()
        require(tag == 2 and identity == 0, "expected NBP configuration")
        self.functions = contracts(reader, MAX_CONTRACTS)
        callbacks = contracts(reader, MAX_CONTRACTS - len(self.functions))
        reader.finish()
        self.callbacks = {c.name: c for c in callbacks.values()}

    def bind(self, namespace):
        for identity, contract in self.functions.items():
            function = namespace.get(contract.name)
            require(callable(function) and inspect.iscoroutinefunction(function) == contract.asynchronous,
                    "Python export execution mode mismatch: " + contract.name)
            try:
                inspect.signature(function).bind(*([None] * len(contract.args)))
            except (TypeError, ValueError) as error:
                raise ProtocolError("invalid Python export signature: " + contract.name) from error
            self.implementations[identity] = function

    def invoke_async(self, function, arguments):
        def run():
            previous = self.owner
            self.owner = threading.get_ident()
            try:
                return asyncio.run(function(*arguments))
            finally:
                self.owner = previous

        try:
            asyncio.get_running_loop()
        except RuntimeError:
            return run()
        # A reentrant call can arrive while a synchronous IPC callback is
        # waiting inside another coroutine. Keep the parent paused; asyncio
        # cannot start a second event loop on the same thread.
        with ThreadPoolExecutor(max_workers=1) as executor:
            return executor.submit(run).result()

    def call(self, identity, reader):
        require(identity % 2 == 1 and identity > self.last_call, "invalid or replayed NBP call")
        symbol = reader.identity()
        require(symbol in self.functions, "undeclared NBP export")
        contract = self.functions[symbol]
        scope = ReferenceScope()
        arguments = decode_args(reader, contract, scope)
        reader.finish()
        self.last_call = identity
        self.active.append(identity)
        self.active_async.append(contract.asynchronous)
        self.reference_scopes.append(scope)
        try:
            try:
                function = self.implementations[symbol]
                result = self.invoke_async(function, arguments) if contract.asynchronous else function(*arguments)
                payload = encode_result(contract, result, scope)
            except (Exception, asyncio.CancelledError):
                if self.fatal is not None:
                    raise self.fatal
                self.send(7, identity, text("Python function failed", indexed=True))
            else:
                if self.fatal is not None:
                    raise self.fatal
                self.send(4, identity, payload)
        finally:
            self.reference_scopes.pop()
            self.active_async.pop()
            self.active.pop()

    def control(self, tag, identity, reader):
        if tag == 10 and identity == 0:
            reader.finish()
            raise SessionClosed()
        if tag == 8 and identity % 2 == 1 and identity <= self.last_call:
            reader.finish()
            # This synchronous peer cannot safely preempt arbitrary Python.
            # Close instead of resuming cancelled work or returning a stale reply.
            raise SessionClosed()
        raise ProtocolError("unexpected NBP message")

    def release_reference(self, value):
        if self.fatal is not None:
            raise self.fatal
        if not self.active or threading.get_ident() != self.owner:
            raise ValueError("NBP release has no active call on this thread")
        handle = self.reference_scopes[-1].release(value)
        try:
            self.send(9, 0, index(handle))
        except (ProtocolError, OSError) as error:
            self.fatal = error
            raise

    def callback(self, name, arguments):
        if self.fatal is not None:
            raise self.fatal
        if name not in self.callbacks or not self.active or threading.get_ident() != self.owner:
            raise ValueError("NBP callback not granted or no active call on this thread")
        contract = self.callbacks[name]
        if contract.asynchronous and not self.active_async[-1]:
            raise ValueError("asynchronous NBP callback requires an asynchronous parent")
        identity = self.next_callback
        scope = self.reference_scopes[-1]
        payload = index(self.active[-1]) + contract.identity + encode_args(contract, arguments, scope)
        self.next_callback += 2
        try:
            self.send(5, identity, payload)
            while True:
                tag, received, reader = self.read()
                if tag == 6 and received == identity:
                    return decode_result(reader, contract, scope)
                if tag == 7 and received == identity:
                    error = reader.text(reader.index())
                    reader.finish()
                    raise RuntimeError(error)
                if tag == 3:
                    self.call(received, reader)
                else:
                    self.control(tag, received, reader)
        except (ProtocolError, SessionClosed, OSError) as error:
            self.fatal = error
            raise

    def run(self):
        while True:
            tag, identity, reader = self.read()
            if tag == 3:
                self.call(identity, reader)
            else:
                self.control(tag, identity, reader)


class Callbacks:
    def __init__(self, peer):
        self.peer = peer

    def __getattr__(self, name):
        if name not in self.peer.callbacks:
            raise AttributeError(name)
        if self.peer.callbacks[name].asynchronous:
            def invoke(*arguments):
                if not self.peer.active or threading.get_ident() != self.peer.owner:
                    raise ValueError("NBP callback has no active call on this thread")
                parent = self.peer.active[-1]
                async def wait():
                    if not self.peer.active or self.peer.active[-1] != parent:
                        raise ValueError("stale asynchronous NBP callback")
                    return self.peer.callback(name, arguments)
                return wait()
            return invoke
        return lambda *arguments: self.peer.callback(name, arguments)


def serve(stream, module_path):
    peer = Peer(stream)
    try:
        peer.configure()
        sys.path.insert(0, os.path.dirname(os.path.abspath(module_path)))
        try:
            namespace = runpy.run_path(module_path, init_globals={"nexa": Callbacks(peer), "nexa_release_reference": peer.release_reference})
            peer.bind(namespace)
            peer.run()
        finally:
            sys.path.pop(0)
    except SessionClosed:
        return


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: python.py CONNECTED_FD|--stdio MODULE_PATH")
    if sys.argv[1] == "--stdio":
        reader, writer = sys.stdin.buffer, sys.stdout.buffer
        # Like the Java adapter, reserve the standard descriptors for NBP.
        sys.stdout = sys.stderr
        with open(os.devnull, "r") as empty_input:
            sys.stdin = empty_input
            class Duplex:
                read = reader.read
                write = writer.write
                flush = writer.flush
            try:
                serve(Duplex(), sys.argv[2])
            except ProtocolError as error:
                raise SystemExit(str(error)) from None
        return
    # Buffered read/write file on a private inherited duplex descriptor.
    # Separate wrappers avoid seek requirements when switching direction.
    fd = int(sys.argv[1])
    with os.fdopen(fd, "rb", buffering=0) as reader, os.fdopen(os.dup(fd), "wb") as writer:
        class Duplex:
            read = reader.read
            write = writer.write
            flush = writer.flush
        try:
            serve(Duplex(), sys.argv[2])
        except ProtocolError as error:
            raise SystemExit(str(error)) from None


if __name__ == "__main__":
    main()
