// NBP v1 peer for synchronous and asynchronous scalar, aggregate and reference Java contracts. The trusted launcher
// maps its connected IPC endpoint to stdin/stdout; stdout logging goes to stderr.
package nexa.bridge;

import java.io.*;
import java.lang.reflect.*;
import java.nio.*;
import java.nio.charset.*;
import java.util.*;
import java.util.concurrent.*;

public final class NexaBridge {
    // BEGIN GENERATED LIMITS
    private static final int MAX_PAYLOAD = 8388608;
    private static final int MAX_TEXT = 65535;
    private static final int MAX_CONTRACTS = 8388608;
    private static final int MAX_ARGUMENTS = 65535;
    private static final int MAX_TYPE_DEPTH = 64;
    private static final int MAX_PATH = 65535;
    // END GENERATED LIMITS
    private static final int[] INDEX_TAGS = {11, 34, 35, 36, 37, 38, 39};
    private static final byte[] HELLO = {78, 66, 80, 1, 0};
    private static final ThreadLocal<Peer> CURRENT = new ThreadLocal<>();
    private static class ProtocolError extends IOException {
        ProtocolError(String message) { super(message); }
    }
    private static final class SessionClosed extends IOException {}
    private static void require(boolean ok, String message) throws ProtocolError {
        if (!ok) throw new ProtocolError(message);
    }
    private static byte[] take(InputStream in, int n) throws IOException {
        byte[] raw = new byte[n];
        for (int pos = 0; pos < n;) {
            int got = in.read(raw, pos, n - pos);
            require(got > 0, "truncated NBP stream or payload");
            pos += got;
        }
        return raw;
    }
    private static int octet(InputStream in) throws IOException { return take(in, 1)[0] & 255; }
    private static long readIndex(InputStream in) throws IOException {
        int tag = octet(in), power = 0;
        while (power < INDEX_TAGS.length && INDEX_TAGS[power] != tag) power++;
        require(power < INDEX_TAGS.length, "invalid NBP UINT tag");
        int width = 1 << power;
        byte[] raw = take(in, width);
        boolean significant = width == 1;
        for (int i = width / 2; i < width; i++) significant |= raw[i] != 0;
        require(significant, "nonminimal NBP UINT");
        require(width <= 8, "NBP UINT overflow");
        long n = 0;
        for (int i = width - 1; i >= 0; i--) n = (n << 8) | (raw[i] & 255L);
        return n;
    }
    private static void index(ByteArrayOutputStream out, long n) {
        int width = 1, power = 0;
        while (width < 8 && (n >>> (width * 8)) != 0) { width *= 2; power++; }
        out.write(INDEX_TAGS[power]);
        for (int i = 0; i < width; i++, n >>>= 8) out.write((int)n & 255);
    }
    private static int bounded(long n, int max, String message) throws ProtocolError {
        require(n >= 0 && n <= max, message);
        return (int)n;
    }
    private static final class Reader {
        final ByteArrayInputStream in;
        final byte[] raw;
        Reader(byte[] raw) { this.raw = raw; in = new ByteArrayInputStream(raw); }
        int position() { return raw.length - in.available(); }
        int octet() throws IOException { return NexaBridge.octet(in); }
        byte[] take(int n) throws IOException { return NexaBridge.take(in, n); }
        long index() throws IOException { return readIndex(in); }
        boolean bool() throws IOException {
            int v = octet(); require(v == 0 || v == 1, "invalid NBP bool"); return v == 1;
        }
        int count() throws IOException { return octet() | (octet() << 8); }
        String text(int n) throws IOException {
            require(n <= MAX_TEXT, "NBP text limit");
            try { return StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(take(n))).toString(); }
            catch (CharacterCodingException e) { throw new ProtocolError("invalid NBP UTF-8"); }
        }
        String indexedText() throws IOException { return text(bounded(index(), MAX_TEXT, "NBP text limit")); }
        String identity() throws IOException {
            byte[] raw = take(16); boolean nonzero = false;
            for (byte b : raw) nonzero |= b != 0;
            require(nonzero, "invalid NBP symbol identity"); return HexFormat.of().formatHex(raw);
        }
        long bits() throws IOException { return ByteBuffer.wrap(take(8)).order(ByteOrder.LITTLE_ENDIAN).getLong(); }
        void finish() throws ProtocolError { require(in.available() == 0, "trailing NBP payload bytes"); }
    }
    private static void text(ByteArrayOutputStream out, String value, boolean indexed) throws IOException {
        ByteBuffer encoded = StandardCharsets.UTF_8.newEncoder().encode(CharBuffer.wrap(value));
        int n = encoded.remaining(); require(n <= MAX_TEXT, "NBP text limit");
        if (indexed) index(out, n); else { out.write(n & 255); out.write(n >>> 8); }
        byte[] raw = new byte[n]; encoded.get(raw); out.writeBytes(raw);
    }
    private static void bits(ByteArrayOutputStream out, long n) {
        out.writeBytes(ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(n).array());
    }
    private record WireType(int tag, byte[] raw, int count, List<WireType> children,
                            List<String> fields, Set<Object> members) {}
    private static boolean scalar(int tag) {
        return tag == 1 || tag == 2 || tag == 3 || tag == 9 || tag == 11 || tag == 12 || extendedFloat(tag);
    }
    private static boolean extendedFloat(int tag) { return tag >= 20 && tag <= 25; }
    private static final int[] FLOAT_BYTES = {1, 2, 4, 16, 32, 64};
    private static final int[] FLOAT_EXPONENTS = {5, 5, 8, 15, 19, 23};
    // Extended floats are exact little-endian byte arrays, not Java doubles.
    private static boolean validExtendedFloat(int tag, byte[] raw) {
        int width = FLOAT_BYTES[tag - 20], exponent = FLOAT_EXPONENTS[tag - 20];
        if (raw.length != width) return false;
        boolean allOnes = true;
        for (int bit = width * 8 - exponent - 1; bit < width * 8 - 1; bit++) {
            if ((raw[bit >> 3] & (1 << (bit & 7))) == 0) allOnes = false;
        }
        boolean negativeZero = raw[width - 1] == (byte)128;
        for (int i = 0; i < width - 1; i++) negativeZero &= raw[i] == 0;
        return !allOnes && !negativeZero;
    }
    private static boolean reference(int tag) {
        return (tag >= 13 && tag <= 18) || (tag >= 26 && tag <= 33);
    }
    private static String typeName(Reader r) throws IOException {
        String name = r.text(r.count());
        require(name.matches("[A-Za-z_][A-Za-z_0-9]*"), "invalid NBP type name");
        return name;
    }
    private static WireType readType(Reader r, int depth, boolean allowVoid) throws IOException {
        require(depth < MAX_TYPE_DEPTH, "Java NBP type depth limit");
        int start = r.position(), tag = r.octet(), count = 0;
        List<WireType> children = new ArrayList<>();
        List<String> fields = new ArrayList<>();
        Set<Object> members = new HashSet<>();
        if (tag == 0) require(allowVoid, "void NBP argument");
        else if (scalar(tag) || tag == 16 || tag == 17 || (tag >= 26 && tag <= 33)) { }
        else switch (tag) {
            case 4 -> { count = r.count(); children.add(readType(r, depth + 1, false)); }
            case 5, 7 -> children.add(readType(r, depth + 1, false));
            case 6 -> {
                WireType key = readType(r, depth + 1, false);
                require(key.tag == 1 || key.tag == 2 || key.tag == 3 || key.tag == 11, "invalid NBP map key type");
                children.add(key); children.add(readType(r, depth + 1, false));
            }
            case 8 -> {
                typeName(r); count = r.count(); Set<String> names = new HashSet<>();
                for (int i = 0; i < count; i++) {
                    String name = typeName(r); require(names.add(name), "duplicate NBP struct field");
                    fields.add(name); children.add(readType(r, depth + 1, false));
                }
            }
            case 10 -> {
                count = r.count(); require(count >= 2, "invalid NBP tuple arity");
                for (int i = 0; i < count; i++) children.add(readType(r, depth + 1, false));
            }
            case 13, 14 -> {
                if (r.bool()) {
                    String path = r.text(r.count());
                    require(path.length() <= MAX_PATH, "invalid NBP reference path");
                    String[] parts = path.split("/", -1);
                    require(!parts[0].equals("std") && !parts[0].equals("core"), "invalid NBP reference path");
                    for (String part : parts) require(part.matches("[A-Za-z_][A-Za-z_0-9]*"), "invalid NBP reference path");
                }
                typeName(r); r.take(16);
            }
            case 15 -> {
                r.bool(); int argc = r.count();
                for (int i = 0; i < argc; i++) readType(r, depth + 1, false);
                readType(r, depth + 1, true);
            }
            case 18 -> require(readType(r, depth + 1, false).tag == 8, "invalid NBP struct reference");
            case 19 -> {
                typeName(r); int base = r.octet();
                require(base == 1 || base == 11, "invalid NBP enum base");
                children.add(new WireType(base, new byte[]{(byte)base}, 0, List.of(), List.of(), Set.of()));
                int n = r.count(); require(n > 0, "empty NBP enum"); Set<String> names = new HashSet<>();
                for (int i = 0; i < n; i++) {
                    require(names.add(typeName(r)), "duplicate NBP enum member");
                    require(members.add(decodeScalar(r, base)), "duplicate NBP enum member");
                }
            }
            default -> throw new ProtocolError("unsupported Java NBP type");
        }
        return new WireType(tag, Arrays.copyOfRange(r.raw, start, r.position()), count, children, fields, members);
    }
    private static Class<?> javaType(WireType ty) throws ProtocolError {
        if (reference(ty.tag)) return Reference.class;
        return switch (ty.tag) {
            case 0 -> void.class; case 1 -> long.class; case 2 -> boolean.class;
            case 3, 9 -> String.class; case 11 -> int.class; case 12 -> double.class;
            case 4, 5, 7, 10 -> List.class; case 6, 8 -> Map.class;
            case 20, 21, 22, 23, 24, 25 -> byte[].class;
            case 19 -> javaType(ty.children.get(0));
            default -> throw new ProtocolError("unsupported Java NBP type");
        };
    }
    private static Object decodeScalar(Reader r, int ty) throws IOException {
        return switch (ty) {
            case 1 -> r.bits(); case 2 -> r.bool(); case 3 -> r.text(r.count());
            case 9 -> r.bool() ? r.text(r.count()) : null; case 11 -> r.octet();
            case 12 -> {
                long raw = r.bits(); double v = Double.longBitsToDouble(raw);
                require(Double.isFinite(v) && raw != Long.MIN_VALUE, "noncanonical NBP float"); yield v;
            }
            case 20, 21, 22, 23, 24, 25 -> {
                byte[] raw = r.take(FLOAT_BYTES[ty - 20]);
                require(validExtendedFloat(ty, raw), "noncanonical NBP float"); yield raw;
            }
            default -> throw new ProtocolError("unsupported Java NBP type");
        };
    }
    private static void encodeScalar(ByteArrayOutputStream out, int ty, Object v) throws IOException {
        if (ty == 1 && v instanceof Long n) bits(out, n);
        else if (ty == 2 && v instanceof Boolean b) out.write(b ? 1 : 0);
        else if (ty == 3 && v instanceof String s) text(out, s, false);
        else if (ty == 9 && (v == null || v instanceof String)) {
            out.write(v == null ? 0 : 1); if (v != null) text(out, (String)v, false);
        } else if (ty == 11 && v instanceof Integer n && n >= 0 && n <= 255) out.write(n);
        else if (ty == 12 && v instanceof Double d && Double.isFinite(d)) bits(out, Double.doubleToRawLongBits(d == 0 ? 0.0 : d));
        else if (extendedFloat(ty) && v instanceof byte[] raw && validExtendedFloat(ty, raw)) out.writeBytes(raw);
        else throw new IllegalArgumentException("NBP value type mismatch or out of range");
    }
    /** Opaque call-scoped Nexa reference; only received instances may be returned. */
    public static final class Reference { private Reference() {} }
    private record Grant(WireType type, long handle) {}
    private static final class ReferenceScope {
        final Map<Long, Reference> handles = new HashMap<>();
        final Map<Reference, Grant> objects = new IdentityHashMap<>();
        final Set<Long> released = new HashSet<>();
        Reference receive(WireType ty, long handle) throws ProtocolError {
            require(handle != 0 && !released.contains(handle), "invalid or released NBP handle");
            Reference value = handles.get(handle);
            if (value != null) {
                require(Arrays.equals(objects.get(value).type.raw, ty.raw), "NBP handle type mismatch");
                return value;
            }
            value = new Reference(); handles.put(handle, value); objects.put(value, new Grant(ty, handle));
            return value;
        }
        long send(WireType ty, Object value) {
            Grant grant = objects.get(value);
            if (grant == null || !Arrays.equals(grant.type.raw, ty.raw))
                throw new IllegalArgumentException("ungranted, stale or mismatched NBP reference");
            return grant.handle;
        }
        long release(Object value) {
            Grant grant = objects.remove(value);
            if (grant == null) throw new IllegalArgumentException("ungranted or stale NBP reference");
            handles.remove(grant.handle); released.add(grant.handle);
            return grant.handle;
        }
    }
    private static final class ValueBudget {
        int remaining = MAX_PAYLOAD;
        final boolean outgoing;
        ValueBudget(boolean outgoing) { this.outgoing = outgoing; }
        void charge(int amount) throws ProtocolError {
            remaining -= amount;
            if (remaining < 0 && outgoing) throw new IllegalArgumentException("NBP value memory limit");
            require(remaining >= 0, "NBP value memory limit");
        }
    }
    private static void count(ByteArrayOutputStream out, int n) {
        if (n < 0 || n > 65535) throw new IllegalArgumentException("NBP collection limit");
        out.write(n & 255); out.write(n >>> 8);
    }
    // NBP orders strings by UTF-8 bytes, not Java's UTF-16 code units.
    private static int compareKeys(WireType ty, Object a, Object b) {
        return switch (ty.tag) {
            case 1 -> Long.compare((Long)a, (Long)b);
            case 2 -> Boolean.compare((Boolean)a, (Boolean)b);
            case 3 -> Arrays.compareUnsigned(((String)a).getBytes(StandardCharsets.UTF_8), ((String)b).getBytes(StandardCharsets.UTF_8));
            case 11 -> Integer.compare((Integer)a, (Integer)b);
            default -> throw new IllegalArgumentException("invalid NBP map key type");
        };
    }
    private static Object decodeBody(Reader r, WireType ty, ReferenceScope scope, ValueBudget budget) throws IOException {
        budget.charge(64);
        if (scalar(ty.tag)) {
            Object v = decodeScalar(r, ty.tag);
            if (v instanceof String text) budget.charge(text.getBytes(StandardCharsets.UTF_8).length);
            else if (extendedFloat(ty.tag)) budget.charge(((byte[])v).length);
            return v;
        }
        if (reference(ty.tag)) return r.bool() ? scope.receive(ty, r.index()) : null;
        if (ty.tag == 19) {
            Object v = decodeScalar(r, ty.children.get(0).tag);
            require(ty.members.contains(v), "invalid NBP enum value"); return v;
        }
        if (ty.tag == 7) {
            List<Object> values = new ArrayList<>();
            if (r.bool()) values.add(decodeBody(r, ty.children.get(0), scope, budget));
            return values;
        }
        int n = r.count();
        if (ty.tag == 4 || ty.tag == 8 || ty.tag == 10) require(n == ty.count, "NBP aggregate length");
        if (ty.tag == 4 || ty.tag == 5 || ty.tag == 10) {
            List<Object> values = new ArrayList<>();
            for (int i = 0; i < n; i++) values.add(decodeBody(r, ty.children.get(ty.tag == 10 ? i : 0), scope, budget));
            return values;
        }
        Map<Object, Object> values = new LinkedHashMap<>();
        if (ty.tag == 8) {
            for (int i = 0; i < n; i++) values.put(ty.fields.get(i), decodeBody(r, ty.children.get(i), scope, budget));
            return values;
        }
        if (ty.tag == 6) {
            Object previous = null;
            for (int i = 0; i < n; i++) {
                Object key = decodeBody(r, ty.children.get(0), scope, budget);
                require(previous == null || compareKeys(ty.children.get(0), previous, key) < 0, "noncanonical NBP map keys");
                values.put(key, decodeBody(r, ty.children.get(1), scope, budget)); previous = key;
            }
            return values;
        }
        throw new ProtocolError("unsupported Java NBP type");
    }
    private static void encodeBody(ByteArrayOutputStream out, WireType ty, Object v, ReferenceScope scope, ValueBudget budget) throws IOException {
        budget.charge(64);
        if (scalar(ty.tag)) {
            encodeScalar(out, ty.tag, v);
            if (v instanceof String text) budget.charge(text.getBytes(StandardCharsets.UTF_8).length);
            else if (extendedFloat(ty.tag)) budget.charge(((byte[])v).length);
            return;
        }
        if (reference(ty.tag)) {
            out.write(v == null ? 0 : 1); if (v != null) index(out, scope.send(ty, v)); return;
        }
        if (ty.tag == 19 && ty.members.contains(v)) { encodeScalar(out, ty.children.get(0).tag, v); return; }
        if (ty.tag == 7 && v instanceof List<?> list && list.size() <= 1) {
            out.write(list.size()); if (!list.isEmpty()) encodeBody(out, ty.children.get(0), list.get(0), scope, budget); return;
        }
        if ((ty.tag == 4 || ty.tag == 5 || ty.tag == 10) && v instanceof List<?> list && (ty.tag == 5 || list.size() == ty.count)) {
            count(out, list.size());
            for (int i = 0; i < list.size(); i++) encodeBody(out, ty.children.get(ty.tag == 10 ? i : 0), list.get(i), scope, budget);
            return;
        }
        if (ty.tag == 8 && v instanceof Map<?, ?> map && map.size() == ty.count && map.keySet().containsAll(ty.fields)) {
            count(out, ty.count);
            for (int i = 0; i < ty.count; i++) encodeBody(out, ty.children.get(i), map.get(ty.fields.get(i)), scope, budget);
            return;
        }
        if (ty.tag == 6 && v instanceof Map<?, ?> map) {
            count(out, map.size()); WireType keyType = ty.children.get(0);
            List<Object> keys = new ArrayList<>(map.keySet());
            // Validate keys before comparing them. Preserve the canonical wire ordering.
            Map<Object, byte[]> encoded = new HashMap<>();
            for (Object key : keys) {
                ByteArrayOutputStream raw = new ByteArrayOutputStream(); encodeBody(raw, keyType, key, scope, budget);
                encoded.put(key, raw.toByteArray());
            }
            keys.sort((a, b) -> compareKeys(keyType, a, b));
            Object previous = null;
            for (Object key : keys) {
                if (previous != null && compareKeys(keyType, previous, key) >= 0) throw new IllegalArgumentException("duplicate NBP map key");
                out.writeBytes(encoded.get(key)); encodeBody(out, ty.children.get(1), map.get(key), scope, budget); previous = key;
            }
            return;
        }
        throw new IllegalArgumentException("NBP aggregate value type mismatch or out of range");
    }
    private static Object decodeValue(Reader r, WireType ty, ReferenceScope scope, ValueBudget budget) throws IOException {
        require(Arrays.equals(r.take(ty.raw.length), ty.raw), "NBP value type mismatch");
        return decodeBody(r, ty, scope, budget);
    }
    private static void encodeValue(ByteArrayOutputStream out, WireType ty, Object v, ReferenceScope scope, ValueBudget budget) throws IOException {
        out.writeBytes(ty.raw); encodeBody(out, ty, v, scope, budget);
    }
    private record Contract(String id, String name, WireType[] args, WireType result, boolean asynchronous) {}
    private static Map<String, Contract> contracts(Reader r, int limit) throws IOException {
        int n = bounded(r.index(), limit, "NBP contract limit");
        Map<String, Contract> result = new LinkedHashMap<>(); Set<String> names = new HashSet<>();
        for (int i = 0; i < n; i++) {
            String id = r.identity(), name = r.indexedText();
            require(name.matches("[A-Za-z_][A-Za-z_0-9]*") && names.add(name) && !result.containsKey(id), "invalid or duplicate NBP contract");
            boolean asynchronous = r.bool();
            int argc = r.count(); require(argc <= MAX_ARGUMENTS, "NBP argument limit");
            WireType[] args = new WireType[argc];
            for (int j = 0; j < argc; j++) args[j] = readType(r, 0, false);
            WireType ret = readType(r, 0, true);
            result.put(id, new Contract(id, name, args, ret, asynchronous));
        }
        return result;
    }
    private static Object[] decodeArgs(Reader r, Contract c, ReferenceScope scope) throws IOException {
        require(r.index() == c.args.length, "NBP argument count mismatch");
        Object[] args = new Object[c.args.length]; ValueBudget budget = new ValueBudget(false);
        for (int i = 0; i < args.length; i++) args[i] = decodeValue(r, c.args[i], scope, budget);
        return args;
    }
    private static void encodeArgs(ByteArrayOutputStream out, Contract c, Object[] args, ReferenceScope scope) throws IOException {
        if (args.length != c.args.length) throw new IllegalArgumentException("NBP argument count mismatch");
        index(out, args.length); ValueBudget budget = new ValueBudget(true);
        for (int i = 0; i < args.length; i++) encodeValue(out, c.args[i], args[i], scope, budget);
    }
    private static byte[] encodeResult(Contract c, Object v, ReferenceScope scope) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream(); out.write(c.result.tag != 0 ? 1 : 0);
        if (c.result.tag != 0) encodeValue(out, c.result, v, scope, new ValueBudget(true));
        else if (v != null) throw new IllegalArgumentException("void NBP function returned a value");
        return out.toByteArray();
    }
    private static Object decodeResult(Reader r, Contract c, ReferenceScope scope) throws IOException {
        require(r.bool() == (c.result.tag != 0), "NBP result type mismatch");
        Object result = c.result.tag == 0 ? null : decodeValue(r, c.result, scope, new ValueBudget(false)); r.finish(); return result;
    }
    private record Frame(int tag, long id, Reader payload) {}
    private record PendingCallback(Contract contract, Object[] args, CompletableFuture<Object> result) {}
    private static final class Invocation {
        final long id;
        final boolean asynchronous;
        final ReferenceScope scope = new ReferenceScope();
        PendingCallback pending;
        boolean closing;
        Invocation(long id, boolean asynchronous) { this.id = id; this.asynchronous = asynchronous; }
    }
    private static final class Peer {
        final InputStream in; final OutputStream out;
        Map<String, Contract> functions;
        final Map<String, Contract> callbacks = new HashMap<>();
        final Map<String, Method> implementations = new HashMap<>();
        final Deque<Invocation> active = new ArrayDeque<>();
        long lastCall = 0, nextCallback = 2;
        IOException fatal;
        Peer(InputStream in, OutputStream out) { this.in = in; this.out = out; }
        Frame read() throws IOException {
            int tag = octet(in), size = bounded(readIndex(in), MAX_PAYLOAD, "NBP payload limit");
            long id = readIndex(in); return new Frame(tag, id, new Reader(take(in, size)));
        }
        void send(int tag, long id, byte[] payload) throws IOException {
            require(payload.length <= MAX_PAYLOAD, "NBP payload limit");
            ByteArrayOutputStream header = new ByteArrayOutputStream(); header.write(tag);
            index(header, payload.length); index(header, id);
            header.writeTo(out); out.write(payload); out.flush();
        }
        void configure() throws IOException {
            Frame f = read();
            require(f.tag == 1 && f.id == 0 && Arrays.equals(f.payload.take(5), HELLO), "invalid NBP hello");
            f.payload.finish(); send(1, 0, HELLO);
            f = read(); require(f.tag == 2 && f.id == 0, "expected NBP configuration");
            functions = contracts(f.payload, MAX_CONTRACTS);
            for (Contract c : contracts(f.payload, MAX_CONTRACTS - functions.size()).values()) callbacks.put(c.name, c);
            f.payload.finish();
        }
        void bind(String name) throws ReflectiveOperationException, IOException {
            Class<?> type = Class.forName(name, false, NexaBridge.class.getClassLoader());
            require(type != NexaBridge.class && Modifier.isPublic(type.getModifiers()), "invalid Java export class");
            for (Contract c : functions.values()) {
                Class<?>[] params = new Class<?>[c.args.length];
                for (int i = 0; i < params.length; i++) params[i] = javaType(c.args[i]);
                Method m = type.getDeclaredMethod(c.name, params);
                require(Modifier.isPublic(m.getModifiers()) && Modifier.isStatic(m.getModifiers()) && !m.isSynthetic()
                    && !m.isBridge() && (c.asynchronous ? CompletionStage.class.isAssignableFrom(m.getReturnType())
                        : m.getReturnType() == javaType(c.result)), "invalid Java export signature: " + c.name);
                implementations.put(c.id, m);
            }
        }
        void call(long id, Reader r) throws IOException {
            require((id & 1) == 1 && Long.compareUnsigned(id, lastCall) > 0, "invalid or replayed NBP call");
            String symbol = r.identity(); Contract c = functions.get(symbol);
            require(c != null, "undeclared NBP export");
            Invocation invocation = new Invocation(id, c.asynchronous);
            Object[] args = decodeArgs(r, c, invocation.scope); r.finish(); lastCall = id;
            active.push(invocation);
            try {
                byte[] payload;
                try {
                    Object result = implementations.get(symbol).invoke(null, args);
                    if (c.asynchronous) result = awaitResult(invocation, result);
                    payload = encodeResult(c, result, invocation.scope);
                }
                catch (ReflectiveOperationException | RuntimeException | IOException | LinkageError error) {
                    if (fatal != null) throw fatal;
                    ByteArrayOutputStream message = new ByteArrayOutputStream(); text(message, "Java function failed", true);
                    send(7, id, message.toByteArray()); return;
                }
                if (fatal != null) throw fatal;
                send(4, id, payload);
            } finally {
                invocation.closing = true;
                if (invocation.pending != null) {
                    invocation.pending.result.completeExceptionally(new IllegalStateException("stale asynchronous NBP callback"));
                    invocation.pending = null;
                }
                invocation.scope.handles.clear(); invocation.scope.objects.clear(); invocation.scope.released.clear();
                active.pop();
            }
        }
        void control(Frame f) throws IOException {
            if ((f.tag == 10 && f.id == 0) || (f.tag == 8 && (f.id & 1) == 1 && Long.compareUnsigned(f.id, lastCall) <= 0)) {
                f.payload.finish(); throw new SessionClosed();
            }
            throw new ProtocolError("unexpected NBP message");
        }
        Contract callbackContract(String name, boolean asynchronous) {
            Contract c = callbacks.get(name);
            Invocation invocation = active.peek();
            if (c == null || invocation == null || invocation.closing)
                throw new IllegalArgumentException("NBP callback not granted or no active call");
            if (c.asynchronous != asynchronous || (asynchronous && !invocation.asynchronous))
                throw new IllegalArgumentException("NBP callback execution mode mismatch");
            return c;
        }
        CompletionStage<Object> callbackAsync(String name, Object[] args) {
            if (fatal != null) throw new IllegalStateException("NBP session failed", fatal);
            Contract c = callbackContract(name, true);
            Invocation invocation = active.peek();
            if (invocation.pending != null) throw new IllegalStateException("concurrent asynchronous NBP callbacks not supported");
            CompletableFuture<Object> result = new CompletableFuture<>();
            invocation.pending = new PendingCallback(c, args.clone(), result);
            return result.minimalCompletionStage();
        }
        Object awaitResult(Invocation invocation, Object value) throws IOException {
            if (!(value instanceof CompletionStage<?> stage)) throw new IllegalArgumentException("Java asynchronous export must return a CompletionStage");
            CompletableFuture<?> result = stage.toCompletableFuture();
            while (!result.isDone() && invocation.pending != null) {
                PendingCallback request = invocation.pending;
                invocation.pending = null;
                try {
                    request.result.complete(callback(request.contract, request.args));
                } catch (IOException | RuntimeException error) {
                    if (fatal != null) {
                        invocation.closing = true;
                        request.result.completeExceptionally(fatal);
                        throw fatal;
                    }
                    request.result.completeExceptionally(error);
                }
            }
            try { return result.get(); }
            catch (InterruptedException error) {
                Thread.currentThread().interrupt(); throw new CompletionException(error);
            } catch (ExecutionException error) { throw new CompletionException(error.getCause()); }
        }
        void releaseReference(Object value) throws IOException {
            if (fatal != null) throw fatal;
            Invocation invocation = active.peek();
            if (invocation == null || invocation.closing || invocation.pending != null)
                throw new IllegalStateException("NBP release requires an active call without a pending callback");
            long handle = invocation.scope.release(value);
            try {
                ByteArrayOutputStream payload = new ByteArrayOutputStream(); index(payload, handle);
                send(9, 0, payload.toByteArray());
            } catch (IOException e) { fatal = e; throw e; }
        }
        Object callback(Contract c, Object[] args) throws IOException {
            if (fatal != null) throw fatal;
            long id = nextCallback;
            ByteArrayOutputStream payload = new ByteArrayOutputStream();
            index(payload, active.peek().id); payload.writeBytes(HexFormat.of().parseHex(c.id)); ReferenceScope scope = active.peek().scope; encodeArgs(payload, c, args, scope);
            String error;
            try {
                require(id != 0, "NBP callback ID overflow"); nextCallback += 2;
                send(5, id, payload.toByteArray());
                while (true) {
                    Frame f = read();
                    if (f.tag == 6 && f.id == id) return decodeResult(f.payload, c, scope);
                    if (f.tag == 7 && f.id == id) { error = f.payload.indexedText(); f.payload.finish(); break; }
                    if (f.tag == 3) call(f.id, f.payload); else control(f);
                }
            } catch (IOException e) { fatal = e; throw e; }
            throw new IllegalStateException(error);
        }
        void run() throws IOException {
            while (true) { Frame f = read(); if (f.tag == 3) call(f.id, f.payload); else control(f); }
        }
    }
    // Bindings may call this only on the active peer thread, using declared names.
    public static Object callback(String name, Object... args) throws IOException {
        Peer peer = CURRENT.get();
        if (peer == null) throw new IllegalStateException("no active NBP peer");
        return peer.callback(peer.callbackContract(name, false), args);
    }
    // Compose the returned stage; blocking on it on the peer thread is unsupported.
    // As with synchronous callbacks, only the active peer thread may request one.
    public static CompletionStage<Object> callbackAsync(String name, Object... args) {
        Peer peer = CURRENT.get();
        if (peer == null) throw new IllegalStateException("no active NBP peer");
        return peer.callbackAsync(name, args);
    }
    public static void releaseReference(Reference value) throws IOException {
        Peer peer = CURRENT.get();
        if (peer == null) throw new IllegalStateException("no active NBP peer");
        peer.releaseReference(value);
    }
    public static void main(String[] args) {
        int status = 0;
        try (InputStream in = new FileInputStream(FileDescriptor.in); OutputStream out = new FileOutputStream(FileDescriptor.out)) {
            System.setOut(System.err); System.setIn(InputStream.nullInputStream());
            require(args.length == 1, "usage: java nexa.bridge.NexaBridge EXPORT_CLASS");
            Peer peer = new Peer(in, out);
            try {
                peer.configure(); peer.bind(args[0]); CURRENT.set(peer); peer.run();
            } catch (SessionClosed closed) { /* Cancellation ends the session. */ }
            finally { CURRENT.remove(); }
        } catch (IOException | ReflectiveOperationException | RuntimeException | LinkageError e) {
            System.err.println(e instanceof ProtocolError ? e.getMessage() : "Java NBP peer failed"); status = 1;
        }
        System.exit(status);
    }
}
