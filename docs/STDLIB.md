# Standard library

573 functions in 65 packages, plus 28 `info` functions. `nexac std-list` prints the raw list.

## Using a package

A package with a one-part name is imported by that name. A nested package needs the
`std::` prefix. Calls use the last part of the path.

```nexa
@use(
	text,
	strings,
	std::crypto::hash,
)

fn Main() {
	byte[] digest = hash::Sha256(byte[]{1, 2, 3});
	text::PrintLine(strings::ToUpper("nexa"));
}
```

## Errors

Where the result is `(T, error)`, bad input is reported in the `error`:

```nexa
@use convert

fn Main() {
	int n, error e = convert::ParseInt("42");
	if e != nil {
		return;
	}
}
```

Functions with a single result cannot report an error this way. If they fail, as
file and network functions can, the execution stops.

Lists and texts have no fixed maximum size. A function whose result does not fit the
memory budget of the host stops with `memory budget exceeded`. The ZIP functions write
the classic format, which holds up to 65,534 files of less than 4 GiB each.

## Text input and output

`text` is a built-in host interface rather than part of the library: `Print(string)`,
`PrintLine(string)`, `ReadLine() string`, `ReadChar() string`, `ReadKey() string`.

## Packages

| Package | Content | Functions |
|---|---|---|
| [`strings`](#strings-text) | Text | 13 |
| [`math`](#math-numbers) | Numbers | 14 |
| [`convert`](#convert-numbers-and-text) | Numbers and text | 6 |
| [`collections`](#collections-lists) | Lists | 9 |
| [`encoding`](#encoding-text-encodings-of-bytes) | Text encodings of bytes | 16 |
| [`bytes`](#bytes-byte-lists) | Byte lists | 5 |
| [`time`](#time-calendar) | Calendar | 11 |
| [`args`](#args-program-arguments) | Program arguments | 3 |
| [`env`](#env-environment-variables) | Environment variables | 5 |
| [`privacy`](#privacy-screen-privacy-state) | Screen privacy state | 4 |
| [`format`](#format-formatting-for-people) | Formatting for people | 15 |
| [`json`](#json-json) | JSON | 11 |
| [`validation`](#validation-checks-on-text) | Checks on text | 7 |
| [`uuid`](#uuid-uuids) | UUIDs | 14 |
| [`csv`](#csv-csv) | CSV | 2 |
| [`decimal`](#decimal-exact-decimals) | Exact decimals | 6 |
| [`binary`](#binary-binary-integers-floats-and-bit-operations) | Binary integers, floats and bit operations | 43 |
| [`checksum`](#checksum-checksums) | Checksums | 3 |
| [`semver`](#semver-semantic-versions) | Semantic versions | 3 |
| [`statistics`](#statistics-statistics) | Statistics | 4 |
| [`url`](#url-urls) | URLs | 16 |
| [`color`](#color-colors) | Colors | 6 |
| [`geometry`](#geometry-2d-geometry) | 2D geometry | 11 |
| [`random`](#random-repeatable-pseudo-random-numbers) | Repeatable pseudo-random numbers | 3 |
| [`bigint`](#bigint-large-integers) | Large integers | 10 |
| [`regex`](#regex-regular-expressions) | Regular expressions | 8 |
| [`crypto/hash`](#cryptohash-hash-functions) | Hash functions | 13 |
| [`compression`](#compression-compression) | Compression | 6 |
| [`cbor`](#cbor-cbor) | CBOR | 8 |
| [`msgpack`](#msgpack-messagepack) | MessagePack | 10 |
| [`ini`](#ini-ini-files) | INI files | 5 |
| [`html`](#html-html) | HTML | 1 |
| [`bitcoin`](#bitcoin-bitcoin-keys-and-addresses) | Bitcoin keys and addresses | 31 |
| [`crypto/random`](#cryptorandom-secure-random-bytes) | Secure random bytes | 1 |
| [`crypto/ecc`](#cryptoecc-elliptic-curves) | Elliptic curves | 18 |
| [`crypto/x25519`](#cryptox25519-x25519-key-exchange) | X25519 key exchange | 3 |
| [`crypto/pqc/mlkem`](#cryptopqcmlkem-ml-kem-768-post-quantum-key-encapsulation) | ML-KEM-768 (post-quantum key encapsulation) | 3 |
| [`crypto/pqc/mldsa`](#cryptopqcmldsa-ml-dsa-65-post-quantum-signatures) | ML-DSA-65 (post-quantum signatures) | 3 |
| [`crypto/pqc/slhdsa`](#cryptopqcslhdsa-slh-dsa-sha2-128f-post-quantum-signatures) | SLH-DSA-SHA2-128f (post-quantum signatures) | 3 |
| [`crypto/hybrid`](#cryptohybrid-x25519-combined-with-ml-kem-768) | X25519 combined with ML-KEM-768 | 3 |
| [`crypto/ed25519`](#cryptoed25519-ed25519-signatures) | Ed25519 signatures | 4 |
| [`crypto/aes`](#cryptoaes-aes-gcm) | AES-GCM | 4 |
| [`crypto/chacha`](#cryptochacha-chacha20-poly1305) | ChaCha20-Poly1305 | 2 |
| [`crypto/hmac`](#cryptohmac-message-authentication) | Message authentication | 6 |
| [`crypto/kdf`](#cryptokdf-deriving-keys) | Deriving keys | 5 |
| [`crypto/keys`](#cryptokeys-key-file-formats) | Key file formats | 40 |
| [`crypto/jwt`](#cryptojwt-signed-and-encrypted-tokens-jwt-jws-jwe) | Signed and encrypted tokens (JWT, JWS, JWE) | 31 |
| [`crypto/utils`](#cryptoutils-handling-secrets) | Handling secrets | 2 |
| [`archive`](#archive-zip-and-tar-in-memory) | ZIP and TAR in memory | 9 |
| [`xml`](#xml-xml) | XML | 8 |
| [`yaml`](#yaml-yaml) | YAML | 6 |
| [`toml`](#toml-toml) | TOML | 5 |
| [`markdown`](#markdown-markdown) | Markdown | 7 |
| [`sort`](#sort-sorting) | Sorting | 2 |
| [`search`](#search-searching) | Searching | 8 |
| [`unicode`](#unicode-unicode) | Unicode | 14 |
| [`fs`](#fs-files) | Files | 20 |
| [`fetch`](#fetch-http) | HTTP | 2 |
| [`dns`](#dns-name-lookup) | Name lookup | 1 |
| [`tcp`](#tcp-tcp-connections) | TCP connections | 7 |
| [`udp`](#udp-udp-sockets) | UDP sockets | 6 |
| [`tls`](#tls-tls-connections) | TLS connections | 6 |
| [`websocket`](#websocket-websockets) | WebSockets | 5 |
| [`ssh`](#ssh-ssh-client) | SSH client | 9 |
| [`webrtc`](#webrtc-webrtc-data-channels) | WebRTC data channels | 8 |
| [`process`](#process-starting-programs) | Starting programs | 7 |
| [`info`](#info-the-running-program-and-vm) | The running program and VM | 28 |

## strings: Text

`@use strings`

Positions and lengths count Unicode characters, starting at 0.

| Function | Result | |
|---|---|---|
| `ToUpper(string s)` | `string` | Upper case. |
| `ToLower(string s)` | `string` | Lower case. |
| `Trim(string s)` | `string` | Without white space at both ends. |
| `Contains(string s, string part)` | `bool` | Whether `part` occurs. |
| `StartsWith(string s, string prefix)` | `bool` | Whether it begins with `prefix`. |
| `EndsWith(string s, string suffix)` | `bool` | Whether it ends with `suffix`. |
| `Len(string s)` | `int` | Number of characters. |
| `ReplaceAll(string s, string from, string to)` | `string` | Replace every occurrence. |
| `Split(string s, string separator)` | `string[]` | Pieces between the separators. |
| `Join(string[] parts, string separator)` | `string` | Parts joined with the separator. Use `""` to concatenate. |
| `Slice(string s, int start, int end)` | `(string, error)` | Characters from `start` up to, not including, `end`. |
| `Repeat(string s, int count)` | `(string, error)` | `s` repeated `count` times. |
| `Index(string s, string part)` | `int` | Position of the first occurrence, or -1. |

## math: Numbers

`@use math`

| Function | Result | |
|---|---|---|
| `Abs(int n)` | `int` | Absolute value. |
| `Min(int a, int b)` | `int` | Smaller value. |
| `Max(int a, int b)` | `int` | Larger value. |
| `Clamp(int value, int low, int high)` | `(int, error)` | `value` limited to the range. |
| `Pow(int base, int exponent)` | `(int, error)` | Power. The exponent must not be negative. |
| `Gcd(int a, int b)` | `int` | Greatest common divisor. |
| `FloatAbs(float64 x)` | `float64` | Absolute value. |
| `FloatMin(float64 a, float64 b)` | `float64` | Smaller value. |
| `FloatMax(float64 a, float64 b)` | `float64` | Larger value. |
| `Sqrt(float64 x)` | `(float64, error)` | Square root; negative input is an error. |
| `Floor(float64 x)` | `float64` | Round down. |
| `Ceil(float64 x)` | `float64` | Round up. |
| `Round(float64 x)` | `float64` | Round to nearest. |
| `Trunc(float64 x)` | `float64` | Cut off the fraction. |

## convert: Numbers and text

`@use convert`

| Function | Result | |
|---|---|---|
| `IntToString(int n)` | `string` | Decimal text. |
| `ParseInt(string s)` | `(int, error)` | Read an `int`. |
| `BoolToString(bool b)` | `string` | `"true"` or `"false"`. |
| `ParseBool(string s)` | `(bool, error)` | Read `"true"` or `"false"`. |
| `FloatToString(float64 x)` | `string` | Decimal text. |
| `ParseFloat(string s)` | `(float64, error)` | Read a `float64`. |

## collections: Lists

`@use collections`

All functions return a new list; the argument is unchanged.

| Function | Result | |
|---|---|---|
| `Sum(int[] values)` | `int` | Sum of the values. |
| `SortInts(int[] values)` | `int[]` | Ascending order. |
| `SortStrings(string[] values)` | `string[]` | Ascending order. |
| `ReverseInts(int[] values)` | `int[]` | Reverse order. |
| `ContainsInt(int[] values, int wanted)` | `bool` | Whether the value occurs. |
| `ReverseStrings(string[] values)` | `string[]` | Reverse order. |
| `ContainsString(string[] values, string wanted)` | `bool` | Whether the value occurs. |
| `IndexInt(int[] values, int wanted)` | `int` | First position, or -1. |
| `IndexString(string[] values, string wanted)` | `int` | First position, or -1. |

## encoding: Text encodings of bytes

`@use encoding`

Base64 uses padding; Base64Url has none. Bech32 "words" are values from 0 to 31.

| Function | Result | |
|---|---|---|
| `HexEncode(byte[] data)` | `(string, error)` | Lower-case hex. |
| `HexDecode(string text)` | `(byte[], error)` | Bytes of hex text. |
| `Utf8Encode(string text)` | `(byte[], error)` | UTF-8 bytes. |
| `Utf8Decode(byte[] data)` | `(string, error)` | Text of UTF-8 bytes. |
| `Base64Encode(byte[] data)` | `(string, error)` | Base64. |
| `Base64Decode(string text)` | `(byte[], error)` | Read Base64. |
| `Base64UrlEncode(byte[] data)` | `(string, error)` | URL-safe Base64. |
| `Base64UrlDecode(string text)` | `(byte[], error)` | Read URL-safe Base64. |
| `Base58Encode(byte[] data)` | `(string, error)` | Base58 (Bitcoin alphabet). |
| `Base58Decode(string text)` | `(byte[], error)` | Read Base58. |
| `Bech32Encode(string prefix, byte[] words)` | `(string, error)` | Bech32 with a lower-case prefix. |
| `Bech32Decode(string text, string expectedPrefix)` | `(byte[], error)` | Words of a Bech32 text with that prefix. |
| `Bech32mEncode(string prefix, byte[] words)` | `(string, error)` | Bech32m. |
| `Bech32mDecode(string text, string expectedPrefix)` | `(byte[], error)` | Words of a Bech32m text with that prefix. |
| `Base58CheckEncode(byte[] data)` | `(string, error)` | Base58 with a four byte checksum. |
| `Base58CheckDecode(string text)` | `(byte[], error)` | Read and check Base58Check. |

## bytes: Byte lists

`@use bytes`

| Function | Result | |
|---|---|---|
| `Len(byte[] data)` | `int` | Number of bytes. |
| `Concat(byte[] a, byte[] b)` | `(byte[], error)` | Both lists joined. |
| `Equal(byte[] a, byte[] b)` | `bool` | Whether they are equal. For secrets use `utils::ConstantTimeEqual`. |
| `Slice(byte[] data, int start, int end)` | `(byte[], error)` | Bytes from `start` up to, not including, `end`. |
| `Reverse(byte[] data)` | `byte[]` | Reverse order. |

## time: Calendar

`@use time`

A timestamp is in seconds since 1970-01-01 UTC, years 1 to 9999. There are no time zones and there is no function for the current time.

| Function | Result | |
|---|---|---|
| `IsLeapYear(int year)` | `bool` | Whether it is a leap year. |
| `DaysInMonth(int year, int month)` | `(int, error)` | 28 to 31. |
| `Timestamp(int year, int month, int day, int hour, int minute, int second)` | `(int, error)` | Timestamp of a UTC date and time. |
| `Parts(int timestamp)` | `(int[], error)` | `[year, month, day, hour, minute, second]`. |
| `ParseIso8601(string text)` | `(int, error)` | Read `YYYY-MM-DDThh:mm:ss` with `Z` or an offset `+hh:mm`. |
| `FormatIso8601(int timestamp)` | `(string, error)` | Write `YYYY-MM-DDThh:mm:ssZ`. |
| `AddSeconds(int timestamp, int seconds)` | `(int, error)` | Later or earlier time. |
| `Difference(int a, int b)` | `(int, error)` | `a - b` in seconds. |
| `Weekday(int timestamp)` | `(int, error)` | 1 = Monday to 7 = Sunday. |
| `AddDays(int timestamp, int days)` | `(int, error)` | Add days of 86,400 seconds. |
| `DayOfYear(int timestamp)` | `(int, error)` | Starting at 1. |

## args: Program arguments

`@use args`

The list the program was started with. It does not change while the program runs.
How a host passes it: [HOSTING.md](HOSTING.md#arguments-and-environment-variables).

| Function | Result | |
|---|---|---|
| `Count()` | `int` | Number of entries, the program name included. Always at least 1. |
| `Get(int index)` | `(string, error)` | One entry, starting at 0. Any other index is an error. |
| `All()` | `string[]` | The whole list. |

Index 0 names the program: the path of the `.nxb` file under `nxvm`, the path of
the executable for a standalone executable, `web://` and the file name in the
browser. It is empty if the host sets no name.

```nexa
@use(
	args,
	text,
)

fn Main() {
	for int i, string argument = range args::All() {
		text::PrintLine(argument);
	}
}
```

```bash
nxvm run app.nxb -- first "second with spaces"
```

These functions may be used in a view.

## env: Environment variables

`@use env`

| Function | Result | |
|---|---|---|
| `Get(string name)` | `(string, error)` | The value. A variable that is not set is an error, an empty one is `""`. |
| `Has(string name)` | `bool` | Whether the variable is set. |
| `Names()` | `string[]` | All names in ascending order. |
| `Set(string name, string value)` | `error` | Set or replace a variable. |
| `Remove(string name)` | `error` | Remove a variable. Not an error if it is not set. |

`Set` and `Remove` change only what this program sees. The shell, the host process
and other VMs keep their values.

A name must not be empty and must not contain `=` or a zero character, a value no
zero character. A refused change leaves everything as it was. Names and values
together are limited to 16 MiB. On Windows, `nxvm` treats upper and lower case in
names as equal.

`nxvm` shows the program every variable of its process unless told otherwise, see
[HOSTING.md](HOSTING.md#arguments-and-environment-variables). A variable whose name
or value is not valid UTF-8 or too long for a `string` counts as not set.

A view cannot call these functions, because it would not notice a change. Read the
variable in a handler or in `on mount` and keep it in a `state`. `Set` and `Remove`
are not allowed in lifecycle hooks.

## privacy: Screen privacy state

`@use privacy`

Reports what the host says about the screen. The three states are 0 = unknown, 1 = no, 2 = yes.

| Function | Result | |
|---|---|---|
| `Available()` | `bool` | Whether the host reports privacy state. |
| `Focused()` | `int` | Whether the application has focus. |
| `Visible()` | `int` | Whether it is visible. |
| `ScreenLocked()` | `int` | Whether the screen is locked. |

## format: Formatting for people

`@use format`

Locales are `"en-US"` and `"de-DE"`. `precision` is the number of fraction digits.

| Function | Result | |
|---|---|---|
| `Int(int value, int base)` | `(string, error)` | Text in base 2 to 36. |
| `Float(float64 value, int precision)` | `(string, error)` | Fixed number of digits (0 to 18), no grouping. |
| `Number(float64 value, int precision, string locale)` | `(string, error)` | Number with thousands separators. |
| `Decimal(string decimalText, int precision, string locale)` | `(string, error)` | The same for a decimal text, rounded half away from zero (0 to 9). |
| `Currency(string decimalText, string code, int precision, string locale)` | `(string, error)` | Amount with a three-letter currency code. |
| `Percent(float64 fraction, int precision, string locale)` | `(string, error)` | `0.5` becomes `50 %`. |
| `ByteSize(int bytes, int precision, string locale)` | `(string, error)` | `B`, `KiB`, `MiB` and so on. |
| `Duration(int seconds)` | `(string, error)` | `HH:MM:SS`. |
| `Date(int year, int month, int day, string locale)` | `(string, error)` | `MM/DD/YYYY` or `DD.MM.YYYY`. |
| `Time(int hour, int minute, int second)` | `(string, error)` | `HH:MM:SS`. |
| `DateTime(int year, int month, int day, int hour, int minute, int second, string locale)` | `(string, error)` | Date and time. |
| `Scientific(float64 value, int precision, string locale)` | `(string, error)` | Exponent notation. |
| `Hex(int value)` | `(string, error)` | Upper-case base 16. |
| `Binary(int value)` | `(string, error)` | Base 2. |
| `Octal(int value)` | `(string, error)` | Base 8. |

## json: JSON

`@use json`

`Encode` and `Decode` work with your own types and are resolved by the compiler: `json::Encode(value)`, `json::Decode[Point](text)`.

| Function | Result | |
|---|---|---|
| `Valid(string text)` | `bool` | Whether it is valid JSON. |
| `Quote(string s)` | `(string, error)` | `s` as a JSON string. |
| `Unquote(string text)` | `(string, error)` | Read a JSON string. |
| `EncodeInt(int value)` | `(string, error)` | JSON number. |
| `EncodeFloat(float64 value)` | `(string, error)` | JSON number. |
| `EncodeBool(bool value)` | `(string, error)` | JSON boolean. |
| `EncodeStrings(string[] values)` | `(string, error)` | JSON array of strings. |
| `EncodeStringMap(map[string, string] values)` | `(string, error)` | JSON object with string values. |
| `DecodeStringMap(string text)` | `(map[string, string], error)` | Read an object with string values. |
| `Encode(value)` | `(string, error)` | Any JSON-compatible value. |
| `Decode[T](string text)` | `(T, error)` | Read into the type given in brackets. |

## validation: Checks on text

`@use validation`

| Function | Result | |
|---|---|---|
| `Email(string s)` | `bool` | ASCII address with a valid domain. |
| `URL(string s)` | `bool` | An `http` or `https` URL. |
| `Domain(string s)` | `bool` | Host name with at least one dot. |
| `IPv4(string s)` | `bool` | IPv4 address. |
| `IPv6(string s)` | `bool` | IPv6 address. |
| `UUID(string s)` | `bool` | 36 characters in UUID form. |
| `Hostname(string s)` | `bool` | Valid host name. |

## uuid: UUIDs

`@use uuid`

| Function | Result | |
|---|---|---|
| `Parse(string text)` | `(byte[], error)` | The 16 bytes. |
| `Format(byte[] data)` | `(string, error)` | Text of 16 bytes. |
| `V4FromRandomBytes(byte[] random16)` | `(string, error)` | Version 4 UUID from your 16 bytes. |
| `V4()` | `(string, error)` | New random UUID (version 4). |
| `V5(string namespaceUuid, string name)` | `(string, error)` | Name-based UUID (version 5). |
| `V7(int milliseconds)` | `(string, error)` | Time-ordered UUID (version 7) for a Unix time in milliseconds. |
| `Validate(string text)` | `bool` | Whether the text is a UUID. |
| `Version(string text)` | `(int, error)` | Version number. |
| `Variant(string text)` | `(string, error)` | `"ncs"`, `"rfc9562"`, `"microsoft"` or `"future"`. |
| `Nil()` | `(string, error)` | All zeros. |
| `Max()` | `(string, error)` | All ones. |
| `IsNil(string text)` | `bool` | Whether it is the nil UUID. |
| `Compare(string a, string b)` | `(int, error)` | -1, 0 or 1. |
| `Timestamp(string text)` | `(int, error)` | Unix milliseconds of a version 1, 6 or 7 UUID. |

## csv: CSV

`@use csv`

Comma separated. Line ends are LF or CRLF when reading, CRLF when writing. Every field is quoted when writing.

| Function | Result | |
|---|---|---|
| `Encode(string[][] rows)` | `(string, error)` | CSV text. |
| `Decode(string text)` | `(string[][], error)` | Rows of fields. |

## decimal: Exact decimals

`@use decimal`

Numbers are text with up to 9 digits before and 9 after the point. Results that would need rounding are errors.

| Function | Result | |
|---|---|---|
| `Normalize(string a)` | `(string, error)` | Canonical text. |
| `Add(string a, string b)` | `(string, error)` | Sum. |
| `Sub(string a, string b)` | `(string, error)` | Difference. |
| `Mul(string a, string b)` | `(string, error)` | Product. |
| `Div(string a, string b)` | `(string, error)` | Quotient. |
| `Compare(string a, string b)` | `(int, error)` | -1, 0 or 1. |

## binary: Binary integers, floats and bit operations

`@use binary`

`LE` is little endian, `BE` big endian. Readers need exactly the number of bytes of the type. `U64` values are decimal text.

| Function | Result | |
|---|---|---|
| `ReadU16LE(byte[] data)` | `(int, error)` | Read a 16 bit unsigned integer, little endian. |
| `ReadU16BE(byte[] data)` | `(int, error)` | Read a 16 bit unsigned integer, big endian. |
| `ReadU32LE(byte[] data)` | `(int, error)` | Read a 32 bit unsigned integer, little endian. |
| `ReadU32BE(byte[] data)` | `(int, error)` | Read a 32 bit unsigned integer, big endian. |
| `ReadI64LE(byte[] data)` | `(int, error)` | Read a 64 bit signed integer, little endian. |
| `ReadI64BE(byte[] data)` | `(int, error)` | Read a 64 bit signed integer, big endian. |
| `WriteU16LE(int value)` | `(byte[], error)` | Write a 16 bit unsigned integer, little endian. |
| `WriteU16BE(int value)` | `(byte[], error)` | Write a 16 bit unsigned integer, big endian. |
| `WriteU32LE(int value)` | `(byte[], error)` | Write a 32 bit unsigned integer, little endian. |
| `WriteU32BE(int value)` | `(byte[], error)` | Write a 32 bit unsigned integer, big endian. |
| `WriteI64LE(int value)` | `(byte[], error)` | Write a 64 bit signed integer, little endian. |
| `WriteI64BE(int value)` | `(byte[], error)` | Write a 64 bit signed integer, big endian. |
| `ReadI8(byte[] data)` | `(int, error)` | Read a 8 bit signed integer. |
| `WriteI8(int value)` | `(byte[], error)` | Write a 8 bit signed integer. |
| `ReadI16LE(byte[] data)` | `(int, error)` | Read a 16 bit signed integer, little endian. |
| `WriteI16LE(int value)` | `(byte[], error)` | Write a 16 bit signed integer, little endian. |
| `ReadI16BE(byte[] data)` | `(int, error)` | Read a 16 bit signed integer, big endian. |
| `WriteI16BE(int value)` | `(byte[], error)` | Write a 16 bit signed integer, big endian. |
| `ReadI32LE(byte[] data)` | `(int, error)` | Read a 32 bit signed integer, little endian. |
| `WriteI32LE(int value)` | `(byte[], error)` | Write a 32 bit signed integer, little endian. |
| `ReadI32BE(byte[] data)` | `(int, error)` | Read a 32 bit signed integer, big endian. |
| `WriteI32BE(int value)` | `(byte[], error)` | Write a 32 bit signed integer, big endian. |
| `ReadF32LE(byte[] data)` | `(float64, error)` | Read a 32 bit float, little endian. |
| `WriteF32LE(float64 value)` | `(byte[], error)` | Write a 32 bit float, little endian. |
| `ReadF32BE(byte[] data)` | `(float64, error)` | Read a 32 bit float, big endian. |
| `WriteF32BE(float64 value)` | `(byte[], error)` | Write a 32 bit float, big endian. |
| `ReadF64LE(byte[] data)` | `(float64, error)` | Read a 64 bit float, little endian. |
| `WriteF64LE(float64 value)` | `(byte[], error)` | Write a 64 bit float, little endian. |
| `ReadF64BE(byte[] data)` | `(float64, error)` | Read a 64 bit float, big endian. |
| `WriteF64BE(float64 value)` | `(byte[], error)` | Write a 64 bit float, big endian. |
| `ReadU8(byte[] data)` | `(int, error)` | Read a 8 bit unsigned integer. |
| `WriteU8(int value)` | `(byte[], error)` | Write a 8 bit unsigned integer. |
| `ReadU64LE(byte[] data)` | `(string, error)` | Read a 64 bit unsigned integer, little endian. |
| `WriteU64LE(string value)` | `(byte[], error)` | Write a 64 bit unsigned integer, little endian. |
| `ReadU64BE(byte[] data)` | `(string, error)` | Read a 64 bit unsigned integer, big endian. |
| `WriteU64BE(string value)` | `(byte[], error)` | Write a 64 bit unsigned integer, big endian. |
| `BitAnd(int a, int b)` | `int` | `a & b`. |
| `BitOr(int a, int b)` | `int` | `a \| b`. |
| `BitXor(int a, int b)` | `int` | `a ^ b`. |
| `BitNot(int a)` | `int` | `~a`. |
| `ShiftLeft(int value, int bits)` | `(int, error)` | Shift left, 0 to 63 bits. |
| `ShiftRight(int value, int bits)` | `(int, error)` | Shift right keeping the sign. |
| `ShiftRightLogical(int value, int bits)` | `(int, error)` | Shift right filling with zeros. |

## checksum: Checksums

`@use checksum`

| Function | Result | |
|---|---|---|
| `CRC32(byte[] data)` | `int` | CRC-32. |
| `CRC32C(byte[] data)` | `int` | CRC-32C (Castagnoli). |
| `Adler32(byte[] data)` | `int` | Adler-32. |

## semver: Semantic versions

`@use semver`

| Function | Result | |
|---|---|---|
| `Valid(string version)` | `bool` | Whether it is a semantic version. |
| `Parse(string version)` | `(string[], error)` | `[major, minor, patch, prerelease, build]`. |
| `Compare(string a, string b)` | `(int, error)` | -1, 0 or 1 by version precedence. |

## statistics: Statistics

`@use statistics`

An empty list is an error.

| Function | Result | |
|---|---|---|
| `Mean(int[] values)` | `(float64, error)` | Average. |
| `Median(int[] values)` | `(float64, error)` | Middle value. |
| `Variance(int[] values)` | `(float64, error)` | Population variance. |
| `StandardDeviation(int[] values)` | `(float64, error)` | Population standard deviation. |

## url: URLs

`@use url`

Only `http` and `https`, without user name or password. `Parse` and `Build` use a JSON object with `scheme`, `host`, `port`, `path`, `query` and `fragment`.

| Function | Result | |
|---|---|---|
| `EncodeComponent(string s)` | `(string, error)` | Percent encoding of everything except letters, digits and `-._~`. |
| `DecodeComponent(string s)` | `(string, error)` | Reverse percent encoding. |
| `Parse(string url)` | `(string, error)` | Parts as a JSON object. |
| `Build(string json)` | `(string, error)` | URL from such an object. |
| `Validate(string url)` | `bool` | Whether it is valid. |
| `Normalize(string url)` | `(string, error)` | Canonical form. |
| `Resolve(string base, string reference)` | `(string, error)` | Absolute URL of a relative reference. |
| `Join(string base, string reference)` | `(string, error)` | The same as `Resolve`. |
| `ParseQuery(string query)` | `(string, error)` | JSON array of `[name, value]` pairs. |
| `BuildQuery(string json)` | `(string, error)` | Query string from such an array. |
| `GetScheme(string url)` | `(string, error)` | Scheme. |
| `GetHost(string url)` | `(string, error)` | Host. |
| `GetPort(string url)` | `(int, error)` | Port, or the default of the scheme. |
| `GetPath(string url)` | `(string, error)` | Path. |
| `GetFragment(string url)` | `(string, error)` | Fragment, or `""`. |
| `GetOrigin(string url)` | `(string, error)` | Origin. |

## color: Colors

`@use color`

Channels are `float64` from 0 to 1: `[r, g, b]` or `[r, g, b, a]`. HSL is `[hue 0..360, saturation, lightness]`.

| Function | Result | |
|---|---|---|
| `ParseHex(string text)` | `(float64[], error)` | Channels of `#RGB`, `#RGBA`, `#RRGGBB` or `#RRGGBBAA`. |
| `ToHex(float64[] color)` | `(string, error)` | `#RRGGBB` or `#RRGGBBAA`. |
| `RgbToHsl(float64[] rgb)` | `(float64[], error)` | HSL. |
| `HslToRgb(float64[] hsl)` | `(float64[], error)` | RGB. |
| `Interpolate(float64[] from, float64[] to, float64 t)` | `(float64[], error)` | Mix, `t` from 0 to 1. |
| `Contrast(float64[] a, float64[] b)` | `(float64, error)` | WCAG contrast ratio of two RGB colors. |

## geometry: 2D geometry

`@use geometry`

A point or vector is `[x, y]`. A rectangle is `[x, y, width, height]`.

| Function | Result | |
|---|---|---|
| `Distance(float64[] a, float64[] b)` | `(float64, error)` | Distance between points. |
| `Dot(float64[] a, float64[] b)` | `(float64, error)` | Dot product. |
| `Cross(float64[] a, float64[] b)` | `(float64, error)` | Cross product (a number). |
| `Add(float64[] a, float64[] b)` | `(float64[], error)` | Sum of vectors. |
| `Sub(float64[] a, float64[] b)` | `(float64[], error)` | Difference of vectors. |
| `Scale(float64[] v, float64 factor)` | `(float64[], error)` | Scaled vector. |
| `Normalize(float64[] v)` | `(float64[], error)` | Vector of length 1. |
| `Contains(float64[] rectangle, float64[] point)` | `(bool, error)` | Whether the point is inside or on the edge. |
| `Intersection(float64[] a, float64[] b)` | `(float64[], error)` | Common rectangle, or an empty list. |
| `Collides(float64[] a, float64[] b)` | `(bool, error)` | Whether two rectangles overlap or touch. |
| `Length(float64[] v)` | `(float64, error)` | Length of a vector. |

## random: Repeatable pseudo-random numbers

`@use random`

The same seed and index always give the same number. Not for keys or secrets; use `crypto::random` for those.

| Function | Result | |
|---|---|---|
| `Next(int seed, int index)` | `(int, error)` | Any `int`. |
| `Float(int seed, int index)` | `(float64, error)` | From 0 up to, not including, 1. |
| `Range(int seed, int index, int min, int max)` | `(int, error)` | From `min` up to, not including, `max`. |

## bigint: Large integers

`@use bigint`

Numbers are decimal text with up to 1024 digits.

| Function | Result | |
|---|---|---|
| `Normalize(string a)` | `(string, error)` | Canonical text. |
| `Add(string a, string b)` | `(string, error)` | Sum. |
| `Sub(string a, string b)` | `(string, error)` | Difference. |
| `Mul(string a, string b)` | `(string, error)` | Product. |
| `Div(string a, string b)` | `(string, error)` | Quotient, cut toward zero. |
| `Mod(string a, string b)` | `(string, error)` | Remainder with the sign of `a`. |
| `Compare(string a, string b)` | `(int, error)` | -1, 0 or 1. |
| `Pow(string a, int exponent)` | `(string, error)` | Power. |
| `Negate(string a)` | `(string, error)` | `-a`. |
| `Abs(string a)` | `(string, error)` | Absolute value. |

## regex: Regular expressions

`@use regex`

Syntax of the Rust `regex` crate. In a replacement, `$1` or `${name}` inserts a group and `$$` a dollar sign.

| Function | Result | |
|---|---|---|
| `Validate(string pattern)` | `bool` | Whether the pattern is valid. |
| `Match(string pattern, string s)` | `(bool, error)` | Whether it matches somewhere. |
| `Find(string pattern, string s)` | `(string[], error)` | The first match as a list of one, or empty. |
| `FindAll(string pattern, string s)` | `(string[], error)` | All matches. |
| `Replace(string pattern, string s, string replacement)` | `(string, error)` | Replace the first match. |
| `ReplaceAll(string pattern, string s, string replacement)` | `(string, error)` | Replace all matches. |
| `Split(string pattern, string s)` | `(string[], error)` | Pieces between matches. |
| `Capture(string pattern, string s)` | `(string[], error)` | Groups of the first match; index 0 is the whole match. |

## crypto/hash: Hash functions

`@use std::crypto::hash`

| Function | Result | |
|---|---|---|
| `Sha256(byte[] data)` | `byte[]` | SHA-256. |
| `Sha384(byte[] data)` | `byte[]` | SHA-384. |
| `Sha512(byte[] data)` | `byte[]` | SHA-512. |
| `Sha3_224(byte[] data)` | `byte[]` | SHA3-224. |
| `Sha3_256(byte[] data)` | `byte[]` | SHA3-256. |
| `Sha3_384(byte[] data)` | `byte[]` | SHA3-384. |
| `Sha3_512(byte[] data)` | `byte[]` | SHA3-512. |
| `Blake2b512(byte[] data)` | `byte[]` | BLAKE2b-512. |
| `Blake2s256(byte[] data)` | `byte[]` | BLAKE2s-256. |
| `Ripemd160(byte[] data)` | `byte[]` | RIPEMD-160. |
| `Shake128(byte[] data, int length)` | `(byte[], error)` | SHAKE128 with `length` output bytes. |
| `Shake256(byte[] data, int length)` | `(byte[], error)` | SHAKE256 with `length` output bytes. |
| `Blake3(byte[] data)` | `byte[]` | BLAKE3, 32 bytes. |

## compression: Compression

`@use compression`

`maxSize` limits the output; a larger result is an error.

| Function | Result | |
|---|---|---|
| `DeflateCompress(byte[] data)` | `(byte[], error)` | Raw DEFLATE. |
| `DeflateDecompress(byte[] data, int maxSize)` | `(byte[], error)` | Read DEFLATE. |
| `GzipCompress(byte[] data)` | `(byte[], error)` | gzip. |
| `GzipDecompress(byte[] data, int maxSize)` | `(byte[], error)` | Read gzip and check it. |
| `ZstdCompress(byte[] data)` | `(byte[], error)` | Zstandard. |
| `ZstdDecompress(byte[] data, int maxSize)` | `(byte[], error)` | Read Zstandard. |

## cbor: CBOR

`@use cbor`

`Encode` and `Decode` convert JSON. The `Typed` forms use tagged JSON such as `["int","5"]`, `["bytes","…base64…"]`, `["array",[…]]` or `["map",[[key,value]]]`, which also covers values JSON cannot express.

| Function | Result | |
|---|---|---|
| `Encode(string json)` | `(byte[], error)` | CBOR of JSON. |
| `Decode(byte[] data)` | `(string, error)` | JSON of CBOR. |
| `EncodeBytes(byte[] data)` | `(byte[], error)` | A CBOR byte string. |
| `DecodeBytes(byte[] data)` | `(byte[], error)` | Content of a byte string. |
| `EncodeTag(int tag, string json)` | `(byte[], error)` | A tagged value. |
| `DecodeTag(byte[] data)` | `(string[], error)` | `[tag, json]`. |
| `EncodeTyped(string typedJson)` | `(byte[], error)` | CBOR of tagged JSON. |
| `DecodeTyped(byte[] data)` | `(string, error)` | Tagged JSON of CBOR. |

## msgpack: MessagePack

`@use msgpack`

The `Typed` forms use the same tagged JSON as `cbor`.

| Function | Result | |
|---|---|---|
| `Encode(string json)` | `(byte[], error)` | MessagePack of JSON. |
| `Decode(byte[] data)` | `(string, error)` | JSON of MessagePack. |
| `EncodeBytes(byte[] data)` | `(byte[], error)` | A binary value. |
| `DecodeBytes(byte[] data)` | `(byte[], error)` | Content of a binary value. |
| `EncodeExtension(int type, byte[] data)` | `(byte[], error)` | Extension value, type -128 to 127. |
| `DecodeExtension(byte[] data)` | `(byte[][], error)` | `[[type byte], data]`. |
| `EncodeTimestamp(int seconds, int nanoseconds)` | `(byte[], error)` | Timestamp extension. |
| `DecodeTimestamp(byte[] data)` | `(int[], error)` | `[seconds, nanoseconds]`. |
| `EncodeTyped(string typedJson)` | `(byte[], error)` | MessagePack of tagged JSON. |
| `DecodeTyped(byte[] data)` | `(string, error)` | Tagged JSON of MessagePack. |

## ini: INI files

`@use ini`

A row is `[section, key, value]`. Lines starting with `;` or `#` are comments.

| Function | Result | |
|---|---|---|
| `Decode(string text)` | `(string[][], error)` | All entries as rows. |
| `Encode(string[][] rows)` | `(string, error)` | INI text. Rows of one section must be next to each other. |
| `Validate(string text)` | `bool` | Whether the text is accepted. |
| `Normalize(string text)` | `(string, error)` | Rewritten without comments. |
| `Get(string text, string section, string key)` | `(string, error)` | One value. |

## html: HTML

`@use html`

| Function | Result | |
|---|---|---|
| `Escape(string text)` | `(string, error)` | Escape `& < > " '`. |

## bitcoin: Bitcoin keys and addresses

`@use bitcoin`

`network` is `"mainnet"`, `"testnet"` or `"regtest"`. Mnemonic languages are `en`, `ja`, `ko`, `es`, `fr`, `it`, `cs`, `pt`, `zh-Hans`, `zh-Hant`. These functions compute keys and addresses; they do not talk to the Bitcoin network.

| Function | Result | |
|---|---|---|
| `P2pkhAddress(string network, byte[] hash20)` | `(string, error)` | Legacy address of a public key hash. |
| `P2shAddress(string network, byte[] hash20)` | `(string, error)` | Address of a script hash. |
| `WitnessAddress(string network, int version, byte[] program)` | `(string, error)` | SegWit or Taproot address. |
| `AddressKind(string network, string address)` | `(string, error)` | `"P2PKH"`, `"P2SH"`, `"P2WPKH"`, `"P2WSH"` or `"P2TR"`. |
| `ValidateAddress(string network, string address)` | `bool` | Whether the address is valid on that network. |
| `WifEncode(string network, byte[] private, bool compressed)` | `(string, error)` | Private key as WIF. |
| `WifDecode(string network, string wif, bool compressed)` | `(byte[], error)` | Private key of a WIF text. |
| `WalletPath(string network, int purpose, int account, int change, int index)` | `(string, error)` | Derivation path; purpose 44, 49, 84 or 86. |
| `ParseDerivationPath(string path)` | `(int[], error)` | Indices of a path such as `m/84'/0'/0'/0/0`; hardened ones have 2^31 added. |
| `MnemonicFromEntropy(string language, byte[] entropy)` | `(string, error)` | Recovery words for 16, 20, 24, 28 or 32 bytes. |
| `MnemonicGenerate(string language, int words)` | `(string, error)` | New recovery words: 12, 15, 18, 21 or 24. |
| `MnemonicValid(string language, string phrase)` | `bool` | Whether words and checksum are valid. |
| `MnemonicSeed(string language, string phrase, string passphrase)` | `(byte[], error)` | The 64 byte seed. |
| `DerivePrivate(string network, byte[] seed, string path)` | `(string, error)` | Extended private key (BIP-32). |
| `Neuter(string network, string extendedPrivate)` | `(string, error)` | Extended public key. |
| `DerivePublic(string network, string extendedPublic, string relativePath)` | `(string, error)` | Child public key; no hardened steps. |
| `ExtendedPrivateScalar(string network, string extendedPrivate)` | `(byte[], error)` | The 32 byte private key inside. |
| `GeneratePrivate()` | `(byte[], error)` | New private key. |
| `PublicKey(byte[] private)` | `(byte[], error)` | Compressed public key. |
| `EcdsaSign(byte[] private, byte[] digest32)` | `(byte[], error)` | DER signature. |
| `EcdsaVerify(byte[] public, byte[] digest32, byte[] signature)` | `bool` | Check; requires a low-S signature. |
| `SchnorrPublicKey(byte[] private)` | `(byte[], error)` | 32 byte public key. |
| `SchnorrSign(byte[] private, byte[] digest32)` | `(byte[], error)` | BIP-340 signature. |
| `SchnorrVerify(byte[] public32, byte[] digest32, byte[] signature)` | `bool` | Check. |
| `ConvertExtendedKey(string network, string key, int purpose)` | `(string, error)` | Convert between `xprv`/`xpub` style and the prefixes of purpose 49 or 84. |
| `ExtendedPublicKey(string network, string extendedKey)` | `(byte[], error)` | The public key bytes of an extended key. |
| `DeriveChildPrivate(string network, string extendedPrivate, string relativePath)` | `(string, error)` | Child private key. |
| `TaprootOutputKey(byte[] internalKey32, byte[] merkleRoot)` | `(byte[], error)` | Tweaked public key; the root is empty or 32 bytes. |
| `TaprootPrivateKey(byte[] private32, byte[] merkleRoot)` | `(byte[], error)` | Tweaked private key. |
| `AddressFromPublicKey(string network, int purpose, byte[] publicKey)` | `(string, error)` | Address for purpose 44, 49, 84 or 86. |
| `AddressFromScript(string network, byte[] script, bool witness)` | `(string, error)` | Address of a script (`witness` selects P2WSH instead of P2SH). |

## crypto/random: Secure random bytes

`@use std::crypto::random`

| Function | Result | |
|---|---|---|
| `Bytes(int length)` | `(byte[], error)` | At least 1 byte from the system's secure random source. |

## crypto/ecc: Elliptic curves

`@use std::crypto::ecc`

Private keys have 32 bytes (P-384: 48). Public keys are returned compressed (SEC1). ECDSA signs a digest of the same length as the private key and returns DER. Schnorr follows Bitcoin: 32 byte public keys and digests.

| Function | Result | |
|---|---|---|
| `Secp256k1GeneratePrivate()` | `(byte[], error)` | New private key. |
| `Secp256k1PublicKey(byte[] private)` | `(byte[], error)` | Public key. |
| `Secp256k1EcdsaSign(byte[] private, byte[] digest)` | `(byte[], error)` | Sign. |
| `Secp256k1EcdsaVerify(byte[] public, byte[] digest, byte[] signature)` | `bool` | Check. |
| `Secp256k1SchnorrPublicKey(byte[] private)` | `(byte[], error)` | Public key for Schnorr. |
| `Secp256k1SchnorrSign(byte[] private, byte[] digest)` | `(byte[], error)` | Sign. |
| `Secp256k1SchnorrVerify(byte[] public, byte[] digest, byte[] signature)` | `bool` | Check. |
| `P256GeneratePrivate()` | `(byte[], error)` | New private key. |
| `P256PublicKey(byte[] private)` | `(byte[], error)` | Public key. |
| `P256EcdsaSign(byte[] private, byte[] digest)` | `(byte[], error)` | Sign. |
| `P256EcdsaVerify(byte[] public, byte[] digest, byte[] signature)` | `bool` | Check. |
| `P256Ecdh(byte[] private, byte[] peerPublic)` | `(byte[], error)` | Shared secret. |
| `P384GeneratePrivate()` | `(byte[], error)` | New private key. |
| `P384PublicKey(byte[] private)` | `(byte[], error)` | Public key. |
| `P384EcdsaSign(byte[] private, byte[] digest)` | `(byte[], error)` | Sign. |
| `P384EcdsaVerify(byte[] public, byte[] digest, byte[] signature)` | `bool` | Check. |
| `P384Ecdh(byte[] private, byte[] peerPublic)` | `(byte[], error)` | Shared secret. |
| `Secp256k1Ecdh(byte[] private, byte[] peerPublic)` | `(byte[], error)` | Shared secret. |

## crypto/x25519: X25519 key exchange

`@use std::crypto::x25519`

Keys and the shared secret have 32 bytes.

| Function | Result | |
|---|---|---|
| `GeneratePrivate()` | `(byte[], error)` | New private key. |
| `PublicKey(byte[] private)` | `(byte[], error)` | Its public key. |
| `SharedSecret(byte[] private, byte[] peerPublic)` | `(byte[], error)` | Shared secret. |

## crypto/pqc/mlkem: ML-KEM-768 (post-quantum key encapsulation)

`@use std::crypto::pqc::mlkem`

| Function | Result | |
|---|---|---|
| `KeyGen()` | `(byte[][], error)` | `[publicKey 1184 bytes, privateKey 2400 bytes]`. |
| `Encapsulate(byte[] publicKey)` | `(byte[][], error)` | `[ciphertext 1088 bytes, sharedSecret]`. |
| `Decapsulate(byte[] privateKey, byte[] ciphertext)` | `(byte[], error)` | Shared secret. |

## crypto/pqc/mldsa: ML-DSA-65 (post-quantum signatures)

`@use std::crypto::pqc::mldsa`

Public key 1952 bytes, private key 4032, signature 3309. `context` is up to 255 bytes.

| Function | Result | |
|---|---|---|
| `KeyGen()` | `(byte[][], error)` | `[publicKey, privateKey]`. |
| `Sign(byte[] privateKey, byte[] message, byte[] context)` | `(byte[], error)` | Sign. |
| `Verify(byte[] publicKey, byte[] message, byte[] context, byte[] signature)` | `bool` | Check. |

## crypto/pqc/slhdsa: SLH-DSA-SHA2-128f (post-quantum signatures)

`@use std::crypto::pqc::slhdsa`

Public key 32 bytes, private key 64, signature 17,088. `context` is up to 255 bytes.

| Function | Result | |
|---|---|---|
| `KeyGen()` | `(byte[][], error)` | `[publicKey, privateKey]`. |
| `Sign(byte[] privateKey, byte[] message, byte[] context)` | `(byte[], error)` | Sign. |
| `Verify(byte[] publicKey, byte[] message, byte[] context, byte[] signature)` | `bool` | Check. |

## crypto/hybrid: X25519 combined with ML-KEM-768

`@use std::crypto::hybrid`

| Function | Result | |
|---|---|---|
| `X25519MlKem768Client()` | `(byte[][], error)` | `[clientShare, clientPrivate]`. |
| `X25519MlKem768Server(byte[] clientShare)` | `(byte[][], error)` | `[serverShare, sharedSecret]`. |
| `X25519MlKem768Finish(byte[] clientPrivate, byte[] serverShare)` | `(byte[], error)` | The same shared secret on the client. |

## crypto/ed25519: Ed25519 signatures

`@use std::crypto::ed25519`

Private and public keys have 32 bytes, signatures 64.

| Function | Result | |
|---|---|---|
| `GeneratePrivate()` | `(byte[], error)` | New private key. |
| `PublicKey(byte[] private)` | `(byte[], error)` | Its public key. |
| `Sign(byte[] private, byte[] message)` | `(byte[], error)` | Sign. |
| `Verify(byte[] public, byte[] message, byte[] signature)` | `bool` | Check a signature. |

## crypto/aes: AES-GCM

`@use std::crypto::aes`

`Seal` creates a random nonce and returns nonce (12 bytes), ciphertext and tag (16 bytes) as one list. `aad` is extra data that is authenticated but not encrypted. Keys have 16 or 32 bytes.

| Function | Result | |
|---|---|---|
| `Aes128GcmSeal(byte[] key, byte[] plaintext, byte[] aad)` | `(byte[], error)` | Encrypt. |
| `Aes128GcmOpen(byte[] key, byte[] sealed, byte[] aad)` | `(byte[], error)` | Check and decrypt. |
| `Aes256GcmSeal(byte[] key, byte[] plaintext, byte[] aad)` | `(byte[], error)` | Encrypt. |
| `Aes256GcmOpen(byte[] key, byte[] sealed, byte[] aad)` | `(byte[], error)` | Check and decrypt. |

## crypto/chacha: ChaCha20-Poly1305

`@use std::crypto::chacha`

Same layout as `aes`, with a 32 byte key.

| Function | Result | |
|---|---|---|
| `ChaCha20Poly1305Seal(byte[] key, byte[] plaintext, byte[] aad)` | `(byte[], error)` | Encrypt. |
| `ChaCha20Poly1305Open(byte[] key, byte[] sealed, byte[] aad)` | `(byte[], error)` | Check and decrypt. |

## crypto/hmac: Message authentication

`@use std::crypto::hmac`

| Function | Result | |
|---|---|---|
| `Sha256(byte[] key, byte[] message)` | `(byte[], error)` | HMAC-SHA-256. |
| `VerifySha256(byte[] key, byte[] message, byte[] tag)` | `(bool, error)` | Check a tag. |
| `Sha384(byte[] key, byte[] message)` | `(byte[], error)` | HMAC-SHA-384. |
| `VerifySha384(byte[] key, byte[] message, byte[] tag)` | `(bool, error)` | Check a tag. |
| `Sha512(byte[] key, byte[] message)` | `(byte[], error)` | HMAC-SHA-512. |
| `VerifySha512(byte[] key, byte[] message, byte[] tag)` | `(bool, error)` | Check a tag. |

## crypto/kdf: Deriving keys

`@use std::crypto::kdf`

| Function | Result | |
|---|---|---|
| `HkdfSha256(byte[] inputKey, byte[] salt, byte[] info, int length)` | `(byte[], error)` | HKDF. |
| `HkdfSha384(byte[] inputKey, byte[] salt, byte[] info, int length)` | `(byte[], error)` | HKDF. |
| `HkdfSha512(byte[] inputKey, byte[] salt, byte[] info, int length)` | `(byte[], error)` | HKDF. |
| `Pbkdf2Sha256(byte[] password, byte[] salt)` | `(byte[], error)` | 32 bytes, 600,000 rounds. Salt of at least 16 bytes. |
| `Argon2id(byte[] password, byte[] salt)` | `(byte[], error)` | 32 bytes, 19 MiB of memory, 2 passes. Salt of at least 16 bytes. |

## crypto/keys: Key file formats

`@use std::crypto::keys`

PKCS#8 holds private keys, SPKI public keys, as DER bytes or PEM text. Importing gives back the raw key.

| Function | Result | |
|---|---|---|
| `P256ExportPkcs8Der(byte[] privateKey)` | `(byte[], error)` | P256 private key as PKCS#8 DER. |
| `P256ImportPkcs8Der(byte[] der)` | `(byte[], error)` | P256 private key from PKCS#8 DER. |
| `P256ExportPkcs8Pem(byte[] privateKey)` | `(string, error)` | P256 private key as PKCS#8 PEM. |
| `P256ImportPkcs8Pem(string pem)` | `(byte[], error)` | P256 private key from PKCS#8 PEM. |
| `P384ExportPkcs8Der(byte[] privateKey)` | `(byte[], error)` | P384 private key as PKCS#8 DER. |
| `P384ImportPkcs8Der(byte[] der)` | `(byte[], error)` | P384 private key from PKCS#8 DER. |
| `P384ExportPkcs8Pem(byte[] privateKey)` | `(string, error)` | P384 private key as PKCS#8 PEM. |
| `P384ImportPkcs8Pem(string pem)` | `(byte[], error)` | P384 private key from PKCS#8 PEM. |
| `P256ExportSpkiDer(byte[] publicKey)` | `(byte[], error)` | P256 public key as SPKI DER. |
| `P256ImportSpkiDer(byte[] der)` | `(byte[], error)` | P256 public key from SPKI DER. |
| `P256ExportSpkiPem(byte[] publicKey)` | `(string, error)` | P256 public key as SPKI PEM. |
| `P256ImportSpkiPem(string pem)` | `(byte[], error)` | P256 public key from SPKI PEM. |
| `P384ExportSpkiDer(byte[] publicKey)` | `(byte[], error)` | P384 public key as SPKI DER. |
| `P384ImportSpkiDer(byte[] der)` | `(byte[], error)` | P384 public key from SPKI DER. |
| `P384ExportSpkiPem(byte[] publicKey)` | `(string, error)` | P384 public key as SPKI PEM. |
| `P384ImportSpkiPem(string pem)` | `(byte[], error)` | P384 public key from SPKI PEM. |
| `Secp256k1ExportPkcs8Der(byte[] privateKey)` | `(byte[], error)` | Secp256k1 private key as PKCS#8 DER. |
| `Secp256k1ImportPkcs8Der(byte[] der)` | `(byte[], error)` | Secp256k1 private key from PKCS#8 DER. |
| `Secp256k1ExportPkcs8Pem(byte[] privateKey)` | `(string, error)` | Secp256k1 private key as PKCS#8 PEM. |
| `Secp256k1ImportPkcs8Pem(string pem)` | `(byte[], error)` | Secp256k1 private key from PKCS#8 PEM. |
| `Secp256k1ExportSpkiDer(byte[] publicKey)` | `(byte[], error)` | Secp256k1 public key as SPKI DER. |
| `Secp256k1ImportSpkiDer(byte[] der)` | `(byte[], error)` | Secp256k1 public key from SPKI DER. |
| `Secp256k1ExportSpkiPem(byte[] publicKey)` | `(string, error)` | Secp256k1 public key as SPKI PEM. |
| `Secp256k1ImportSpkiPem(string pem)` | `(byte[], error)` | Secp256k1 public key from SPKI PEM. |
| `Ed25519ExportPkcs8Der(byte[] privateKey)` | `(byte[], error)` | Ed25519 private key as PKCS#8 DER. |
| `X25519ExportPkcs8Der(byte[] privateKey)` | `(byte[], error)` | X25519 private key as PKCS#8 DER. |
| `Ed25519ImportPkcs8Der(byte[] der)` | `(byte[], error)` | Ed25519 private key from PKCS#8 DER. |
| `X25519ImportPkcs8Der(byte[] der)` | `(byte[], error)` | X25519 private key from PKCS#8 DER. |
| `Ed25519ExportPkcs8Pem(byte[] privateKey)` | `(string, error)` | Ed25519 private key as PKCS#8 PEM. |
| `X25519ExportPkcs8Pem(byte[] privateKey)` | `(string, error)` | X25519 private key as PKCS#8 PEM. |
| `Ed25519ImportPkcs8Pem(string pem)` | `(byte[], error)` | Ed25519 private key from PKCS#8 PEM. |
| `X25519ImportPkcs8Pem(string pem)` | `(byte[], error)` | X25519 private key from PKCS#8 PEM. |
| `Ed25519ExportSpkiDer(byte[] publicKey)` | `(byte[], error)` | Ed25519 public key as SPKI DER. |
| `X25519ExportSpkiDer(byte[] publicKey)` | `(byte[], error)` | X25519 public key as SPKI DER. |
| `Ed25519ImportSpkiDer(byte[] der)` | `(byte[], error)` | Ed25519 public key from SPKI DER. |
| `X25519ImportSpkiDer(byte[] der)` | `(byte[], error)` | X25519 public key from SPKI DER. |
| `Ed25519ExportSpkiPem(byte[] publicKey)` | `(string, error)` | Ed25519 public key as SPKI PEM. |
| `X25519ExportSpkiPem(byte[] publicKey)` | `(string, error)` | X25519 public key as SPKI PEM. |
| `Ed25519ImportSpkiPem(string pem)` | `(byte[], error)` | Ed25519 public key from SPKI PEM. |
| `X25519ImportSpkiPem(string pem)` | `(byte[], error)` | X25519 public key from SPKI PEM. |

## crypto/jwt: Signed and encrypted tokens (JWT, JWS, JWE)

`@use std::crypto::jwt`

The payload of a signature is a JSON object. HMAC keys need at least 32, 48 or 64 bytes. ES keys are the keys of `ecc`, Ed25519 keys those of `ed25519`. RSA keys are PKCS#8 DER (private) and SPKI DER (public). The `Claims` forms require `iss`, `aud` and `exp` to match and check `nbf` and `iat`; `now` is in seconds.

| Function | Result | |
|---|---|---|
| `SignHs256(byte[] key, string claimsJson)` | `(string, error)` | Signed HS256 token. |
| `VerifyHs256(byte[] key, string token)` | `(string, error)` | Payload of a valid HS256 token; claims are not checked. |
| `EncryptDirA256Gcm(byte[] key32, byte[] payload)` | `(string, error)` | Encrypted token with a shared key. |
| `DecryptDirA256Gcm(byte[] key32, string token)` | `(byte[], error)` | Read it. |
| `SignHs384(byte[] key, string claimsJson)` | `(string, error)` | Signed HS384 token. |
| `VerifyHs384(byte[] key, string token)` | `(string, error)` | Payload of a valid HS384 token; claims are not checked. |
| `SignHs512(byte[] key, string claimsJson)` | `(string, error)` | Signed HS512 token. |
| `VerifyHs512(byte[] key, string token)` | `(string, error)` | Payload of a valid HS512 token; claims are not checked. |
| `VerifyHs256Claims(byte[] key, string token, string issuer, string audience, int now)` | `(string, error)` | Payload of a valid HS256 token, after checking the claims. |
| `VerifyHs384Claims(byte[] key, string token, string issuer, string audience, int now)` | `(string, error)` | Payload of a valid HS384 token, after checking the claims. |
| `VerifyHs512Claims(byte[] key, string token, string issuer, string audience, int now)` | `(string, error)` | Payload of a valid HS512 token, after checking the claims. |
| `SignEs256(byte[] privateKey, string claimsJson)` | `(string, error)` | Signed ES256 token. |
| `VerifyEs256(byte[] publicKey, string token)` | `(string, error)` | Payload of a valid ES256 token; claims are not checked. |
| `VerifyEs256Claims(byte[] publicKey, string token, string issuer, string audience, int now)` | `(string, error)` | Payload of a valid ES256 token, after checking the claims. |
| `SignEs384(byte[] privateKey, string claimsJson)` | `(string, error)` | Signed ES384 token. |
| `VerifyEs384(byte[] publicKey, string token)` | `(string, error)` | Payload of a valid ES384 token; claims are not checked. |
| `VerifyEs384Claims(byte[] publicKey, string token, string issuer, string audience, int now)` | `(string, error)` | Payload of a valid ES384 token, after checking the claims. |
| `SignEd25519(byte[] privateKey, string claimsJson)` | `(string, error)` | Signed EdDSA (Ed25519) token. |
| `VerifyEd25519(byte[] publicKey, string token)` | `(string, error)` | Payload of a valid EdDSA (Ed25519) token; claims are not checked. |
| `VerifyEd25519Claims(byte[] publicKey, string token, string issuer, string audience, int now)` | `(string, error)` | Payload of a valid EdDSA (Ed25519) token, after checking the claims. |
| `SignPs256(byte[] privateKey, string claimsJson)` | `(string, error)` | Signed PS256 token. |
| `VerifyPs256(byte[] publicKey, string token)` | `(string, error)` | Payload of a valid PS256 token; claims are not checked. |
| `VerifyPs256Claims(byte[] publicKey, string token, string issuer, string audience, int now)` | `(string, error)` | Payload of a valid PS256 token, after checking the claims. |
| `SignPs384(byte[] privateKey, string claimsJson)` | `(string, error)` | Signed PS384 token. |
| `VerifyPs384(byte[] publicKey, string token)` | `(string, error)` | Payload of a valid PS384 token; claims are not checked. |
| `VerifyPs384Claims(byte[] publicKey, string token, string issuer, string audience, int now)` | `(string, error)` | Payload of a valid PS384 token, after checking the claims. |
| `SignPs512(byte[] privateKey, string claimsJson)` | `(string, error)` | Signed PS512 token. |
| `VerifyPs512(byte[] publicKey, string token)` | `(string, error)` | Payload of a valid PS512 token; claims are not checked. |
| `VerifyPs512Claims(byte[] publicKey, string token, string issuer, string audience, int now)` | `(string, error)` | Payload of a valid PS512 token, after checking the claims. |
| `EncryptRsaOaep256A256Gcm(byte[] rsaPublicKey, byte[] payload)` | `(string, error)` | Encrypted token for an RSA key. |
| `DecryptRsaOaep256A256Gcm(byte[] rsaPrivateKey, string token)` | `(byte[], error)` | Read it. |

## crypto/utils: Handling secrets

`@use std::crypto::utils`

| Function | Result | |
|---|---|---|
| `SecureZeroize(byte[] data)` | `bool` | Overwrite the bytes and leave the variable, field or element you pass empty. Returns `false` if another value still holds the same bytes; those are then not overwritten. |
| `ConstantTimeEqual(byte[] a, byte[] b)` | `bool` | Compare without leaking where they differ. |

```nexa
@use std::crypto::utils

fn Main() {
	byte[] key = byte[]{1, 2, 3};
	bool wiped = utils::SecureZeroize(key);
}
```

Here `wiped` is `true` and `key` is empty. The result is `false` when:

- another variable was assigned the same bytes (`byte[] copy = key;`),
- the bytes arrived as a function parameter, because the caller still holds them,
- module state still has the value it was declared with.

Passing a slice such as `key[0:16]` overwrites only the new copy. In NexaAssembly the
function receives a value and does not change any variable.

## archive: ZIP and TAR in memory

`@use archive`

An archive is a map from file name to content. Flat names use letters, digits, `.`, `_` and `-`. The `Tree` forms also allow folders with `/`. `maxSize` limits the unpacked size.

| Function | Result | |
|---|---|---|
| `ZipEncode(map[string, byte[]] files)` | `(byte[], error)` | ZIP without compression. |
| `ZipDecode(byte[] data, int maxSize)` | `(map[string, byte[]], error)` | Read a ZIP. |
| `TarEncode(map[string, byte[]] files)` | `(byte[], error)` | TAR. |
| `TarDecode(byte[] data, int maxSize)` | `(map[string, byte[]], error)` | Read a TAR. |
| `ZipEncodeCompressed(map[string, byte[]] files)` | `(byte[], error)` | ZIP with DEFLATE. |
| `ZipEncodeTree(map[string, byte[]] files)` | `(byte[], error)` | Compressed ZIP with folders. |
| `TarEncodeTree(map[string, byte[]] files)` | `(byte[], error)` | TAR with folders. |
| `ZipDecodeTree(byte[] data, int maxSize)` | `(map[string, byte[]], error)` | Read a ZIP with folders. |
| `TarDecodeTree(byte[] data, int maxSize)` | `(map[string, byte[]], error)` | Read a TAR with folders. |

## xml: XML

`@use xml`

No DTD, namespaces or processing instructions. A tree is JSON with `name`, `attributes` and `children`.

| Function | Result | |
|---|---|---|
| `Parse(string xml)` | `(string, error)` | Tree as JSON. |
| `Encode(string json)` | `(string, error)` | XML from a tree. |
| `Validate(string xml)` | `bool` | Whether it is accepted. |
| `Escape(string text)` | `(string, error)` | Escape special characters. |
| `Unescape(string text)` | `(string, error)` | Reverse escaping. |
| `Format(string xml)` | `(string, error)` | Indented. |
| `Minify(string xml)` | `(string, error)` | Without extra white space added. |
| `Select(string xml, string path)` | `(string, error)` | JSON array of the elements at a path such as `"/list/item"`. |

## yaml: YAML

`@use yaml`

No aliases, anchors or tags. Values are exchanged as JSON text.

| Function | Result | |
|---|---|---|
| `Parse(string yaml)` | `(string, error)` | One document as JSON. |
| `Encode(string json)` | `(string, error)` | YAML from JSON. |
| `Validate(string yaml)` | `bool` | Whether it is accepted. |
| `ToJson(string yaml)` | `(string, error)` | The same as `Parse`. |
| `FromJson(string json)` | `(string, error)` | The same as `Encode`. |
| `ParseAll(string yaml)` | `(string, error)` | All documents as a JSON array. |

## toml: TOML

`@use toml`

Values are exchanged as JSON text. `Parse` and `Encode` mark date-times so that they survive a round trip; `ToJson` and `FromJson` do not. TOML has no `null`.

| Function | Result | |
|---|---|---|
| `Parse(string toml)` | `(string, error)` | JSON with marked date-times. |
| `Encode(string json)` | `(string, error)` | TOML from such JSON. |
| `Validate(string toml)` | `bool` | Whether it is accepted. |
| `ToJson(string toml)` | `(string, error)` | Plain JSON. |
| `FromJson(string json)` | `(string, error)` | TOML from plain JSON. |

## markdown: Markdown

`@use markdown`

CommonMark with tables, task lists and strikethrough.

| Function | Result | |
|---|---|---|
| `Parse(string markdown)` | `(string, error)` | Parsing events as a JSON array. |
| `ToHtml(string markdown)` | `(string, error)` | HTML. Raw HTML is escaped, images are left out and only `http`, `https` and `#` links are kept. |
| `ToPlainText(string markdown)` | `(string, error)` | Text without markup. |
| `Escape(string text)` | `(string, error)` | Escape punctuation so it is shown literally. |
| `ExtractLinks(string markdown)` | `(string[], error)` | Link targets. |
| `ExtractHeadings(string markdown)` | `(string[], error)` | Heading texts. |
| `ExtractImages(string markdown)` | `(string[], error)` | Image targets. |

## sort: Sorting

`@use sort`

| Function | Result | |
|---|---|---|
| `Ints(int[] values)` | `int[]` | Ascending order, as a new list. |
| `Strings(string[] values)` | `string[]` | Ascending order, as a new list. |

## search: Searching

`@use search`

| Function | Result | |
|---|---|---|
| `ContainsInt(int[] values, int wanted)` | `bool` | Whether the value occurs. |
| `ContainsString(string[] values, string wanted)` | `bool` | Whether the value occurs. |
| `IndexInt(int[] values, int wanted)` | `int` | First position, or -1. |
| `IndexString(string[] values, string wanted)` | `int` | First position, or -1. |
| `IndexText(string s, string part)` | `int` | Character position in a text, or -1. |
| `ContainsText(string s, string part)` | `bool` | Whether a text contains `part`. |
| `BinarySearchInt(int[] sorted, int wanted)` | `(int, error)` | Position in an ascending list, or -1. Unsorted input is an error. |
| `BinarySearchString(string[] sorted, string wanted)` | `(int, error)` | Position in an ascending list, or -1. Unsorted input is an error. |

## unicode: Unicode

`@use unicode`

| Function | Result | |
|---|---|---|
| `Utf8Encode(string text)` | `(byte[], error)` | UTF-8 bytes. |
| `Utf8Decode(byte[] data)` | `(string, error)` | Text of UTF-8 bytes. |
| `ScalarCount(string s)` | `int` | Number of Unicode characters. |
| `NFC(string s)` | `(string, error)` | Normalization form C. |
| `NFD(string s)` | `(string, error)` | Normalization form D. |
| `NFKC(string s)` | `(string, error)` | Normalization form KC. |
| `NFKD(string s)` | `(string, error)` | Normalization form KD. |
| `Graphemes(string s)` | `(string[], error)` | User-visible characters (grapheme clusters). |
| `GraphemeCount(string s)` | `(int, error)` | Number of grapheme clusters. |
| `IsAlphabetic(string s)` | `bool` | Whether `s` is exactly one letter. |
| `IsNumeric(string s)` | `bool` | Whether `s` is exactly one numeric character. |
| `IsWhitespace(string s)` | `bool` | Whether `s` is exactly one white space character. |
| `IsControl(string s)` | `bool` | Whether `s` is exactly one control character. |
| `CaseFold(string s)` | `(string, error)` | Case folding for comparisons without case. |

## fs: Files

`@use fs`

Only reaches what the host has shared or allowed, see [HOSTING.md](HOSTING.md#files). A failure stops the execution; there is no `error` result. Check with `Exists` first where a file may be missing.

| Function | Result | |
|---|---|---|
| `ReadFile(string path)` | `byte[]` | Content as bytes. |
| `ReadFileRange(string path, int offset, int length)` | `byte[]` | Part of a file. |
| `WriteFile(string path, byte[] data)` | `bool` | Create or replace. |
| `WriteFileRange(string path, byte[] data, int offset)` | `bool` | Write at a position. |
| `AppendFile(string path, byte[] data)` | `bool` | Add at the end. |
| `TruncateFile(string path, int size)` | `bool` | Set the size. |
| `CreateFile(string path)` | `bool` | Create an empty new file. |
| `RemoveFile(string path)` | `bool` | Delete a file. |
| `CopyFile(string from, string to)` | `bool` | Copy. |
| `Rename(string from, string to)` | `bool` | Move or rename. |
| `Exists(string path)` | `bool` | Whether anything is there. |
| `IsFile(string path)` | `bool` | Whether it is a file. |
| `IsDirectory(string path)` | `bool` | Whether it is a directory. |
| `FileSize(string path)` | `int` | Size in bytes. |
| `FileInfo(string path)` | `(bool, int, int)` | `(isDirectory, size, modified)`; `modified` is -1 where unknown. |
| `CreateDirectory(string path)` | `bool` | Create one directory. |
| `ReadDirectory(string path)` | `string[]` | Names in the directory. |
| `RemoveDirectory(string path)` | `bool` | Delete an empty directory. |
| `ReadText(string path)` | `string` | Content as UTF-8 text. |
| `WriteText(string path, string text)` | `bool` | Create or replace with text. |

## fetch: HTTP

`@use fetch`

See [network rules](HOSTING.md#network). In an `async` function write `await`. A failure stops the execution.

| Function | Result | |
|---|---|---|
| `Request(string method, string url, map[string, string] headers, byte[] body)` | `(int, map[string, string], byte[])` | `(status, headers, body)`. Methods: GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS. |
| `GetText(string url)` | `string` | Body of a GET request. |

## dns: Name lookup

`@use dns`

| Function | Result | |
|---|---|---|
| `Resolve(string host)` | `string[]` | Addresses of a host name. |

## tcp: TCP connections

`@use tcp`

| Function | Result | |
|---|---|---|
| `Connect(string host, int port)` | `tcp::Connection` | Open a connection. |
| `Send(tcp::Connection connection, byte[] data)` | `int` | Number of bytes sent. |
| `Receive(tcp::Connection connection, int maxBytes)` | `byte[]` | Received bytes. |
| `Shutdown(tcp::Connection connection, string direction)` | `bool` | `"read"`, `"write"` or `"both"`. |
| `Close(tcp::Connection connection)` | `bool` | Close. |
| `LocalAddress(tcp::Connection connection)` | `string` | Own address. |
| `RemoteAddress(tcp::Connection connection)` | `string` | Peer address. |

## udp: UDP sockets

`@use udp`

| Function | Result | |
|---|---|---|
| `Connect(string host, int port)` | `udp::Socket` | Socket connected to one peer. |
| `Send(udp::Socket socket, byte[] data)` | `int` | Send a datagram. |
| `Receive(udp::Socket socket, int maxBytes)` | `byte[]` | Receive a datagram. |
| `Close(udp::Socket socket)` | `bool` | Close. |
| `LocalAddress(udp::Socket socket)` | `string` | Own address. |
| `RemoteAddress(udp::Socket socket)` | `string` | Peer address. |

## tls: TLS connections

`@use tls`

| Function | Result | |
|---|---|---|
| `Connect(string host, int port)` | `tls::Connection` | Open an encrypted connection. |
| `Send(tls::Connection connection, byte[] data)` | `int` | Number of bytes sent. |
| `Receive(tls::Connection connection, int maxBytes)` | `byte[]` | Received bytes. |
| `Close(tls::Connection connection)` | `bool` | Close. |
| `LocalAddress(tls::Connection connection)` | `string` | Own address. |
| `RemoteAddress(tls::Connection connection)` | `string` | Peer address. |

## websocket: WebSockets

`@use websocket`

| Function | Result | |
|---|---|---|
| `Connect(string url)` | `websocket::Connection` | Open `ws://` or `wss://`. |
| `Send(websocket::Connection connection, byte[] data)` | `int` | Send a binary message. |
| `Receive(websocket::Connection connection, int maxBytes)` | `(bool, byte[])` | `(isText, data)`. |
| `Close(websocket::Connection connection)` | `bool` | Close. |
| `SendText(websocket::Connection connection, string text)` | `int` | Send a text message. |

## ssh: SSH client

`@use ssh`

Not available in the browser.

| Function | Result | |
|---|---|---|
| `Connect(string host, int port, string user, string password, string hostKeySha256)` | `ssh::Connection` | The host key fingerprint is required: 64 hex digits. |
| `OpenChannel(ssh::Connection connection, string command)` | `ssh::Channel` | Run a command in a new channel. |
| `Send(ssh::Channel channel, byte[] data)` | `int` | Write to its input. |
| `Receive(ssh::Channel channel, int maxBytes)` | `byte[]` | Read its output. |
| `ReceiveError(ssh::Channel channel, int maxBytes)` | `byte[]` | Read its error output. |
| `SendEof(ssh::Channel channel)` | `bool` | Close its input. |
| `ExitStatus(ssh::Channel channel)` | `int` | Exit status of the command. |
| `CloseChannel(ssh::Channel channel)` | `bool` | Close the channel. |
| `Close(ssh::Connection connection)` | `bool` | Close the connection. |

## webrtc: WebRTC data channels

`@use webrtc`

Signalling (exchanging the offer and answer) is up to the program.

| Function | Result | |
|---|---|---|
| `CreatePeer()` | `webrtc::PeerConnection` | New peer connection. |
| `OpenDataChannel(webrtc::PeerConnection peer, string label)` | `webrtc::DataChannel` | Data channel. |
| `CreateOffer(webrtc::PeerConnection peer)` | `string` | SDP offer. |
| `SetAnswer(webrtc::PeerConnection peer, string answerSdp)` | `bool` | Apply the other side's answer. |
| `Send(webrtc::DataChannel channel, byte[] data)` | `int` | Send. |
| `Receive(webrtc::DataChannel channel, int maxBytes)` | `byte[]` | Receive. |
| `CloseChannel(webrtc::DataChannel channel)` | `bool` | Close the channel. |
| `ClosePeer(webrtc::PeerConnection peer)` | `bool` | Close the connection. |

## process: Starting programs

`@use process`

Starts a program file directly, without a shell. In an `async` function write
`await`. A failure stops the execution. The rules are in
[HOSTING.md](HOSTING.md#starting-programs).

| Function | Result | |
|---|---|---|
| `Start(string path, string[] args)` | `process::Process` | Start the program at `path`, a path in the VM's file system. |
| `Write(process::Process p, byte[] data)` | `int` | Write to its input. |
| `CloseInput(process::Process p)` | `bool` | Close its input. |
| `Read(process::Process p, int maxBytes)` | `byte[]` | Read its output. Waits for at least one byte; empty when the output has ended. |
| `ReadError(process::Process p, int maxBytes)` | `byte[]` | Read its error output, like `Read`. |
| `Wait(process::Process p)` | `int` | Wait until it ends; its exit code. On Linux, macOS and FreeBSD, after a signal 128 plus the signal number; on Windows, after `Kill` 1. |
| `Kill(process::Process p)` | `bool` | End it. |

```
@use(
	process,
	encoding,
)

fn Main() {}

export async fn Version() string {
	process::Process p = await process::Start("/tools/git", string[]{"--version"});
	int code = await process::Wait(p);
	byte[] out = await process::Read(p, 4096);
	string text, error err = encoding::Utf8Decode(out);
	return text;
}
```

## info: The running program and VM

`@use info`

Not allowed in reactive expressions of a view.

| Function | Result | |
|---|---|---|
| `VMVersion()` | `string` | Version of the VM. |
| `OperatingSystem()` | `string` | Operating system. |
| `Architecture()` | `string` | Processor architecture. |
| `ExecutionMode()` | `string` | `"jit"` when the program has `#jit` code and the host translates it ([JIT](TOOLS.md#jit)), otherwise `"interpreter"`. |
| `StackId()` | `int` | Number of the current execution stack. |
| `IsRootStack()` | `bool` | Whether this is the first stack. |
| `MemoryUsed()` | `int` | Bytes in use. |
| `MemoryLimit()` | `int` | Memory limit. |
| `BuildFingerprint()` | `string` | Build fingerprint of the VM. |
| `ExecutionEnvironment()` | `string` | Kind of host. |
| `ModuleName()` | `string` | Name of the module. |
| `ModuleVersion()` | `string` | Version of the module. |
| `ParentStackId()` | `int` | Stack that started this one. |
| `QuantumRemaining()` | `int` | Instructions left in this time slice. |
| `QuantumLimit()` | `int` | Size of a time slice. |
| `StackFuelRemaining()` | `int` | Fuel left for this stack. |
| `SharedFuelRemaining()` | `int` | Fuel left for all stacks. |
| `StackMemoryLimit()` | `int` | Memory limit of a stack. |
| `SharedMemoryLimit()` | `int` | Memory limit of all stacks. |
| `SharedMemoryUsed()` | `int` | Memory used by all stacks. |
| `StackMemoryUsed()` | `int` | Memory used by this stack. |
| `FileSystemMode()` | `string` | Filesystem mode. |
| `FeatureAvailable(string name)` | `bool` | Whether a feature exists, by name. |
| `DatatypeAvailable(string name)` | `bool` | Whether a data type exists. |
| `OpcodeAvailable(int opcode)` | `bool` | Whether an instruction exists, by number. |
| `OpcodeRestriction(int opcode)` | `string` | Restriction of an instruction. |
| `ProgramLanguage()` | `string` | Language of the module. |
| `QuantumUsed()` | `int` | Instructions used in this time slice. |
