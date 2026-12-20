<?php
declare(strict_types=1);
namespace NexaBridgePHP;

// NBP v1 peer for synchronous and asynchronous scalar, aggregate and reference PHP contracts. The trusted
// host supplies an inherited connected descriptor and a PHP module returning
// named closures. Asynchronous exports are generators; async callbacks use yield from.
// BEGIN GENERATED LIMITS
const MAX_PAYLOAD = 8388608;
const MAX_TEXT = 65535;
const MAX_CONTRACTS = 8388608;
const MAX_ARGUMENTS = 65535;
const MAX_TYPE_DEPTH = 64;
const MAX_PATH = 65535;
// END GENERATED LIMITS
const INDEX_TAGS = [11, 34, 35, 36, 37, 38, 39];
// Extended floats are exact little-endian binary strings, not PHP doubles.
const FLOAT_FORMATS = [20 => [1,5], 21 => [2,5], 22 => [4,8], 23 => [16,15], 24 => [32,19], 25 => [64,23]];
const SCALARS = [1, 2, 3, 9, 11, 12, 20, 21, 22, 23, 24, 25];
const REFERENCES = [13, 14, 15, 16, 17, 18, 26, 27, 28, 29, 30, 31, 32, 33];
final class ProtocolError extends \RuntimeException {}
final class SessionClosed extends \RuntimeException {}
function requireProtocol(bool $ok, string $message): void {
    if (!$ok) throw new ProtocolError($message);
}
function readExact($stream, int $size): string {
    $data = '';
    while (strlen($data) < $size) {
        $part = fread($stream, $size - strlen($data));
        requireProtocol($part !== false && $part !== '', 'truncated NBP stream');
        $data .= $part;
    }
    return $data;
}
// UINT64 IDs use the bits of a PHP int, including its sign bit.
function index(int $n): string {
    $raw = pack('P', $n);
    $width = 1; $power = 0;
    while ($width < 8 && trim(substr($raw, $width), "\0") !== '') {
        $width *= 2; $power++;
    }
    return chr(INDEX_TAGS[$power]) . substr($raw, 0, $width);
}
function readIndex(callable $take): int {
    $power = array_search(ord($take(1)), INDEX_TAGS, true);
    requireProtocol($power !== false, 'invalid NBP UINT tag');
    $width = 1 << $power; $raw = $take($width);
    requireProtocol($width === 1 || trim(substr($raw, intdiv($width, 2)), "\0") !== '', 'nonminimal NBP UINT');
    requireProtocol($width <= 8, 'NBP UINT overflow');
    return unpack('P', str_pad($raw, 8, "\0"))[1];
}
function unsignedGreater(int $a, int $b): bool {
    return ($a ^ PHP_INT_MIN) > ($b ^ PHP_INT_MIN);
}
function bounded(int $n, int $max, string $message): int {
    requireProtocol($n >= 0 && $n <= $max, $message);
    return $n;
}
final class Reader {
    private int $pos = 0;
    public function __construct(private string $data) {}
    public function take(int $n): string {
        requireProtocol($n >= 0 && $n <= strlen($this->data) - $this->pos, 'truncated NBP payload');
        $out = substr($this->data, $this->pos, $n); $this->pos += $n;
        return $out;
    }
    public function position(): int { return $this->pos; }
    public function since(int $start): string { return substr($this->data, $start, $this->pos - $start); }
    public function byte(): int { return ord($this->take(1)); }
    public function boolean(): bool {
        $v = $this->byte(); requireProtocol($v === 0 || $v === 1, 'invalid NBP bool');
        return $v === 1;
    }
    public function count(): int { return unpack('v', $this->take(2))[1]; }
    public function index(): int { return readIndex(fn($n) => $this->take($n)); }
    public function text(int $n): string {
        $raw = $this->take(bounded($n, MAX_TEXT, 'NBP text limit'));
        requireProtocol(preg_match('//u', $raw) === 1, 'invalid NBP UTF-8');
        return $raw;
    }
    public function indexedText(): string { return $this->text($this->index()); }
    public function identity(): string {
        $id = $this->take(16);
        requireProtocol($id !== str_repeat("\0", 16), 'invalid NBP symbol identity');
        return bin2hex($id);
    }
    public function finish(): void {
        requireProtocol($this->pos === strlen($this->data), 'trailing NBP payload bytes');
    }
}
function text(string $v, bool $indexed = false): string {
    $n = strlen($v);
    if ($n > MAX_TEXT || preg_match('//u', $v) !== 1) throw new \ValueError('invalid NBP text');
    return ($indexed ? index($n) : pack('v', $n)) . $v;
}
function decodeFloat(Reader $r): float {
    $raw = $r->take(8); $v = unpack('e', $raw)[1];
    requireProtocol(is_finite($v) && $raw !== str_repeat("\0", 7) . "\x80", 'noncanonical NBP float');
    return $v;
}
function validExtendedFloat(int $ty, mixed $raw): bool {
    [$width, $exponent] = FLOAT_FORMATS[$ty];
    if (!is_string($raw) || strlen($raw) !== $width) return false;
    $allOnes = true;
    for ($bit = $width * 8 - $exponent - 1; $bit < $width * 8 - 1; $bit++) {
        if (!(ord($raw[$bit >> 3]) & (1 << ($bit & 7)))) $allOnes = false;
    }
    return !$allOnes && $raw !== str_repeat("\0", $width - 1) . "\x80";
}
function decodeExtendedFloat(Reader $r, int $ty): string {
    $raw = $r->take(FLOAT_FORMATS[$ty][0]);
    requireProtocol(validExtendedFloat($ty, $raw), 'noncanonical NBP float');
    return $raw;
}
function decodeScalar(Reader $r, int $ty): mixed {
    return match ($ty) {
        1 => unpack('P', $r->take(8))[1],
        2 => $r->boolean(),
        3 => $r->text($r->count()),
        9 => $r->boolean() ? $r->text($r->count()) : null,
        11 => $r->byte(),
        12 => decodeFloat($r),
        20, 21, 22, 23, 24, 25 => decodeExtendedFloat($r, $ty),
        default => throw new ProtocolError('unsupported PHP NBP type'),
    };
}
function encodeScalar(int $ty, mixed $v): string {
    if ($ty === 1 && is_int($v)) $body = pack('P', $v);
    elseif ($ty === 2 && is_bool($v)) $body = chr((int)$v);
    elseif ($ty === 3 && is_string($v)) $body = text($v);
    elseif ($ty === 9 && ($v === null || is_string($v))) $body = $v === null ? "\0" : "\1" . text($v);
    elseif ($ty === 11 && is_int($v) && $v >= 0 && $v <= 255) $body = chr($v);
    elseif ($ty === 12 && is_float($v) && is_finite($v)) $body = pack('e', $v == 0.0 ? 0.0 : $v);
    elseif (isset(FLOAT_FORMATS[$ty]) && validExtendedFloat($ty, $v)) $body = $v;
    else throw new \ValueError('NBP value type mismatch or out of range');
    return $body;
}
function typeName(Reader $r): string {
    $name = $r->text($r->count());
    requireProtocol(preg_match('/\A[A-Za-z_][A-Za-z_0-9]*\z/', $name) === 1, 'invalid NBP type name');
    return $name;
}
function readType(Reader $r, int $depth = 0, bool $allowVoid = false): ?array {
    requireProtocol($depth < MAX_TYPE_DEPTH, 'PHP NBP type depth limit');
    $start = $r->position(); $tag = $r->byte(); $parts = [];
    $child = fn(bool $void = false) => readType($r, $depth + 1, $void);
    if (in_array($tag, SCALARS, true) || (in_array($tag, REFERENCES, true) && !in_array($tag, [13, 14, 15, 18], true))) {}
    elseif ($tag === 0 && $allowVoid) return null;
    elseif ($tag === 4) $parts = [$r->count(), $child()];
    elseif ($tag === 5 || $tag === 7) $parts = [$child()];
    elseif ($tag === 6) {
        $parts = [$child(), $child()];
        requireProtocol(in_array($parts[0]['tag'], [1, 2, 3, 11], true), 'invalid NBP map key type');
    } elseif ($tag === 8) {
        typeName($r); $count = $r->count();
        for ($i = 0; $i < $count; $i++) {
            $name = typeName($r);
            requireProtocol(!isset($parts[$name]), 'duplicate NBP struct field');
            $parts[$name] = $child();
        }
    } elseif ($tag === 10) {
        $count = $r->count(); requireProtocol($count >= 2, 'invalid NBP tuple arity');
        for ($i = 0; $i < $count; $i++) $parts[] = $child();
    } elseif ($tag === 13 || $tag === 14) {
        if ($r->boolean()) {
            $path = $r->text($r->count()); $segments = explode('/', $path);
            requireProtocol(strlen($path) <= MAX_PATH && !in_array($segments[0], ['std', 'core'], true), 'invalid NBP reference path');
            foreach ($segments as $segment) requireProtocol(preg_match('/\A[A-Za-z_][A-Za-z_0-9]*\z/', $segment) === 1, 'invalid NBP reference path');
        }
        typeName($r); $r->take(16);
    } elseif ($tag === 15) {
        $r->boolean(); $count = $r->count();
        for ($i = 0; $i < $count; $i++) $child();
        $child(true);
    } elseif ($tag === 18) requireProtocol($child()['tag'] === 8, 'invalid NBP struct reference');
    elseif ($tag === 19) {
        typeName($r); $base = $r->byte(); $count = $r->count(); $names = []; $values = [];
        requireProtocol(in_array($base, [1, 11], true) && $count > 0, 'invalid NBP enum');
        for ($i = 0; $i < $count; $i++) {
            $name = typeName($r); $value = decodeScalar($r, $base);
            requireProtocol(!isset($names[$name]) && !isset($values[$value]), 'duplicate NBP enum member');
            $names[$name] = true; $values[$value] = true;
        }
        $parts = [$base, $values];
    } else throw new ProtocolError('unsupported PHP NBP type');
    return ['tag' => $tag, 'raw' => $r->since($start), 'parts' => $parts];
}
// Only objects received from the current host call can be returned as references.
final class Reference {}
final class ReferenceScope {
    private array $handles = [], $released = [];
    private \SplObjectStorage $objects;
    public function __construct() { $this->objects = new \SplObjectStorage(); }
    public function receive(array $ty, int $handle): Reference {
        requireProtocol($handle !== 0 && !isset($this->released[$handle]), 'invalid or released NBP handle');
        if (isset($this->handles[$handle])) {
            $value = $this->handles[$handle];
            requireProtocol($this->objects[$value][0] === $ty['raw'], 'NBP handle type mismatch');
            return $value;
        }
        $value = new Reference(); $this->handles[$handle] = $value;
        $this->objects[$value] = [$ty['raw'], $handle];
        return $value;
    }
    public function send(array $ty, mixed $value): int {
        if (!($value instanceof Reference) || !$this->objects->contains($value) || $this->objects[$value][0] !== $ty['raw']) {
            throw new \ValueError('ungranted, stale or mismatched NBP reference');
        }
        return $this->objects[$value][1];
    }
    public function release(mixed $value): int {
        if (!($value instanceof Reference) || !$this->objects->contains($value)) {
            throw new \ValueError('ungranted or stale NBP reference');
        }
        $handle = $this->objects[$value][1];
        $this->objects->detach($value); unset($this->handles[$handle]); $this->released[$handle] = true;
        return $handle;
    }
}
final class ValueBudget {
    private int $remaining = MAX_PAYLOAD;
    public function __construct(private bool $outgoing = false) {}
    public function charge(int $n = 64): void {
        $this->remaining -= $n;
        if ($this->outgoing && $this->remaining < 0) throw new \ValueError('NBP value memory limit');
        requireProtocol($this->remaining >= 0, 'NBP value memory limit');
    }
}
function compareKeys(int $tag, mixed $a, mixed $b): int {
    return $tag === 3 ? strcmp($a, $b) : ($a <=> $b);
}
function decodeBody(Reader $r, array $ty, ReferenceScope $scope, ValueBudget $budget): mixed {
    $budget->charge(); $tag = $ty['tag']; $parts = $ty['parts'];
    $body = fn($child) => decodeBody($r, $child, $scope, $budget);
    if (in_array($tag, SCALARS, true)) {
        $value = decodeScalar($r, $tag);
        if (is_string($value)) $budget->charge(strlen($value));
        return $value;
    }
    if (in_array($tag, REFERENCES, true)) return $r->boolean() ? $scope->receive($ty, $r->index()) : null;
    if ($tag === 19) {
        $value = decodeScalar($r, $parts[0]);
        requireProtocol(isset($parts[1][$value]), 'invalid NBP enum value'); return $value;
    }
    if ($tag === 7) return $r->boolean() ? [$body($parts[0])] : [];
    $count = $r->count(); $result = [];
    if ($tag === 4) requireProtocol($count === $parts[0], 'NBP array length');
    if ($tag === 4 || $tag === 5) {
        for ($i = 0; $i < $count; $i++) $result[] = $body($parts[$tag === 4 ? 1 : 0]);
    } elseif ($tag === 10 || $tag === 8) {
        requireProtocol($count === count($parts), 'NBP tuple or struct length');
        foreach ($parts as $name => $child) $result[$name] = $body($child);
    } elseif ($tag === 6) {
        // Pairs preserve boolean and numeric-string keys without PHP array-key coercion.
        $previous = null;
        for ($i = 0; $i < $count; $i++) {
            $key = $body($parts[0]);
            requireProtocol($i === 0 || compareKeys($parts[0]['tag'], $previous, $key) < 0, 'noncanonical NBP map keys');
            $result[] = [$key, $body($parts[1])]; $previous = $key;
        }
    } else throw new ProtocolError('unsupported PHP NBP type');
    return $result;
}
function collectionCount(int $n): string {
    if ($n > 65535) throw new \ValueError('NBP collection limit');
    return pack('v', $n);
}
function encodeBody(array $ty, mixed $v, ReferenceScope $scope, ValueBudget $budget): string {
    $budget->charge(); $tag = $ty['tag']; $parts = $ty['parts'];
    $body = fn($child, $value) => encodeBody($child, $value, $scope, $budget);
    if (in_array($tag, SCALARS, true)) {
        $raw = encodeScalar($tag, $v);
        if (is_string($v)) $budget->charge(strlen($v)); return $raw;
    }
    if (in_array($tag, REFERENCES, true)) return $v === null ? "\0" : "\1" . index($scope->send($ty, $v));
    $list = is_array($v) && array_is_list($v);
    if ($tag === 19) {
        $raw = encodeScalar($parts[0], $v); if (isset($parts[1][$v])) return $raw;
    } elseif ($tag === 7 && $list && count($v) <= 1) return $v ? "\1" . $body($parts[0], $v[0]) : "\0";
    elseif (($tag === 4 || $tag === 5) && $list && ($tag === 5 || count($v) === $parts[0])) {
        $raw = collectionCount(count($v));
        foreach ($v as $item) $raw .= $body($parts[$tag === 4 ? 1 : 0], $item);
        return $raw;
    } elseif ($tag === 10 && $list && count($v) === count($parts)) {
        $raw = collectionCount(count($v));
        foreach ($parts as $i => $child) $raw .= $body($child, $v[$i]);
        return $raw;
    } elseif ($tag === 8 && is_array($v) && count($v) === count($parts)) {
        $raw = collectionCount(count($v));
        foreach ($parts as $name => $child) {
            if (!array_key_exists($name, $v)) throw new \ValueError('missing NBP struct field');
            $raw .= $body($child, $v[$name]);
        }
        return $raw;
    } elseif ($tag === 6 && $list) {
        $raw = collectionCount(count($v)); $entries = [];
        foreach ($v as $pair) {
            if (!is_array($pair) || !array_is_list($pair) || count($pair) !== 2) throw new \ValueError('invalid NBP map entry');
            $entries[] = [$pair[0], $body($parts[0], $pair[0]), $pair[1]];
        }
        usort($entries, fn($a, $b) => compareKeys($parts[0]['tag'], $a[0], $b[0]));
        foreach ($entries as $i => [$key, $encoded, $value]) {
            if ($i > 0 && compareKeys($parts[0]['tag'], $entries[$i - 1][0], $key) >= 0) throw new \ValueError('duplicate NBP map key');
            $raw .= $encoded . $body($parts[1], $value);
        }
        return $raw;
    }
    throw new \ValueError('NBP aggregate value type mismatch or out of range');
}
function decodeValue(Reader $r, array $ty, ReferenceScope $scope, ValueBudget $budget): mixed {
    requireProtocol($r->take(strlen($ty['raw'])) === $ty['raw'], 'NBP value type mismatch');
    return decodeBody($r, $ty, $scope, $budget);
}
function encodeValue(array $ty, mixed $v, ReferenceScope $scope, ValueBudget $budget): string {
    return $ty['raw'] . encodeBody($ty, $v, $scope, $budget);
}
function contracts(Reader $r, int $limit): array {
    $count = bounded($r->index(), $limit, 'NBP contract limit'); $result = []; $names = [];
    for ($i = 0; $i < $count; $i++) {
        $id = $r->identity(); $name = $r->indexedText();
        requireProtocol(preg_match('/\A[A-Za-z_][A-Za-z_0-9]*\z/', $name) === 1 && !isset($names[$name]) && !isset($result[$id]), 'invalid or duplicate NBP contract');
        $asynchronous = $r->boolean();
        $argc = bounded($r->count(), MAX_ARGUMENTS, 'NBP argument limit');
        $args = [];
        for ($j = 0; $j < $argc; $j++) {
            $args[] = readType($r);
        }
        $ty = readType($r, 0, true);
        $result[$id] = ['id' => $id, 'name' => $name, 'args' => $args, 'result' => $ty, 'asynchronous' => $asynchronous]; $names[$name] = true;
    }
    return $result;
}
function decodeArgs(Reader $r, array $c, ReferenceScope $scope): array {
    requireProtocol($r->index() === count($c['args']), 'NBP argument count mismatch');
    $budget = new ValueBudget();
    return array_map(fn($ty) => decodeValue($r, $ty, $scope, $budget), $c['args']);
}
function encodeArgs(array $c, array $values, ReferenceScope $scope): string {
    if (!array_is_list($values) || count($values) !== count($c['args'])) throw new \ValueError('NBP argument count mismatch');
    $body = index(count($values)); $budget = new ValueBudget(true);
    foreach ($c['args'] as $i => $ty) $body .= encodeValue($ty, $values[$i], $scope, $budget);
    return $body;
}
function encodeResult(array $c, mixed $v, ReferenceScope $scope): string {
    if ($c['result']) return "\1" . encodeValue($c['result'], $v, $scope, new ValueBudget(true));
    if ($v !== null) throw new \ValueError('void NBP function returned a value');
    return "\0";
}
function decodeResult(Reader $r, array $c, ReferenceScope $scope): mixed {
    requireProtocol($r->boolean() === (bool)$c['result'], 'NBP result type mismatch');
    $v = $c['result'] ? decodeValue($r, $c['result'], $scope, new ValueBudget()) : null; $r->finish();
    return $v;
}
final class Peer {
    private array $functions = [], $callbacks = [], $implementations = [], $active = [], $activeAsync = [], $scopes = [];
    private int $lastCall = 0, $nextCallback = 2;
    private ?\Throwable $fatal = null;
    private \WeakMap $asyncRequests;
    public function __construct(private $stream, private $writer = null) { $this->writer ??= $stream; $this->asyncRequests = new \WeakMap(); }
    private function read(): array {
        $take = fn($n) => readExact($this->stream, $n);
        $tag = ord($take(1)); $size = bounded(readIndex($take), MAX_PAYLOAD, 'NBP payload limit');
        $id = readIndex($take);
        return [$tag, $id, new Reader($take($size))];
    }
    private function send(int $tag, int $id, string $payload = ''): void {
        requireProtocol(strlen($payload) <= MAX_PAYLOAD, 'NBP payload limit');
        $data = chr($tag) . index(strlen($payload)) . index($id) . $payload;
        for ($pos = 0; $pos < strlen($data);) {
            $n = fwrite($this->writer, substr($data, $pos));
            requireProtocol($n !== false && $n > 0, 'NBP write failed'); $pos += $n;
        }
        requireProtocol(fflush($this->writer), 'NBP flush failed');
    }
    public function configure(): void {
        [$tag, $id, $r] = $this->read(); $hello = "NBP\1\0";
        requireProtocol($tag === 1 && $id === 0 && $r->take(5) === $hello, 'invalid NBP hello');
        $r->finish(); $this->send(1, 0, $hello);
        [$tag, $id, $r] = $this->read();
        requireProtocol($tag === 2 && $id === 0, 'expected NBP configuration');
        $this->functions = contracts($r, MAX_CONTRACTS);
        foreach (contracts($r, MAX_CONTRACTS - count($this->functions)) as $c) $this->callbacks[$c['name']] = $c;
        $r->finish();
    }
    public function callbackBindings(): array {
        $bindings = [];
        foreach ($this->callbacks as $name => $c) {
            $bindings[$name] = $c['asynchronous']
                ? fn(...$args) => $this->asyncCallback($name, $args)
                : fn(...$args) => $this->callback($name, $args);
        }
        return $bindings;
    }
    public function bind(mixed $namespace): void {
        requireProtocol(is_array($namespace), 'expected PHP export map');
        foreach ($this->functions as $id => $c) {
            $fn = $namespace[$c['name']] ?? null;
            requireProtocol($fn instanceof \Closure, 'missing PHP export: ' . $c['name']);
            $reflection = new \ReflectionFunction($fn);
            requireProtocol($reflection->isGenerator() === $c['asynchronous'], 'PHP export execution mode mismatch');
            requireProtocol(!$reflection->isVariadic() && !$reflection->returnsReference() && $reflection->getNumberOfParameters() === count($c['args']), 'invalid PHP export signature');
            foreach ($reflection->getParameters() as $p) requireProtocol(!$p->isPassedByReference(), 'PHP reference parameters not supported');
            $this->implementations[$id] = $fn;
        }
    }
    private function asyncCallback(string $name, array $args): \Generator {
        if ($this->fatal) throw $this->fatal;
        if (!$this->active || !end($this->activeAsync) || \Fiber::getCurrent() !== null) {
            throw new \ValueError('asynchronous NBP callback requires an asynchronous parent');
        }
        // Capture the parent now, not when the returned generator is advanced.
        $request = new \stdClass();
        $this->asyncRequests[$request] = [end($this->active), $name, $args];
        return (static function() use ($request): \Generator { return yield $request; })();
    }
    private function invokeAsync(\Generator $generator): mixed {
        while ($generator->valid()) {
            $request = $generator->current();
            if (!is_object($request) || !isset($this->asyncRequests[$request])) {
                throw new \ValueError('unsupported PHP async suspension');
            }
            [$parent, $name, $args] = $this->asyncRequests[$request];
            unset($this->asyncRequests[$request]);
            if ($parent !== end($this->active)) throw new \ValueError('stale asynchronous NBP callback');
            try {
                $value = $this->callback($name, $args);
            } catch (\Throwable $error) {
                if ($this->fatal) throw $this->fatal;
                $generator->throw($error);
                continue;
            }
            $generator->send($value);
        }
        return $generator->getReturn();
    }
    private function call(int $id, Reader $r): void {
        requireProtocol(($id & 1) === 1 && unsignedGreater($id, $this->lastCall), 'invalid or replayed NBP call');
        $symbol = $r->identity(); $c = $this->functions[$symbol] ?? null;
        requireProtocol($c !== null, 'undeclared NBP export');
        $scope = new ReferenceScope();
        $args = decodeArgs($r, $c, $scope); $r->finish(); $this->lastCall = $id; $this->active[] = $id;
        $this->activeAsync[] = $c['asynchronous']; $this->scopes[] = $scope;
        try {
            try {
                $function = $this->implementations[$symbol];
                $result = $c['asynchronous'] ? $this->invokeAsync($function(...$args)) : $function(...$args);
                $payload = encodeResult($c, $result, $scope);
            } catch (\Throwable $error) {
                if ($this->fatal) throw $this->fatal;
                $this->send(7, $id, text('PHP function failed', true)); return;
            }
            if ($this->fatal) throw $this->fatal;
            $this->send(4, $id, $payload);
        } finally { array_pop($this->scopes); array_pop($this->activeAsync); array_pop($this->active); }
    }
    private function control(int $tag, int $id, Reader $r): never {
        if (($tag === 10 && $id === 0) || ($tag === 8 && ($id & 1) === 1 && !unsignedGreater($id, $this->lastCall))) {
            $r->finish(); throw new SessionClosed();
        }
        throw new ProtocolError('unexpected NBP message');
    }
    public function releaseReference(mixed $value): void {
        if ($this->fatal) throw $this->fatal;
        if (!$this->active || \Fiber::getCurrent() !== null) throw new \ValueError('NBP release has no active call');
        $handle = end($this->scopes)->release($value);
        try { $this->send(9, 0, index($handle)); }
        catch (\Throwable $error) { $this->fatal = $error; throw $error; }
    }
    private function callback(string $name, array $args): mixed {
        if ($this->fatal) throw $this->fatal;
        $c = $this->callbacks[$name] ?? null;
        if (!$c || !$this->active || (end($this->activeAsync) && \Fiber::getCurrent() !== null)) throw new \ValueError('NBP callback not granted or no active call');
        if ($c['asynchronous'] && !end($this->activeAsync)) throw new \ValueError('asynchronous NBP callback requires an asynchronous parent');
        $id = $this->nextCallback; $scope = end($this->scopes);
        $payload = index($this->active[array_key_last($this->active)]) . hex2bin($c['id']) . encodeArgs($c, $args, $scope);
        try {
            requireProtocol($id !== 0, 'NBP callback ID overflow');
            $this->nextCallback = $id === PHP_INT_MAX - 1 ? PHP_INT_MIN : $id + 2;
            $this->send(5, $id, $payload);
            while (true) {
                [$tag, $received, $r] = $this->read();
                if ($tag === 6 && $received === $id) return decodeResult($r, $c, $scope);
                if ($tag === 7 && $received === $id) { $message = $r->indexedText(); $r->finish(); break; }
                if ($tag === 3) $this->call($received, $r);
                else $this->control($tag, $received, $r);
            }
        } catch (\Throwable $error) { $this->fatal = $error; throw $error; }
        throw new \RuntimeException($message);
    }
    public function run(): never {
        while (true) {
            [$tag, $id, $r] = $this->read();
            if ($tag === 3) $this->call($id, $r);
            else $this->control($tag, $id, $r);
        }
    }
}
function loadModule(string $path, array $nexa, \Closure $nexaReleaseReference): mixed { return require $path; }
function main(array $argv): void {
    requireProtocol(PHP_INT_SIZE === 8, '64-bit PHP required');
    requireProtocol(count($argv) === 3 && ($argv[1] === '--stdio' || preg_match('/\A[0-9]+\z/', $argv[1]) === 1), 'usage: php php.php CONNECTED_FD|--stdio MODULE_PATH');
    $stdio = $argv[1] === '--stdio';
    if ($stdio) {
        $stream = STDIN; $writer = STDOUT;
        ini_set('display_errors', 'stderr');
        // Ordinary echo/print output must not enter the protocol stream.
        ob_start(static function (string $text): string { fwrite(STDERR, $text); return ''; }, 1, PHP_OUTPUT_HANDLER_STDFLAGS & ~PHP_OUTPUT_HANDLER_REMOVABLE);
    } else {
        $fd = filter_var($argv[1], FILTER_VALIDATE_INT, ['options' => ['min_range' => 3, 'max_range' => 2147483647]]);
        requireProtocol($fd !== false, 'invalid connected descriptor');
        $stream = fopen('php://fd/' . $fd, 'r+b');
        requireProtocol($stream !== false, 'invalid connected descriptor');
        $writer = $stream;
    }
    try {
        $peer = new Peer($stream, $writer); $peer->configure();
        $path = realpath($argv[2]); requireProtocol($path !== false && is_file($path), 'invalid PHP module path');
        $peer->bind(loadModule($path, $peer->callbackBindings(), $peer->releaseReference(...))); $peer->run();
    } catch (SessionClosed $error) {
        // Synchronous cancellation closes the session; no stale return is sent.
    } finally { fclose($stream); if ($stdio) fclose($writer); }
}
try { main($argv); exit(0); }
catch (\Throwable $error) {
    fwrite(STDERR, ($error instanceof ProtocolError ? $error->getMessage() : 'PHP NBP peer failed') . "\n"); exit(1);
}
