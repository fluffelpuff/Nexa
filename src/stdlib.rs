//! Trusted, bounded standard functions shared by native and WASM runtimes.
use crate::*;
use std::sync::Arc;
#[cfg(all(
    not(any(
        feature = "without-error",
        feature = "without-string",
        feature = "without-tuple"
    )),
    feature = "backend-bigint"
))]
#[path = "stdlib_bigint.rs"]
mod bigint;
#[cfg(not(any(
    feature = "without-byte",
    feature = "without-error",
    feature = "without-slice",
    feature = "without-tuple"
)))]
#[path = "stdlib_binary.rs"]
mod binary_codec;
#[cfg(not(any(feature = "without-byte", feature = "without-slice")))]
#[path = "stdlib_checksum.rs"]
mod checksum;
#[cfg(not(any(
    feature = "without-error",
    feature = "without-float64",
    feature = "without-slice",
    feature = "without-tuple"
)))]
#[path = "stdlib_color.rs"]
mod color;
#[cfg(not(any(
    feature = "without-error",
    feature = "without-slice",
    feature = "without-string",
    feature = "without-tuple"
)))]
#[path = "stdlib_csv.rs"]
mod csv;
#[cfg(not(any(
    feature = "without-error",
    feature = "without-string",
    feature = "without-tuple"
)))]
#[path = "stdlib_decimal.rs"]
mod decimal;
#[cfg(any(
    all(not(feature = "without-bool"), not(feature = "without-string")),
    all(
        not(feature = "without-error"),
        not(feature = "without-string"),
        not(feature = "without-tuple")
    ),
    all(
        not(feature = "without-bool"),
        not(feature = "without-byte"),
        not(feature = "without-slice")
    ),
    all(
        not(feature = "without-byte"),
        not(feature = "without-error"),
        not(feature = "without-slice"),
        not(feature = "without-tuple")
    )
))]
#[path = "stdlib_encoding.rs"]
mod encoding;
#[path = "stdlib_extra.rs"]
mod extra;
#[cfg(not(any(
    feature = "without-error",
    feature = "without-float64",
    feature = "without-slice",
    feature = "without-tuple"
)))]
#[path = "stdlib_geometry.rs"]
mod geometry;
#[cfg(not(any(feature = "without-error", feature = "without-tuple")))]
#[path = "stdlib_random.rs"]
mod random;
#[cfg(all(not(feature = "without-string"), feature = "backend-regex"))]
#[path = "stdlib_regex.rs"]
mod regex_ops;
#[cfg(not(feature = "without-string"))]
#[path = "stdlib_semver.rs"]
mod semver;
#[cfg(not(any(
    feature = "without-error",
    feature = "without-float64",
    feature = "without-int",
    feature = "without-slice",
    feature = "without-tuple"
)))]
#[path = "stdlib_statistics.rs"]
mod statistics;
#[cfg(all(
    not(any(
        feature = "without-error",
        feature = "without-string",
        feature = "without-tuple"
    )),
    feature = "backend-url"
))]
#[path = "stdlib_url.rs"]
mod url;
#[cfg(not(feature = "without-string"))]
#[path = "stdlib_validation.rs"]
mod validation;

#[cfg(all(
    not(any(
        feature = "without-byte",
        feature = "without-error",
        feature = "without-map",
        feature = "without-slice",
        feature = "without-string",
        feature = "without-tuple"
    )),
    feature = "backend-compression"
))]
#[path = "stdlib_archive.rs"]
mod archive;
#[cfg(all(
    any(
        all(not(feature = "without-bool"), not(feature = "without-string")),
        all(
            not(feature = "without-error"),
            not(feature = "without-string"),
            not(feature = "without-tuple")
        ),
        all(
            not(feature = "without-bool"),
            not(feature = "without-byte"),
            not(feature = "without-slice")
        ),
        all(
            not(feature = "without-byte"),
            not(feature = "without-error"),
            not(feature = "without-slice"),
            not(feature = "without-tuple")
        )
    ),
    feature = "backend-bitcoin"
))]
#[path = "stdlib_bitcoin.rs"]
mod bitcoin;
#[cfg(all(
    not(any(
        feature = "without-byte",
        feature = "without-error",
        feature = "without-slice",
        feature = "without-tuple"
    )),
    feature = "backend-compression"
))]
#[path = "stdlib_compression.rs"]
mod compression;
#[cfg(any(
    not(feature = "without-string"),
    all(
        not(feature = "without-byte"),
        not(feature = "without-error"),
        not(feature = "without-slice"),
        not(feature = "without-tuple")
    )
))]
#[path = "stdlib_data_formats.rs"]
mod data_formats;
#[cfg(all(
    not(any(feature = "without-byte", feature = "without-slice")),
    feature = "backend-ed25519"
))]
#[path = "stdlib_ed25519.rs"]
mod ed25519_ops;
#[cfg(any(
    all(not(feature = "without-byte"), not(feature = "without-slice")),
    any(
        all(not(feature = "without-bool"), not(feature = "without-string")),
        all(
            not(feature = "without-error"),
            not(feature = "without-string"),
            not(feature = "without-tuple")
        ),
        all(
            not(feature = "without-bool"),
            not(feature = "without-byte"),
            not(feature = "without-slice")
        ),
        all(
            not(feature = "without-byte"),
            not(feature = "without-error"),
            not(feature = "without-slice"),
            not(feature = "without-tuple")
        )
    )
))]
#[path = "stdlib_hash.rs"]
mod hash;
#[cfg(all(
    not(any(feature = "without-byte", feature = "without-slice")),
    feature = "backend-pqc"
))]
#[path = "stdlib_pqc.rs"]
mod pqc;
#[cfg(not(feature = "without-string"))]
#[path = "stdlib_text_formats.rs"]
mod text_formats;
#[cfg(all(
    any(
        all(not(feature = "without-bool"), not(feature = "without-string")),
        all(
            not(feature = "without-error"),
            not(feature = "without-string"),
            not(feature = "without-tuple")
        ),
        all(
            not(feature = "without-bool"),
            not(feature = "without-byte"),
            not(feature = "without-slice")
        ),
        all(
            not(feature = "without-byte"),
            not(feature = "without-error"),
            not(feature = "without-slice"),
            not(feature = "without-tuple")
        )
    ),
    feature = "backend-wallet"
))]
#[path = "stdlib_wallet.rs"]
mod wallet;

#[cfg(all(
    not(any(feature = "without-byte", feature = "without-slice")),
    feature = "backend-ecc"
))]
#[path = "stdlib_ecc.rs"]
mod ecc;
#[cfg(all(
    not(any(
        feature = "without-byte",
        feature = "without-error",
        feature = "without-slice",
        feature = "without-tuple"
    )),
    feature = "backend-kdf"
))]
#[path = "stdlib_kdf.rs"]
mod kdf;
#[cfg(all(
    not(any(
        feature = "without-byte",
        feature = "without-error",
        feature = "without-slice",
        feature = "without-tuple"
    )),
    feature = "backend-symmetric"
))]
#[path = "stdlib_symmetric.rs"]
mod symmetric;

#[cfg(all(
    not(any(
        feature = "without-byte",
        feature = "without-error",
        feature = "without-slice",
        feature = "without-string",
        feature = "without-tuple"
    )),
    feature = "backend-rsa"
))]
#[path = "stdlib_rsa.rs"]
mod rsa_ops;

#[cfg(all(
    not(any(
        feature = "without-byte",
        feature = "without-error",
        feature = "without-slice",
        feature = "without-string",
        feature = "without-tuple"
    )),
    feature = "backend-jose"
))]
#[path = "stdlib_jose.rs"]
mod jose;

#[cfg(all(
    not(any(
        feature = "without-byte",
        feature = "without-error",
        feature = "without-slice",
        feature = "without-tuple"
    )),
    feature = "backend-x25519"
))]
#[path = "stdlib_x25519_keys.rs"]
mod x25519_keys;

#[cfg(all(not(feature = "without-string"), feature = "backend-documents"))]
#[path = "stdlib_documents.rs"]
mod documents;
#[cfg(not(any(
    feature = "without-error",
    feature = "without-int",
    feature = "without-string",
    feature = "without-tuple"
)))]
#[path = "stdlib_format.rs"]
mod formatting;
#[cfg(all(
    not(any(
        feature = "without-error",
        feature = "without-string",
        feature = "without-tuple"
    )),
    feature = "backend-markdown"
))]
#[path = "stdlib_markdown.rs"]
mod markdown;
#[cfg(all(
    not(any(
        feature = "without-error",
        feature = "without-string",
        feature = "without-tuple"
    )),
    feature = "backend-uuid"
))]
#[path = "stdlib_uuid.rs"]
mod uuid_ops;
#[cfg(all(not(feature = "without-string"), feature = "backend-xml"))]
#[path = "stdlib_xml.rs"]
mod xml_docs;

#[cfg(not(any(
    feature = "without-error",
    feature = "without-int",
    feature = "without-tuple"
)))]
#[path = "stdlib_time.rs"]
mod time_ops;
#[cfg(all(not(feature = "without-string"), feature = "backend-unicode"))]
#[path = "stdlib_unicode.rs"]
mod unicode_ops;

// A dedicated numeric domain; IDs are explicit, not table positions or hashes.
const DOMAIN: u128 = 0x4e45584153544400_0000000000000000;

/// Checks whether `id` (`Id`) belongs to the reserved standard-library numeric domain.
/// Returns `bool`; the check does not imply that the ID names a registered builtin.
pub fn reserved_id(id: Id) -> bool {
    id.get() >> 64 == DOMAIN >> 64
}

/// Tests whether `path` (`&str`) starts with the reserved `std` or `core` package segment.
/// Returns `bool`.
pub fn reserved_path(path: &str) -> bool {
    matches!(path.split('/').next(), Some("std" | "core"))
}

/// Whether `id` is a standard function that a provider outside the VM answers and
/// that therefore may also be awaited: network and process functions.
pub fn external(id: Id) -> bool {
    crate::network_contract::NetOp::from_id(id).is_some()
        || crate::process_contract::ProcOp::from_id(id).is_some()
}

/// Internal dispatch key for a registered native standard-library operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Builtin {
    FileSystem(crate::fs_contract::FsOp),
    Network(crate::network_contract::NetOp),
    Process(crate::process_contract::ProcOp),
    Upper,
    Lower,
    Trim,
    Contains,
    StartsWith,
    EndsWith,
    StringLen,
    Replace,
    Split,
    Join,
    StringSlice,
    Abs,
    Min,
    Max,
    Clamp,
    Pow,
    Gcd,
    IntToString,
    ParseInt,
    BoolToString,
    ParseBool,
    Sum,
    SortInts,
    SortStrings,
    ReverseInts,
    ContainsInt,
    HexEncode,
    HexDecode,
    Utf8Encode,
    Utf8Decode,
    BytesLen,
    IsLeapYear,
    DaysInMonth,
    Launch(crate::launch::LaunchOp),
    Dynamic(crate::dynload::DynLibOp),
    PrivacyProvider,
    PrivacyFocused,
    PrivacyVisible,
    PrivacyLocked,
    Base64Encode,
    Base64Decode,
    FloatAbs,
    FloatMin,
    FloatMax,
    Sqrt,
    Floor,
    Ceil,
    Round,
    Trunc,
    FloatToString,
    ParseFloat,
    BytesConcat,
    BytesEqual,
    Repeat,
    StringIndex,
    FormatInt,
    FormatFloat,
    JsonValid,
    JsonQuote,
    JsonUnquote,
    JsonInt,
    JsonFloat,
    JsonBool,
    JsonEncodeStrings,
    JsonEncodeStringMap,
    JsonDecodeStringMap,
    Base64UrlEncode,
    Base64UrlDecode,
    Base58Encode,
    Base58Decode,
    Bech32Encode,
    Bech32Decode,
    Bech32mEncode,
    Bech32mDecode,
    ValidEmail,
    ValidUrl,
    ValidDomain,
    ValidIpv4,
    ValidIpv6,
    ValidUuid,
    ValidHostname,
    UuidParse,
    UuidFormat,
    UuidV4FromBytes,
    CsvEncode,
    CsvDecode,
    BytesSlice,
    BytesReverse,
    ReverseStrings,
    ContainsString,
    IndexInt,
    IndexString,
    DecimalNormalize,
    DecimalAdd,
    DecimalSub,
    DecimalMul,
    DecimalDiv,
    DecimalCompare,
    ReadU16LE,
    ReadU16BE,
    ReadU32LE,
    ReadU32BE,
    ReadI64LE,
    ReadI64BE,
    WriteU16LE,
    WriteU16BE,
    WriteU32LE,
    WriteU32BE,
    WriteI64LE,
    WriteI64BE,
    Crc32,
    Crc32c,
    Adler32,
    SemverValid,
    SemverParse,
    SemverCompare,
    Mean,
    Median,
    Variance,
    StandardDeviation,
    UrlEncodeComponent,
    UrlDecodeComponent,
    ColorParseHex,
    ColorToHex,
    ColorToHsl,
    ColorFromHsl,
    ColorInterpolate,
    ColorContrast,
    GeoDistance,
    GeoDot,
    GeoCross,
    GeoAdd,
    GeoSub,
    GeoScale,
    GeoNormalize,
    GeoContains,
    GeoIntersection,
    GeoCollides,
    GeoLength,
    RandomNext,
    RandomFloat,
    RandomRange,
    BigNormalize,
    BigAdd,
    BigSub,
    BigMul,
    BigDiv,
    BigMod,
    BigCompare,
    BigPow,
    BigNegate,
    BigAbs,
    RegexValidate,
    RegexMatch,
    RegexFind,
    RegexFindAll,
    RegexReplace,
    RegexReplaceAll,
    RegexSplit,
    RegexCapture,
    HashSha256,
    HashSha384,
    HashSha512,
    HashSha3_224,
    HashSha3_256,
    HashSha3_384,
    HashSha3_512,
    HashBlake2b512,
    HashBlake2s256,
    HashRipemd160,
    HashShake128,
    HashShake256,
    Base58CheckEncode,
    Base58CheckDecode,
    DeflateCompress,
    DeflateDecompress,
    GzipCompress,
    GzipDecompress,
    CborEncode,
    CborDecode,
    MessagePackEncode,
    MessagePackDecode,
    IniDecode,
    IniEncode,
    HtmlEscape,
    BitcoinP2pkh,
    BitcoinP2sh,
    BitcoinWitness,
    BitcoinAddressKind,
    BitcoinValidateAddress,
    BitcoinWifEncode,
    BitcoinWifDecode,
    BitcoinWalletPath,
    BitcoinParsePath,
    CryptoRandomBytes,
    BitcoinMnemonicFromEntropy,
    BitcoinMnemonicGenerate,
    BitcoinMnemonicValid,
    BitcoinMnemonicSeed,
    BitcoinDerivePrivate,
    BitcoinNeuter,
    BitcoinDerivePublic,
    BitcoinExtendedScalar,

    BitcoinGeneratePrivate,
    BitcoinPublicKey,
    BitcoinEcdsaSign,
    BitcoinEcdsaVerify,
    BitcoinSchnorrPublicKey,
    BitcoinSchnorrSign,
    BitcoinSchnorrVerify,
    X25519GeneratePrivate,
    X25519PublicKey,
    X25519SharedSecret,
    MlKemKeyGen,
    MlKemEncapsulate,
    MlKemDecapsulate,
    MlDsaKeyGen,
    MlDsaSign,
    MlDsaVerify,
    SlhDsaKeyGen,
    SlhDsaSign,
    SlhDsaVerify,
    HybridClient,
    HybridServer,
    HybridFinish,
    BitcoinConvertExtended,
    BitcoinExtendedPublic,
    BitcoinDeriveChildPrivate,
    BitcoinTaprootOutput,
    BitcoinTaprootPrivate,
    BitcoinAddressFromPublic,
    BitcoinAddressFromScript,
    Ed25519GeneratePrivate,
    Ed25519PublicKey,
    Ed25519Sign,
    Ed25519Verify,
    Aes128GcmSeal,
    Aes128GcmOpen,
    Aes256GcmSeal,
    Aes256GcmOpen,
    ChaCha20Poly1305Seal,
    ChaCha20Poly1305Open,
    HmacSha256,
    HmacVerifySha256,
    HkdfSha256,
    HmacSha384,
    HmacVerifySha384,
    HkdfSha384,
    HmacSha512,
    HmacVerifySha512,
    HkdfSha512,
    Pbkdf2Sha256,
    Argon2id,
    HashBlake3,
    P256GeneratePrivate,
    P256PublicKey,
    P256EcdsaSign,
    P256EcdsaVerify,
    P256Ecdh,
    P256ExportPkcs8Der,
    P256ImportPkcs8Der,
    P256ExportPkcs8Pem,
    P256ImportPkcs8Pem,
    P384GeneratePrivate,
    P384PublicKey,
    P384EcdsaSign,
    P384EcdsaVerify,
    P384Ecdh,
    P384ExportPkcs8Der,
    P384ImportPkcs8Der,
    P384ExportPkcs8Pem,
    P384ImportPkcs8Pem,
    Secp256k1Ecdh,
    JoseSignHs256,
    JoseVerifyHs256,
    JoseEncryptDirA256Gcm,
    JoseDecryptDirA256Gcm,
    P256ExportSpkiDer,
    P256ImportSpkiDer,
    P256ExportSpkiPem,
    P256ImportSpkiPem,
    P384ExportSpkiDer,
    P384ImportSpkiDer,
    P384ExportSpkiPem,
    P384ImportSpkiPem,
    Secp256k1ExportPkcs8Der,
    Secp256k1ImportPkcs8Der,
    Secp256k1ExportPkcs8Pem,
    Secp256k1ImportPkcs8Pem,
    Secp256k1ExportSpkiDer,
    Secp256k1ImportSpkiDer,
    Secp256k1ExportSpkiPem,
    Secp256k1ImportSpkiPem,
    Ed25519ExportPkcs8Der,
    X25519ExportPkcs8Der,
    Ed25519ImportPkcs8Der,
    X25519ImportPkcs8Der,
    Ed25519ExportPkcs8Pem,
    X25519ExportPkcs8Pem,
    Ed25519ImportPkcs8Pem,
    X25519ImportPkcs8Pem,
    Ed25519ExportSpkiDer,
    X25519ExportSpkiDer,
    Ed25519ImportSpkiDer,
    X25519ImportSpkiDer,
    Ed25519ExportSpkiPem,
    X25519ExportSpkiPem,
    Ed25519ImportSpkiPem,
    X25519ImportSpkiPem,
    JoseSignHs384,
    JoseVerifyHs384,
    JoseSignHs512,
    JoseVerifyHs512,
    JoseVerifyHs256Claims,
    JoseVerifyHs384Claims,
    JoseVerifyHs512Claims,
    JoseSignEs256,
    JoseVerifyEs256,
    JoseVerifyEs256Claims,
    JoseSignEs384,
    JoseVerifyEs384,
    JoseVerifyEs384Claims,
    JoseSignEd25519,
    JoseVerifyEd25519,
    JoseVerifyEd25519Claims,
    JoseSignPs256,
    JoseVerifyPs256,
    JoseVerifyPs256Claims,
    JoseSignPs384,
    JoseVerifyPs384,
    JoseVerifyPs384Claims,
    JoseSignPs512,
    JoseVerifyPs512,
    JoseVerifyPs512Claims,
    JoseEncryptRsaOaep256A256Gcm,
    JoseDecryptRsaOaep256A256Gcm,
    SecureZeroize,
    ConstantTimeEqual,
    ZipEncode,
    ZipDecode,
    TarEncode,
    TarDecode,
    XmlParse,
    XmlEncode,
    XmlValidate,
    XmlEscape,
    XmlUnescape,
    XmlFormat,
    XmlMinify,
    XmlSelect,
    YamlParse,
    YamlEncode,
    YamlValidate,
    YamlParseAll,
    TomlParse,
    TomlEncode,
    TomlValidate,
    TomlToJson,
    TomlFromJson,
    MarkdownParse,
    MarkdownHtml,
    MarkdownPlain,
    MarkdownEscape,
    MarkdownLinks,
    MarkdownHeadings,
    MarkdownImages,
    FormatNumber,
    FormatDecimal,
    FormatCurrency,
    FormatPercent,
    FormatByteSize,
    FormatDuration,
    FormatDate,
    FormatTime,
    FormatDateTime,
    FormatScientific,
    FormatHex,
    FormatBinary,
    FormatOctal,
    UrlParse,
    UrlBuild,
    UrlNormalize,
    UrlResolve,
    UrlParseQuery,
    UrlBuildQuery,
    UrlGetScheme,
    UrlGetHost,
    UrlGetPort,
    UrlGetPath,
    UrlGetFragment,
    UrlGetOrigin,
    UuidV4,
    UuidV5,
    UuidV7,
    UuidVersion,
    UuidVariant,
    UuidNil,
    UuidMax,
    UuidIsNil,
    UuidCompare,
    UuidTimestamp,
    UnicodeCaseFold,
    TimeAddDays,
    TimeDayOfYear,
    ReadI8,
    WriteI8,
    ReadI16LE,
    WriteI16LE,
    ReadI16BE,
    WriteI16BE,
    ReadI32LE,
    WriteI32LE,
    ReadI32BE,
    WriteI32BE,
    ReadF32LE,
    WriteF32LE,
    ReadF32BE,
    WriteF32BE,
    ReadF64LE,
    WriteF64LE,
    ReadF64BE,
    WriteF64BE,
    ReadU8,
    WriteU8,
    ReadU64LE,
    WriteU64LE,
    ReadU64BE,
    WriteU64BE,
    BitAnd,
    BitOr,
    BitXor,
    BitNot,
    ShiftLeft,
    ShiftRight,
    ShiftRightLogical,
    CborEncodeTyped,
    CborDecodeTyped,
    MpEncodeTyped,
    MpDecodeTyped,
    CborEncodeBytes,
    CborDecodeBytes,
    MpEncodeBytes,
    MpDecodeBytes,
    CborEncodeTag,
    CborDecodeTag,
    MpEncodeExtension,
    MpDecodeExtension,
    MpEncodeTimestamp,
    MpDecodeTimestamp,
    IniValidate,
    IniNormalize,
    IniGet,
    ZstdCompress,
    ZstdDecompress,
    ZipEncodeCompressed,
    ZipEncodeTree,
    TarEncodeTree,
    ZipDecodeTree,
    TarDecodeTree,
    BinarySearchInt,
    BinarySearchString,
    UnicodeNFC,
    UnicodeNFD,
    UnicodeNFKC,
    UnicodeNFKD,
    UnicodeGraphemes,
    UnicodeGraphemeCount,
    UnicodeIsAlphabetic,
    UnicodeIsNumeric,
    UnicodeIsWhitespace,
    UnicodeIsControl,
    TimeTimestamp,
    TimeParts,
    TimeParseIso8601,
    TimeFormatIso8601,
    TimeAddSeconds,
    TimeDifference,
    TimeWeekday,
}
use crate::launch::LaunchOp;
use Builtin::*;
/// Stable standard-library registration associating a wire ID with a public name and implementation.
#[derive(Clone, Copy)]
struct Entry {
    /// Numeric portion of the stable built-in identifier.
    number: u64,
    /// Public standard-library import path.
    path: &'static str,
    /// Function name exposed by the package.
    name: &'static str,
    /// Internal dispatch operation.
    op: Builtin,
}
macro_rules! entries {
    ($(($number: literal, $path: literal, $name: literal, $op: expr)), * $(,)?) => {
        &[$(Entry {
            number: $number,
            path: $path,
            name: $name,
            op: $op
        }), *]
    };
}
const ENTRIES: &[Entry] = entries![
    (1, "std/strings", "ToUpper", Upper),
    (2, "std/strings", "ToLower", Lower),
    (3, "std/strings", "Trim", Trim),
    (4, "std/strings", "Contains", Contains),
    (5, "std/strings", "StartsWith", StartsWith),
    (6, "std/strings", "EndsWith", EndsWith),
    (7, "std/strings", "Len", StringLen),
    (8, "std/strings", "ReplaceAll", Replace),
    (9, "std/strings", "Split", Split),
    (10, "std/strings", "Join", Join),
    (11, "std/strings", "Slice", StringSlice),
    (101, "std/math", "Abs", Abs),
    (102, "std/math", "Min", Min),
    (103, "std/math", "Max", Max),
    (104, "std/math", "Clamp", Clamp),
    (105, "std/math", "Pow", Pow),
    (106, "std/math", "Gcd", Gcd),
    (201, "std/convert", "IntToString", IntToString),
    (202, "std/convert", "ParseInt", ParseInt),
    (203, "std/convert", "BoolToString", BoolToString),
    (204, "std/convert", "ParseBool", ParseBool),
    (301, "std/collections", "Sum", Sum),
    (302, "std/collections", "SortInts", SortInts),
    (303, "std/collections", "SortStrings", SortStrings),
    (304, "std/collections", "ReverseInts", ReverseInts),
    (305, "std/collections", "ContainsInt", ContainsInt),
    (401, "std/encoding", "HexEncode", HexEncode),
    (402, "std/encoding", "HexDecode", HexDecode),
    (403, "std/encoding", "Utf8Encode", Utf8Encode),
    (404, "std/encoding", "Utf8Decode", Utf8Decode),
    (501, "std/bytes", "Len", BytesLen),
    (601, "std/time", "IsLeapYear", IsLeapYear),
    (602, "std/time", "DaysInMonth", DaysInMonth),
    (701, "std/privacy", "Available", PrivacyProvider),
    (702, "std/privacy", "Focused", PrivacyFocused),
    (703, "std/privacy", "Visible", PrivacyVisible),
    (704, "std/privacy", "ScreenLocked", PrivacyLocked),
    (6101, "std/args", "Count", Launch(LaunchOp::ArgCount)),
    (6102, "std/args", "Get", Launch(LaunchOp::ArgGet)),
    (6103, "std/args", "All", Launch(LaunchOp::ArgAll)),
    (6201, "std/env", "Get", Launch(LaunchOp::EnvGet)),
    (6202, "std/env", "Has", Launch(LaunchOp::EnvHas)),
    (6203, "std/env", "Names", Launch(LaunchOp::EnvNames)),
    (6204, "std/env", "Set", Launch(LaunchOp::EnvSet)),
    (6205, "std/env", "Remove", Launch(LaunchOp::EnvRemove)),
    (
        6301,
        "core/dynlib",
        "LoadLib",
        Dynamic(crate::dynload::DynLibOp::Load)
    ),
    (
        6302,
        "core/dynlib",
        "ResolveFromLib",
        Dynamic(crate::dynload::DynLibOp::Resolve)
    ),
    (12, "std/strings", "Repeat", Repeat),
    (13, "std/strings", "Index", StringIndex),
    (107, "std/math", "FloatAbs", FloatAbs),
    (108, "std/math", "FloatMin", FloatMin),
    (109, "std/math", "FloatMax", FloatMax),
    (110, "std/math", "Sqrt", Sqrt),
    (111, "std/math", "Floor", Floor),
    (112, "std/math", "Ceil", Ceil),
    (113, "std/math", "Round", Round),
    (114, "std/math", "Trunc", Trunc),
    (205, "std/convert", "FloatToString", FloatToString),
    (206, "std/convert", "ParseFloat", ParseFloat),
    (405, "std/encoding", "Base64Encode", Base64Encode),
    (406, "std/encoding", "Base64Decode", Base64Decode),
    (502, "std/bytes", "Concat", BytesConcat),
    (503, "std/bytes", "Equal", BytesEqual),
    (801, "std/format", "Int", FormatInt),
    (802, "std/format", "Float", FormatFloat),
    (901, "std/json", "Valid", JsonValid),
    (902, "std/json", "Quote", JsonQuote),
    (903, "std/json", "Unquote", JsonUnquote),
    (904, "std/json", "EncodeInt", JsonInt),
    (905, "std/json", "EncodeFloat", JsonFloat),
    (906, "std/json", "EncodeBool", JsonBool),
    (907, "std/json", "EncodeStrings", JsonEncodeStrings),
    (908, "std/json", "EncodeStringMap", JsonEncodeStringMap),
    (909, "std/json", "DecodeStringMap", JsonDecodeStringMap),
    (407, "std/encoding", "Base64UrlEncode", Base64UrlEncode),
    (408, "std/encoding", "Base64UrlDecode", Base64UrlDecode),
    (409, "std/encoding", "Base58Encode", Base58Encode),
    (410, "std/encoding", "Base58Decode", Base58Decode),
    (411, "std/encoding", "Bech32Encode", Bech32Encode),
    (412, "std/encoding", "Bech32Decode", Bech32Decode),
    (413, "std/encoding", "Bech32mEncode", Bech32mEncode),
    (414, "std/encoding", "Bech32mDecode", Bech32mDecode),
    (1001, "std/validation", "Email", ValidEmail),
    (1002, "std/validation", "URL", ValidUrl),
    (1003, "std/validation", "Domain", ValidDomain),
    (1004, "std/validation", "IPv4", ValidIpv4),
    (1005, "std/validation", "IPv6", ValidIpv6),
    (1006, "std/validation", "UUID", ValidUuid),
    (1007, "std/validation", "Hostname", ValidHostname),
    (1101, "std/uuid", "Parse", UuidParse),
    (1102, "std/uuid", "Format", UuidFormat),
    (1103, "std/uuid", "V4FromRandomBytes", UuidV4FromBytes),
    (1201, "std/csv", "Encode", CsvEncode),
    (1202, "std/csv", "Decode", CsvDecode),
    (504, "std/bytes", "Slice", BytesSlice),
    (505, "std/bytes", "Reverse", BytesReverse),
    (306, "std/collections", "ReverseStrings", ReverseStrings),
    (307, "std/collections", "ContainsString", ContainsString),
    (308, "std/collections", "IndexInt", IndexInt),
    (309, "std/collections", "IndexString", IndexString),
    (1301, "std/decimal", "Normalize", DecimalNormalize),
    (1302, "std/decimal", "Add", DecimalAdd),
    (1303, "std/decimal", "Sub", DecimalSub),
    (1304, "std/decimal", "Mul", DecimalMul),
    (1305, "std/decimal", "Div", DecimalDiv),
    (1306, "std/decimal", "Compare", DecimalCompare),
    (1401, "std/binary", "ReadU16LE", ReadU16LE),
    (1402, "std/binary", "ReadU16BE", ReadU16BE),
    (1403, "std/binary", "ReadU32LE", ReadU32LE),
    (1404, "std/binary", "ReadU32BE", ReadU32BE),
    (1405, "std/binary", "ReadI64LE", ReadI64LE),
    (1406, "std/binary", "ReadI64BE", ReadI64BE),
    (1407, "std/binary", "WriteU16LE", WriteU16LE),
    (1408, "std/binary", "WriteU16BE", WriteU16BE),
    (1409, "std/binary", "WriteU32LE", WriteU32LE),
    (1410, "std/binary", "WriteU32BE", WriteU32BE),
    (1411, "std/binary", "WriteI64LE", WriteI64LE),
    (1412, "std/binary", "WriteI64BE", WriteI64BE),
    (1501, "std/checksum", "CRC32", Crc32),
    (1502, "std/checksum", "CRC32C", Crc32c),
    (1503, "std/checksum", "Adler32", Adler32),
    (1601, "std/semver", "Valid", SemverValid),
    (1602, "std/semver", "Parse", SemverParse),
    (1603, "std/semver", "Compare", SemverCompare),
    (1701, "std/statistics", "Mean", Mean),
    (1702, "std/statistics", "Median", Median),
    (1703, "std/statistics", "Variance", Variance),
    (
        1704,
        "std/statistics",
        "StandardDeviation",
        StandardDeviation
    ),
    (1801, "std/url", "EncodeComponent", UrlEncodeComponent),
    (1802, "std/url", "DecodeComponent", UrlDecodeComponent),
    (1901, "std/color", "ParseHex", ColorParseHex),
    (1902, "std/color", "ToHex", ColorToHex),
    (1903, "std/color", "RgbToHsl", ColorToHsl),
    (1904, "std/color", "HslToRgb", ColorFromHsl),
    (1905, "std/color", "Interpolate", ColorInterpolate),
    (1906, "std/color", "Contrast", ColorContrast),
    (2001, "std/geometry", "Distance", GeoDistance),
    (2002, "std/geometry", "Dot", GeoDot),
    (2003, "std/geometry", "Cross", GeoCross),
    (2004, "std/geometry", "Add", GeoAdd),
    (2005, "std/geometry", "Sub", GeoSub),
    (2006, "std/geometry", "Scale", GeoScale),
    (2007, "std/geometry", "Normalize", GeoNormalize),
    (2008, "std/geometry", "Contains", GeoContains),
    (2009, "std/geometry", "Intersection", GeoIntersection),
    (2010, "std/geometry", "Collides", GeoCollides),
    (2011, "std/geometry", "Length", GeoLength),
    (2101, "std/random", "Next", RandomNext),
    (2102, "std/random", "Float", RandomFloat),
    (2103, "std/random", "Range", RandomRange),
    (2201, "std/bigint", "Normalize", BigNormalize),
    (2202, "std/bigint", "Add", BigAdd),
    (2203, "std/bigint", "Sub", BigSub),
    (2204, "std/bigint", "Mul", BigMul),
    (2205, "std/bigint", "Div", BigDiv),
    (2206, "std/bigint", "Mod", BigMod),
    (2207, "std/bigint", "Compare", BigCompare),
    (2208, "std/bigint", "Pow", BigPow),
    (2209, "std/bigint", "Negate", BigNegate),
    (2210, "std/bigint", "Abs", BigAbs),
    (2301, "std/regex", "Validate", RegexValidate),
    (2302, "std/regex", "Match", RegexMatch),
    (2303, "std/regex", "Find", RegexFind),
    (2304, "std/regex", "FindAll", RegexFindAll),
    (2305, "std/regex", "Replace", RegexReplace),
    (2306, "std/regex", "ReplaceAll", RegexReplaceAll),
    (2307, "std/regex", "Split", RegexSplit),
    (2308, "std/regex", "Capture", RegexCapture),
    (2401, "std/crypto/hash", "Sha256", HashSha256),
    (2402, "std/crypto/hash", "Sha384", HashSha384),
    (2403, "std/crypto/hash", "Sha512", HashSha512),
    (2404, "std/crypto/hash", "Sha3_224", HashSha3_224),
    (2405, "std/crypto/hash", "Sha3_256", HashSha3_256),
    (2406, "std/crypto/hash", "Sha3_384", HashSha3_384),
    (2407, "std/crypto/hash", "Sha3_512", HashSha3_512),
    (2408, "std/crypto/hash", "Blake2b512", HashBlake2b512),
    (2409, "std/crypto/hash", "Blake2s256", HashBlake2s256),
    (2410, "std/crypto/hash", "Ripemd160", HashRipemd160),
    (2411, "std/crypto/hash", "Shake128", HashShake128),
    (2412, "std/crypto/hash", "Shake256", HashShake256),
    (2501, "std/encoding", "Base58CheckEncode", Base58CheckEncode),
    (2502, "std/encoding", "Base58CheckDecode", Base58CheckDecode),
    (2601, "std/compression", "DeflateCompress", DeflateCompress),
    (
        2602,
        "std/compression",
        "DeflateDecompress",
        DeflateDecompress
    ),
    (2603, "std/compression", "GzipCompress", GzipCompress),
    (2604, "std/compression", "GzipDecompress", GzipDecompress),
    (2711, "std/cbor", "Encode", CborEncode),
    (2712, "std/cbor", "Decode", CborDecode),
    (2721, "std/msgpack", "Encode", MessagePackEncode),
    (2722, "std/msgpack", "Decode", MessagePackDecode),
    (2801, "std/ini", "Decode", IniDecode),
    (2802, "std/ini", "Encode", IniEncode),
    (2901, "std/html", "Escape", HtmlEscape),
    (3001, "std/bitcoin", "P2pkhAddress", BitcoinP2pkh),
    (3002, "std/bitcoin", "P2shAddress", BitcoinP2sh),
    (3003, "std/bitcoin", "WitnessAddress", BitcoinWitness),
    (3004, "std/bitcoin", "AddressKind", BitcoinAddressKind),
    (
        3005,
        "std/bitcoin",
        "ValidateAddress",
        BitcoinValidateAddress
    ),
    (3006, "std/bitcoin", "WifEncode", BitcoinWifEncode),
    (3007, "std/bitcoin", "WifDecode", BitcoinWifDecode),
    (3008, "std/bitcoin", "WalletPath", BitcoinWalletPath),
    (3009, "std/bitcoin", "ParseDerivationPath", BitcoinParsePath),
    (3301, "std/crypto/random", "Bytes", CryptoRandomBytes),
    (
        3010,
        "std/bitcoin",
        "MnemonicFromEntropy",
        BitcoinMnemonicFromEntropy
    ),
    (
        3011,
        "std/bitcoin",
        "MnemonicGenerate",
        BitcoinMnemonicGenerate
    ),
    (3012, "std/bitcoin", "MnemonicValid", BitcoinMnemonicValid),
    (3013, "std/bitcoin", "MnemonicSeed", BitcoinMnemonicSeed),
    (3014, "std/bitcoin", "DerivePrivate", BitcoinDerivePrivate),
    (3015, "std/bitcoin", "Neuter", BitcoinNeuter),
    (3016, "std/bitcoin", "DerivePublic", BitcoinDerivePublic),
    (
        3017,
        "std/bitcoin",
        "ExtendedPrivateScalar",
        BitcoinExtendedScalar
    ),
    (
        3400,
        "std/crypto/ecc",
        "Secp256k1GeneratePrivate",
        BitcoinGeneratePrivate
    ),
    (
        3401,
        "std/crypto/ecc",
        "Secp256k1PublicKey",
        BitcoinPublicKey
    ),
    (
        3402,
        "std/crypto/ecc",
        "Secp256k1EcdsaSign",
        BitcoinEcdsaSign
    ),
    (
        3403,
        "std/crypto/ecc",
        "Secp256k1EcdsaVerify",
        BitcoinEcdsaVerify
    ),
    (
        3404,
        "std/crypto/ecc",
        "Secp256k1SchnorrPublicKey",
        BitcoinSchnorrPublicKey
    ),
    (
        3405,
        "std/crypto/ecc",
        "Secp256k1SchnorrSign",
        BitcoinSchnorrSign
    ),
    (
        3406,
        "std/crypto/ecc",
        "Secp256k1SchnorrVerify",
        BitcoinSchnorrVerify
    ),
    (
        3018,
        "std/bitcoin",
        "GeneratePrivate",
        BitcoinGeneratePrivate
    ),
    (3019, "std/bitcoin", "PublicKey", BitcoinPublicKey),
    (3020, "std/bitcoin", "EcdsaSign", BitcoinEcdsaSign),
    (3021, "std/bitcoin", "EcdsaVerify", BitcoinEcdsaVerify),
    (
        3022,
        "std/bitcoin",
        "SchnorrPublicKey",
        BitcoinSchnorrPublicKey
    ),
    (3023, "std/bitcoin", "SchnorrSign", BitcoinSchnorrSign),
    (3024, "std/bitcoin", "SchnorrVerify", BitcoinSchnorrVerify),
    (
        3501,
        "std/crypto/x25519",
        "GeneratePrivate",
        X25519GeneratePrivate
    ),
    (3502, "std/crypto/x25519", "PublicKey", X25519PublicKey),
    (
        3503,
        "std/crypto/x25519",
        "SharedSecret",
        X25519SharedSecret
    ),
    (3601, "std/crypto/pqc/mlkem", "KeyGen", MlKemKeyGen),
    (
        3602,
        "std/crypto/pqc/mlkem",
        "Encapsulate",
        MlKemEncapsulate
    ),
    (
        3603,
        "std/crypto/pqc/mlkem",
        "Decapsulate",
        MlKemDecapsulate
    ),
    (3701, "std/crypto/pqc/mldsa", "KeyGen", MlDsaKeyGen),
    (3702, "std/crypto/pqc/mldsa", "Sign", MlDsaSign),
    (3703, "std/crypto/pqc/mldsa", "Verify", MlDsaVerify),
    (3801, "std/crypto/pqc/slhdsa", "KeyGen", SlhDsaKeyGen),
    (3802, "std/crypto/pqc/slhdsa", "Sign", SlhDsaSign),
    (3803, "std/crypto/pqc/slhdsa", "Verify", SlhDsaVerify),
    (
        3901,
        "std/crypto/hybrid",
        "X25519MlKem768Client",
        HybridClient
    ),
    (
        3902,
        "std/crypto/hybrid",
        "X25519MlKem768Server",
        HybridServer
    ),
    (
        3903,
        "std/crypto/hybrid",
        "X25519MlKem768Finish",
        HybridFinish
    ),
    (
        3030,
        "std/bitcoin",
        "ConvertExtendedKey",
        BitcoinConvertExtended
    ),
    (
        3031,
        "std/bitcoin",
        "ExtendedPublicKey",
        BitcoinExtendedPublic
    ),
    (
        3025,
        "std/bitcoin",
        "DeriveChildPrivate",
        BitcoinDeriveChildPrivate
    ),
    (
        3026,
        "std/bitcoin",
        "TaprootOutputKey",
        BitcoinTaprootOutput
    ),
    (
        3027,
        "std/bitcoin",
        "TaprootPrivateKey",
        BitcoinTaprootPrivate
    ),
    (
        3028,
        "std/bitcoin",
        "AddressFromPublicKey",
        BitcoinAddressFromPublic
    ),
    (
        3029,
        "std/bitcoin",
        "AddressFromScript",
        BitcoinAddressFromScript
    ),
    (
        4001,
        "std/crypto/ed25519",
        "GeneratePrivate",
        Ed25519GeneratePrivate
    ),
    (4002, "std/crypto/ed25519", "PublicKey", Ed25519PublicKey),
    (4003, "std/crypto/ed25519", "Sign", Ed25519Sign),
    (4004, "std/crypto/ed25519", "Verify", Ed25519Verify),
    (4101, "std/crypto/aes", "Aes128GcmSeal", Aes128GcmSeal),
    (4102, "std/crypto/aes", "Aes128GcmOpen", Aes128GcmOpen),
    (4103, "std/crypto/aes", "Aes256GcmSeal", Aes256GcmSeal),
    (4104, "std/crypto/aes", "Aes256GcmOpen", Aes256GcmOpen),
    (
        4105,
        "std/crypto/chacha",
        "ChaCha20Poly1305Seal",
        ChaCha20Poly1305Seal
    ),
    (
        4106,
        "std/crypto/chacha",
        "ChaCha20Poly1305Open",
        ChaCha20Poly1305Open
    ),
    (4201, "std/crypto/hmac", "Sha256", HmacSha256),
    (4202, "std/crypto/hmac", "VerifySha256", HmacVerifySha256),
    (4301, "std/crypto/kdf", "HkdfSha256", HkdfSha256),
    (4203, "std/crypto/hmac", "Sha384", HmacSha384),
    (4204, "std/crypto/hmac", "VerifySha384", HmacVerifySha384),
    (4302, "std/crypto/kdf", "HkdfSha384", HkdfSha384),
    (4205, "std/crypto/hmac", "Sha512", HmacSha512),
    (4206, "std/crypto/hmac", "VerifySha512", HmacVerifySha512),
    (4303, "std/crypto/kdf", "HkdfSha512", HkdfSha512),
    (4304, "std/crypto/kdf", "Pbkdf2Sha256", Pbkdf2Sha256),
    (4305, "std/crypto/kdf", "Argon2id", Argon2id),
    (2413, "std/crypto/hash", "Blake3", HashBlake3),
    (
        4401,
        "std/crypto/ecc",
        "P256GeneratePrivate",
        P256GeneratePrivate
    ),
    (4402, "std/crypto/ecc", "P256PublicKey", P256PublicKey),
    (4403, "std/crypto/ecc", "P256EcdsaSign", P256EcdsaSign),
    (4404, "std/crypto/ecc", "P256EcdsaVerify", P256EcdsaVerify),
    (4405, "std/crypto/ecc", "P256Ecdh", P256Ecdh),
    (
        4501,
        "std/crypto/keys",
        "P256ExportPkcs8Der",
        P256ExportPkcs8Der
    ),
    (
        4502,
        "std/crypto/keys",
        "P256ImportPkcs8Der",
        P256ImportPkcs8Der
    ),
    (
        4503,
        "std/crypto/keys",
        "P256ExportPkcs8Pem",
        P256ExportPkcs8Pem
    ),
    (
        4504,
        "std/crypto/keys",
        "P256ImportPkcs8Pem",
        P256ImportPkcs8Pem
    ),
    (
        4411,
        "std/crypto/ecc",
        "P384GeneratePrivate",
        P384GeneratePrivate
    ),
    (4412, "std/crypto/ecc", "P384PublicKey", P384PublicKey),
    (4413, "std/crypto/ecc", "P384EcdsaSign", P384EcdsaSign),
    (4414, "std/crypto/ecc", "P384EcdsaVerify", P384EcdsaVerify),
    (4415, "std/crypto/ecc", "P384Ecdh", P384Ecdh),
    (
        4511,
        "std/crypto/keys",
        "P384ExportPkcs8Der",
        P384ExportPkcs8Der
    ),
    (
        4512,
        "std/crypto/keys",
        "P384ImportPkcs8Der",
        P384ImportPkcs8Der
    ),
    (
        4513,
        "std/crypto/keys",
        "P384ExportPkcs8Pem",
        P384ExportPkcs8Pem
    ),
    (
        4514,
        "std/crypto/keys",
        "P384ImportPkcs8Pem",
        P384ImportPkcs8Pem
    ),
    (4406, "std/crypto/ecc", "Secp256k1Ecdh", Secp256k1Ecdh),
    (4601, "std/crypto/jwt", "SignHs256", JoseSignHs256),
    (4602, "std/crypto/jwt", "VerifyHs256", JoseVerifyHs256),
    (
        4603,
        "std/crypto/jwt",
        "EncryptDirA256Gcm",
        JoseEncryptDirA256Gcm
    ),
    (
        4604,
        "std/crypto/jwt",
        "DecryptDirA256Gcm",
        JoseDecryptDirA256Gcm
    ),
    (
        4505,
        "std/crypto/keys",
        "P256ExportSpkiDer",
        P256ExportSpkiDer
    ),
    (
        4506,
        "std/crypto/keys",
        "P256ImportSpkiDer",
        P256ImportSpkiDer
    ),
    (
        4507,
        "std/crypto/keys",
        "P256ExportSpkiPem",
        P256ExportSpkiPem
    ),
    (
        4508,
        "std/crypto/keys",
        "P256ImportSpkiPem",
        P256ImportSpkiPem
    ),
    (
        4515,
        "std/crypto/keys",
        "P384ExportSpkiDer",
        P384ExportSpkiDer
    ),
    (
        4516,
        "std/crypto/keys",
        "P384ImportSpkiDer",
        P384ImportSpkiDer
    ),
    (
        4517,
        "std/crypto/keys",
        "P384ExportSpkiPem",
        P384ExportSpkiPem
    ),
    (
        4518,
        "std/crypto/keys",
        "P384ImportSpkiPem",
        P384ImportSpkiPem
    ),
    (
        4521,
        "std/crypto/keys",
        "Secp256k1ExportPkcs8Der",
        Secp256k1ExportPkcs8Der
    ),
    (
        4522,
        "std/crypto/keys",
        "Secp256k1ImportPkcs8Der",
        Secp256k1ImportPkcs8Der
    ),
    (
        4523,
        "std/crypto/keys",
        "Secp256k1ExportPkcs8Pem",
        Secp256k1ExportPkcs8Pem
    ),
    (
        4524,
        "std/crypto/keys",
        "Secp256k1ImportPkcs8Pem",
        Secp256k1ImportPkcs8Pem
    ),
    (
        4525,
        "std/crypto/keys",
        "Secp256k1ExportSpkiDer",
        Secp256k1ExportSpkiDer
    ),
    (
        4526,
        "std/crypto/keys",
        "Secp256k1ImportSpkiDer",
        Secp256k1ImportSpkiDer
    ),
    (
        4527,
        "std/crypto/keys",
        "Secp256k1ExportSpkiPem",
        Secp256k1ExportSpkiPem
    ),
    (
        4528,
        "std/crypto/keys",
        "Secp256k1ImportSpkiPem",
        Secp256k1ImportSpkiPem
    ),
    (
        4531,
        "std/crypto/keys",
        "Ed25519ExportPkcs8Der",
        Ed25519ExportPkcs8Der
    ),
    (
        4541,
        "std/crypto/keys",
        "X25519ExportPkcs8Der",
        X25519ExportPkcs8Der
    ),
    (
        4532,
        "std/crypto/keys",
        "Ed25519ImportPkcs8Der",
        Ed25519ImportPkcs8Der
    ),
    (
        4542,
        "std/crypto/keys",
        "X25519ImportPkcs8Der",
        X25519ImportPkcs8Der
    ),
    (
        4533,
        "std/crypto/keys",
        "Ed25519ExportPkcs8Pem",
        Ed25519ExportPkcs8Pem
    ),
    (
        4543,
        "std/crypto/keys",
        "X25519ExportPkcs8Pem",
        X25519ExportPkcs8Pem
    ),
    (
        4534,
        "std/crypto/keys",
        "Ed25519ImportPkcs8Pem",
        Ed25519ImportPkcs8Pem
    ),
    (
        4544,
        "std/crypto/keys",
        "X25519ImportPkcs8Pem",
        X25519ImportPkcs8Pem
    ),
    (
        4535,
        "std/crypto/keys",
        "Ed25519ExportSpkiDer",
        Ed25519ExportSpkiDer
    ),
    (
        4545,
        "std/crypto/keys",
        "X25519ExportSpkiDer",
        X25519ExportSpkiDer
    ),
    (
        4536,
        "std/crypto/keys",
        "Ed25519ImportSpkiDer",
        Ed25519ImportSpkiDer
    ),
    (
        4546,
        "std/crypto/keys",
        "X25519ImportSpkiDer",
        X25519ImportSpkiDer
    ),
    (
        4537,
        "std/crypto/keys",
        "Ed25519ExportSpkiPem",
        Ed25519ExportSpkiPem
    ),
    (
        4547,
        "std/crypto/keys",
        "X25519ExportSpkiPem",
        X25519ExportSpkiPem
    ),
    (
        4538,
        "std/crypto/keys",
        "Ed25519ImportSpkiPem",
        Ed25519ImportSpkiPem
    ),
    (
        4548,
        "std/crypto/keys",
        "X25519ImportSpkiPem",
        X25519ImportSpkiPem
    ),
    (4605, "std/crypto/jwt", "SignHs384", JoseSignHs384),
    (4606, "std/crypto/jwt", "VerifyHs384", JoseVerifyHs384),
    (4607, "std/crypto/jwt", "SignHs512", JoseSignHs512),
    (4608, "std/crypto/jwt", "VerifyHs512", JoseVerifyHs512),
    (
        4609,
        "std/crypto/jwt",
        "VerifyHs256Claims",
        JoseVerifyHs256Claims
    ),
    (
        4610,
        "std/crypto/jwt",
        "VerifyHs384Claims",
        JoseVerifyHs384Claims
    ),
    (
        4611,
        "std/crypto/jwt",
        "VerifyHs512Claims",
        JoseVerifyHs512Claims
    ),
    (4612, "std/crypto/jwt", "SignEs256", JoseSignEs256),
    (4613, "std/crypto/jwt", "VerifyEs256", JoseVerifyEs256),
    (
        4614,
        "std/crypto/jwt",
        "VerifyEs256Claims",
        JoseVerifyEs256Claims
    ),
    (4615, "std/crypto/jwt", "SignEs384", JoseSignEs384),
    (4616, "std/crypto/jwt", "VerifyEs384", JoseVerifyEs384),
    (
        4617,
        "std/crypto/jwt",
        "VerifyEs384Claims",
        JoseVerifyEs384Claims
    ),
    (4618, "std/crypto/jwt", "SignEd25519", JoseSignEd25519),
    (4619, "std/crypto/jwt", "VerifyEd25519", JoseVerifyEd25519),
    (
        4620,
        "std/crypto/jwt",
        "VerifyEd25519Claims",
        JoseVerifyEd25519Claims
    ),
    (4621, "std/crypto/jwt", "SignPs256", JoseSignPs256),
    (4622, "std/crypto/jwt", "VerifyPs256", JoseVerifyPs256),
    (
        4623,
        "std/crypto/jwt",
        "VerifyPs256Claims",
        JoseVerifyPs256Claims
    ),
    (4624, "std/crypto/jwt", "SignPs384", JoseSignPs384),
    (4625, "std/crypto/jwt", "VerifyPs384", JoseVerifyPs384),
    (
        4626,
        "std/crypto/jwt",
        "VerifyPs384Claims",
        JoseVerifyPs384Claims
    ),
    (4627, "std/crypto/jwt", "SignPs512", JoseSignPs512),
    (4628, "std/crypto/jwt", "VerifyPs512", JoseVerifyPs512),
    (
        4629,
        "std/crypto/jwt",
        "VerifyPs512Claims",
        JoseVerifyPs512Claims
    ),
    (
        4630,
        "std/crypto/jwt",
        "EncryptRsaOaep256A256Gcm",
        JoseEncryptRsaOaep256A256Gcm
    ),
    (
        4631,
        "std/crypto/jwt",
        "DecryptRsaOaep256A256Gcm",
        JoseDecryptRsaOaep256A256Gcm
    ),
    (3102, "std/crypto/utils", "SecureZeroize", SecureZeroize),
    (
        3101,
        "std/crypto/utils",
        "ConstantTimeEqual",
        ConstantTimeEqual
    ),
    (3201, "std/archive", "ZipEncode", ZipEncode),
    (3202, "std/archive", "ZipDecode", ZipDecode),
    (3203, "std/archive", "TarEncode", TarEncode),
    (3204, "std/archive", "TarDecode", TarDecode),
    (5001, "std/xml", "Parse", XmlParse),
    (5002, "std/xml", "Encode", XmlEncode),
    (5003, "std/xml", "Validate", XmlValidate),
    (5004, "std/xml", "Escape", XmlEscape),
    (5005, "std/xml", "Unescape", XmlUnescape),
    (5006, "std/xml", "Format", XmlFormat),
    (5007, "std/xml", "Minify", XmlMinify),
    (5008, "std/xml", "Select", XmlSelect),
    (5101, "std/yaml", "Parse", YamlParse),
    (5102, "std/yaml", "Encode", YamlEncode),
    (5103, "std/yaml", "Validate", YamlValidate),
    (5104, "std/yaml", "ToJson", YamlParse),
    (5105, "std/yaml", "FromJson", YamlEncode),
    (5106, "std/yaml", "ParseAll", YamlParseAll),
    (5201, "std/toml", "Parse", TomlParse),
    (5202, "std/toml", "Encode", TomlEncode),
    (5203, "std/toml", "Validate", TomlValidate),
    (5204, "std/toml", "ToJson", TomlToJson),
    (5205, "std/toml", "FromJson", TomlFromJson),
    (5301, "std/markdown", "Parse", MarkdownParse),
    (5302, "std/markdown", "ToHtml", MarkdownHtml),
    (5303, "std/markdown", "ToPlainText", MarkdownPlain),
    (5304, "std/markdown", "Escape", MarkdownEscape),
    (5305, "std/markdown", "ExtractLinks", MarkdownLinks),
    (5306, "std/markdown", "ExtractHeadings", MarkdownHeadings),
    (5307, "std/markdown", "ExtractImages", MarkdownImages),
    (5401, "std/format", "Number", FormatNumber),
    (5402, "std/format", "Decimal", FormatDecimal),
    (5403, "std/format", "Currency", FormatCurrency),
    (5404, "std/format", "Percent", FormatPercent),
    (5405, "std/format", "ByteSize", FormatByteSize),
    (5406, "std/format", "Duration", FormatDuration),
    (5407, "std/format", "Date", FormatDate),
    (5408, "std/format", "Time", FormatTime),
    (5409, "std/format", "DateTime", FormatDateTime),
    (5410, "std/format", "Scientific", FormatScientific),
    (5411, "std/format", "Hex", FormatHex),
    (5412, "std/format", "Binary", FormatBinary),
    (5413, "std/format", "Octal", FormatOctal),
    (5501, "std/url", "Parse", UrlParse),
    (5502, "std/url", "Build", UrlBuild),
    (5503, "std/url", "Validate", ValidUrl),
    (5504, "std/url", "Normalize", UrlNormalize),
    (5505, "std/url", "Resolve", UrlResolve),
    (5506, "std/url", "Join", UrlResolve),
    (5507, "std/url", "ParseQuery", UrlParseQuery),
    (5508, "std/url", "BuildQuery", UrlBuildQuery),
    (5509, "std/url", "GetScheme", UrlGetScheme),
    (5510, "std/url", "GetHost", UrlGetHost),
    (5511, "std/url", "GetPort", UrlGetPort),
    (5512, "std/url", "GetPath", UrlGetPath),
    (5513, "std/url", "GetFragment", UrlGetFragment),
    (5514, "std/url", "GetOrigin", UrlGetOrigin),
    (5601, "std/uuid", "V4", UuidV4),
    (5602, "std/uuid", "V5", UuidV5),
    (5603, "std/uuid", "V7", UuidV7),
    (5604, "std/uuid", "Validate", ValidUuid),
    (5605, "std/uuid", "Version", UuidVersion),
    (5606, "std/uuid", "Variant", UuidVariant),
    (5607, "std/uuid", "Nil", UuidNil),
    (5608, "std/uuid", "Max", UuidMax),
    (5609, "std/uuid", "IsNil", UuidIsNil),
    (5610, "std/uuid", "Compare", UuidCompare),
    (5611, "std/uuid", "Timestamp", UuidTimestamp),
    (6000, "std/binary", "ReadI8", ReadI8),
    (6001, "std/binary", "WriteI8", WriteI8),
    (6002, "std/binary", "ReadI16LE", ReadI16LE),
    (6003, "std/binary", "WriteI16LE", WriteI16LE),
    (6004, "std/binary", "ReadI16BE", ReadI16BE),
    (6005, "std/binary", "WriteI16BE", WriteI16BE),
    (6006, "std/binary", "ReadI32LE", ReadI32LE),
    (6007, "std/binary", "WriteI32LE", WriteI32LE),
    (6008, "std/binary", "ReadI32BE", ReadI32BE),
    (6009, "std/binary", "WriteI32BE", WriteI32BE),
    (6010, "std/binary", "ReadF32LE", ReadF32LE),
    (6011, "std/binary", "WriteF32LE", WriteF32LE),
    (6012, "std/binary", "ReadF32BE", ReadF32BE),
    (6013, "std/binary", "WriteF32BE", WriteF32BE),
    (6014, "std/binary", "ReadF64LE", ReadF64LE),
    (6015, "std/binary", "WriteF64LE", WriteF64LE),
    (6016, "std/binary", "ReadF64BE", ReadF64BE),
    (6017, "std/binary", "WriteF64BE", WriteF64BE),
    (6018, "std/binary", "ReadU8", ReadU8),
    (6019, "std/binary", "WriteU8", WriteU8),
    (6020, "std/binary", "ReadU64LE", ReadU64LE),
    (6021, "std/binary", "WriteU64LE", WriteU64LE),
    (6022, "std/binary", "ReadU64BE", ReadU64BE),
    (6023, "std/binary", "WriteU64BE", WriteU64BE),
    (6024, "std/binary", "BitAnd", BitAnd),
    (6025, "std/binary", "BitOr", BitOr),
    (6026, "std/binary", "BitXor", BitXor),
    (6027, "std/binary", "BitNot", BitNot),
    (6028, "std/binary", "ShiftLeft", ShiftLeft),
    (6029, "std/binary", "ShiftRight", ShiftRight),
    (6030, "std/binary", "ShiftRightLogical", ShiftRightLogical),
    (6031, "std/cbor", "EncodeBytes", CborEncodeBytes),
    (6032, "std/cbor", "DecodeBytes", CborDecodeBytes),
    (6033, "std/msgpack", "EncodeBytes", MpEncodeBytes),
    (6034, "std/msgpack", "DecodeBytes", MpDecodeBytes),
    (6035, "std/cbor", "EncodeTag", CborEncodeTag),
    (6036, "std/cbor", "DecodeTag", CborDecodeTag),
    (6037, "std/msgpack", "EncodeExtension", MpEncodeExtension),
    (6038, "std/msgpack", "DecodeExtension", MpDecodeExtension),
    (6039, "std/msgpack", "EncodeTimestamp", MpEncodeTimestamp),
    (6040, "std/msgpack", "DecodeTimestamp", MpDecodeTimestamp),
    (6041, "std/ini", "Validate", IniValidate),
    (6042, "std/ini", "Normalize", IniNormalize),
    (6043, "std/ini", "Get", IniGet),
    (6048, "std/compression", "ZstdCompress", ZstdCompress),
    (6049, "std/compression", "ZstdDecompress", ZstdDecompress),
    (
        6050,
        "std/archive",
        "ZipEncodeCompressed",
        ZipEncodeCompressed
    ),
    (6051, "std/archive", "ZipEncodeTree", ZipEncodeTree),
    (6052, "std/archive", "TarEncodeTree", TarEncodeTree),
    (6053, "std/archive", "ZipDecodeTree", ZipDecodeTree),
    (6054, "std/archive", "TarDecodeTree", TarDecodeTree),
    (6055, "std/sort", "Ints", SortInts),
    (6056, "std/sort", "Strings", SortStrings),
    (6057, "std/search", "ContainsInt", ContainsInt),
    (6058, "std/search", "ContainsString", ContainsString),
    (6059, "std/search", "IndexInt", IndexInt),
    (6060, "std/search", "IndexString", IndexString),
    (6061, "std/search", "IndexText", StringIndex),
    (6062, "std/search", "ContainsText", Contains),
    (6063, "std/unicode", "Utf8Encode", Utf8Encode),
    (6064, "std/unicode", "Utf8Decode", Utf8Decode),
    (6065, "std/unicode", "ScalarCount", StringLen),
    (6066, "std/search", "BinarySearchInt", BinarySearchInt),
    (6067, "std/search", "BinarySearchString", BinarySearchString),
    (6068, "std/unicode", "NFC", UnicodeNFC),
    (6069, "std/unicode", "NFD", UnicodeNFD),
    (6070, "std/unicode", "NFKC", UnicodeNFKC),
    (6071, "std/unicode", "NFKD", UnicodeNFKD),
    (6072, "std/unicode", "Graphemes", UnicodeGraphemes),
    (6073, "std/unicode", "GraphemeCount", UnicodeGraphemeCount),
    (6074, "std/unicode", "IsAlphabetic", UnicodeIsAlphabetic),
    (6075, "std/unicode", "IsNumeric", UnicodeIsNumeric),
    (6076, "std/unicode", "IsWhitespace", UnicodeIsWhitespace),
    (6077, "std/unicode", "IsControl", UnicodeIsControl),
    (6078, "std/time", "Timestamp", TimeTimestamp),
    (6079, "std/time", "Parts", TimeParts),
    (6080, "std/time", "ParseIso8601", TimeParseIso8601),
    (6081, "std/time", "FormatIso8601", TimeFormatIso8601),
    (6082, "std/time", "AddSeconds", TimeAddSeconds),
    (6083, "std/time", "Difference", TimeDifference),
    (6084, "std/time", "Weekday", TimeWeekday),
    (6085, "std/unicode", "CaseFold", UnicodeCaseFold),
    (6087, "std/time", "AddDays", TimeAddDays),
    (6088, "std/time", "DayOfYear", TimeDayOfYear),
    (6089, "std/cbor", "EncodeTyped", CborEncodeTyped),
    (6090, "std/cbor", "DecodeTyped", CborDecodeTyped),
    (6091, "std/msgpack", "EncodeTyped", MpEncodeTyped),
    (6092, "std/msgpack", "DecodeTyped", MpDecodeTyped),
];

/// Constructs the stable builtin `Id` from registry entry `e` (`&Entry`) by combining its
/// number with the reserved domain. Panics only if the resulting ID is zero, which the
/// fixed domain prevents.
fn id(e: &Entry) -> Id {
    Id::new(DOMAIN | u128::from(e.number)).expect("nonzero standard ID")
}

/// Checks whether `path` (`&str`) has at least one entry in the ordinary builtin catalog.
/// Returns `bool`.
pub fn has_package(path: &str) -> bool {
    path == "std/info"
        || path == "std/fs"
        || crate::network_contract::OPERATIONS
            .iter()
            .any(|op| op.path() == path)
        || path == crate::process_contract::PATH
        || ENTRIES.iter().any(|e| e.path == path)
}

/// Looks up the ordinary builtin at package `path` and function `name` (both `&str`).
/// Returns `Option<(Id, Signature)>`, or `None` when no entry matches.
pub fn named(path: &str, name: &str) -> Option<(Id, Signature)> {
    if let Some(op) = crate::network_contract::NetOp::named(path, name) {
        return Some((op.id(), op.signature()));
    }
    if let Some(op) = crate::process_contract::ProcOp::named(path, name) {
        return Some((op.id(), op.signature()));
    }
    if path == "std/fs" {
        return crate::fs_contract::OPERATIONS
            .iter()
            .find(|op| op.name() == name)
            .map(|op| (op.id(), op.signature()));
    }
    ENTRIES
        .iter()
        .find(|e| e.path == path && e.name == name)
        .map(|e| (id(e), e.op.signature()))
}

/// Resolves `id` (`Id`) to an ordinary builtin. Returns `Option<Builtin>`; IDs outside the
/// reserved domain and unknown numbers return `None`.
pub fn lookup(id: Id) -> Option<Builtin> {
    if let Some(op) = crate::network_contract::NetOp::from_id(id) {
        return Some(Builtin::Network(op));
    }
    if let Some(op) = crate::process_contract::ProcOp::from_id(id) {
        return Some(Builtin::Process(op));
    }
    if let Some(op) = crate::fs_contract::FsOp::from_id(id) {
        return Some(Builtin::FileSystem(op));
    }
    if !reserved_id(id) {
        return None;
    }
    ENTRIES
        .iter()
        .find(|e| e.number == id.get() as u64)
        .map(|e| e.op)
}

/// Returns an iterator over ordinary builtins as `(package, name, Id, Signature)` tuples.
/// The first two fields are static string references; generic JSON operations are listed
/// separately.
pub fn catalog() -> impl Iterator<Item = (&'static str, &'static str, Id, Signature)> {
    ENTRIES
        .iter()
        .map(|e| (e.path, e.name, id(e), e.op.signature()))
        .chain(
            crate::fs_contract::OPERATIONS
                .into_iter()
                .map(|op| ("std/fs", op.name(), op.id(), op.signature())),
        )
        .chain(
            crate::network_contract::OPERATIONS
                .into_iter()
                .map(|op| (op.path(), op.name(), op.id(), op.signature())),
        )
        .chain(crate::process_contract::OPERATIONS.into_iter().map(|op| {
            (
                crate::process_contract::PATH,
                op.name(),
                op.id(),
                op.signature(),
            )
        }))
}

/// Wraps element type `t` (`Type`) in an immutable shared slice-type descriptor. Returns
/// `Type`.
fn slice(t: Type) -> Type {
    Type::Slice(Arc::new(t))
}

/// Constructs the guest `(value, error)` tuple type for result type `t` (`Type`). Returns
/// `Type`.
fn outcome(t: Type) -> Type {
    Type::Tuple(vec![t, Type::Error].into())
}

/// Returns the `Type` descriptor for a map from strings to strings.
fn string_map() -> Type {
    Type::Map(Arc::new(Type::String), Arc::new(Type::String))
}
fn archive_map() -> Type {
    Type::Map(Arc::new(Type::String), Arc::new(slice(Type::Byte)))
}

impl Builtin {
    /// Returns the `Signature` for this `Builtin`, defining argument types and its result
    /// type. Recoverable guest failures use value/error tuples where declared.
    pub fn signature(self) -> Signature {
        use Type::{Bool, Byte, Float64, Int, String};
        let (args, result) = match self {
            FileSystem(op) => return op.signature(),
            Network(op) => return op.signature(),
            Process(op) => return op.signature(),
            UnicodeCaseFold => (vec![String], outcome(String)),
            TimeAddDays => (vec![Int, Int], outcome(Int)),
            TimeDayOfYear => (vec![Int], outcome(Int)),

            ReadI8 => (vec![slice(Byte)], outcome(Int)),
            WriteI8 => (vec![Int], outcome(slice(Byte))),
            ReadI16LE => (vec![slice(Byte)], outcome(Int)),
            WriteI16LE => (vec![Int], outcome(slice(Byte))),
            ReadI16BE => (vec![slice(Byte)], outcome(Int)),
            WriteI16BE => (vec![Int], outcome(slice(Byte))),
            ReadI32LE => (vec![slice(Byte)], outcome(Int)),
            WriteI32LE => (vec![Int], outcome(slice(Byte))),
            ReadI32BE => (vec![slice(Byte)], outcome(Int)),
            WriteI32BE => (vec![Int], outcome(slice(Byte))),
            ReadF32LE => (vec![slice(Byte)], outcome(Float64)),
            WriteF32LE => (vec![Float64], outcome(slice(Byte))),
            ReadF32BE => (vec![slice(Byte)], outcome(Float64)),
            WriteF32BE => (vec![Float64], outcome(slice(Byte))),
            ReadF64LE => (vec![slice(Byte)], outcome(Float64)),
            WriteF64LE => (vec![Float64], outcome(slice(Byte))),
            ReadF64BE => (vec![slice(Byte)], outcome(Float64)),
            WriteF64BE => (vec![Float64], outcome(slice(Byte))),
            ReadU8 => (vec![slice(Byte)], outcome(Int)),
            WriteU8 => (vec![Int], outcome(slice(Byte))),
            ReadU64LE => (vec![slice(Byte)], outcome(String)),
            WriteU64LE => (vec![String], outcome(slice(Byte))),
            ReadU64BE => (vec![slice(Byte)], outcome(String)),
            WriteU64BE => (vec![String], outcome(slice(Byte))),
            BitAnd => (vec![Int, Int], Int),
            BitOr => (vec![Int, Int], Int),
            BitXor => (vec![Int, Int], Int),
            BitNot => (vec![Int], Int),
            ShiftLeft => (vec![Int, Int], outcome(Int)),
            ShiftRight => (vec![Int, Int], outcome(Int)),
            ShiftRightLogical => (vec![Int, Int], outcome(Int)),
            CborEncodeTyped | MpEncodeTyped => (vec![String], outcome(slice(Byte))),
            CborDecodeTyped | MpDecodeTyped => (vec![slice(Byte)], outcome(String)),
            CborEncodeBytes => (vec![slice(Byte)], outcome(slice(Byte))),
            CborDecodeBytes => (vec![slice(Byte)], outcome(slice(Byte))),
            MpEncodeBytes => (vec![slice(Byte)], outcome(slice(Byte))),
            MpDecodeBytes => (vec![slice(Byte)], outcome(slice(Byte))),
            CborEncodeTag => (vec![Int, String], outcome(slice(Byte))),
            CborDecodeTag => (vec![slice(Byte)], outcome(slice(String))),
            MpEncodeExtension => (vec![Int, slice(Byte)], outcome(slice(Byte))),
            MpDecodeExtension => (vec![slice(Byte)], outcome(slice(slice(Byte)))),
            MpEncodeTimestamp => (vec![Int, Int], outcome(slice(Byte))),
            MpDecodeTimestamp => (vec![slice(Byte)], outcome(slice(Int))),
            IniValidate => (vec![String], Bool),
            IniNormalize => (vec![String], outcome(String)),
            IniGet => (vec![String, String, String], outcome(String)),
            ZstdCompress => (vec![slice(Byte)], outcome(slice(Byte))),
            ZstdDecompress => (vec![slice(Byte), Int], outcome(slice(Byte))),
            ZipEncodeCompressed => (vec![archive_map()], outcome(slice(Byte))),
            ZipEncodeTree => (vec![archive_map()], outcome(slice(Byte))),
            TarEncodeTree => (vec![archive_map()], outcome(slice(Byte))),
            ZipDecodeTree => (vec![slice(Byte), Int], outcome(archive_map())),
            TarDecodeTree => (vec![slice(Byte), Int], outcome(archive_map())),
            BinarySearchInt => (vec![slice(Int), Int], outcome(Int)),
            BinarySearchString => (vec![slice(String), String], outcome(Int)),
            UnicodeNFC => (vec![String], outcome(String)),
            UnicodeNFD => (vec![String], outcome(String)),
            UnicodeNFKC => (vec![String], outcome(String)),
            UnicodeNFKD => (vec![String], outcome(String)),
            UnicodeGraphemes => (vec![String], outcome(slice(String))),
            UnicodeGraphemeCount => (vec![String], outcome(Int)),
            UnicodeIsAlphabetic => (vec![String], Bool),
            UnicodeIsNumeric => (vec![String], Bool),
            UnicodeIsWhitespace => (vec![String], Bool),
            UnicodeIsControl => (vec![String], Bool),
            TimeTimestamp => (vec![Int, Int, Int, Int, Int, Int], outcome(Int)),
            TimeParts => (vec![Int], outcome(slice(Int))),
            TimeParseIso8601 => (vec![String], outcome(Int)),
            TimeFormatIso8601 => (vec![Int], outcome(String)),
            TimeAddSeconds => (vec![Int, Int], outcome(Int)),
            TimeDifference => (vec![Int, Int], outcome(Int)),
            TimeWeekday => (vec![Int], outcome(Int)),
            XmlParse => (vec![String], outcome(String)),
            XmlEncode => (vec![String], outcome(String)),
            XmlValidate => (vec![String], Bool),
            XmlEscape => (vec![String], outcome(String)),
            XmlUnescape => (vec![String], outcome(String)),
            XmlFormat => (vec![String], outcome(String)),
            XmlMinify => (vec![String], outcome(String)),
            XmlSelect => (vec![String, String], outcome(String)),
            YamlParse => (vec![String], outcome(String)),
            YamlEncode => (vec![String], outcome(String)),
            YamlValidate => (vec![String], Bool),
            YamlParseAll => (vec![String], outcome(String)),
            TomlParse => (vec![String], outcome(String)),
            TomlEncode => (vec![String], outcome(String)),
            TomlValidate => (vec![String], Bool),
            TomlToJson => (vec![String], outcome(String)),
            TomlFromJson => (vec![String], outcome(String)),
            MarkdownParse => (vec![String], outcome(String)),
            MarkdownHtml => (vec![String], outcome(String)),
            MarkdownPlain => (vec![String], outcome(String)),
            MarkdownEscape => (vec![String], outcome(String)),
            MarkdownLinks => (vec![String], outcome(slice(String))),
            MarkdownHeadings => (vec![String], outcome(slice(String))),
            MarkdownImages => (vec![String], outcome(slice(String))),
            FormatNumber => (vec![Float64, Int, String], outcome(String)),
            FormatDecimal => (vec![String, Int, String], outcome(String)),
            FormatCurrency => (vec![String, String, Int, String], outcome(String)),
            FormatPercent => (vec![Float64, Int, String], outcome(String)),
            FormatByteSize => (vec![Int, Int, String], outcome(String)),
            FormatDuration => (vec![Int], outcome(String)),
            FormatDate => (vec![Int, Int, Int, String], outcome(String)),
            FormatTime => (vec![Int, Int, Int], outcome(String)),
            FormatDateTime => (vec![Int, Int, Int, Int, Int, Int, String], outcome(String)),
            FormatScientific => (vec![Float64, Int, String], outcome(String)),
            FormatHex => (vec![Int], outcome(String)),
            FormatBinary => (vec![Int], outcome(String)),
            FormatOctal => (vec![Int], outcome(String)),
            UrlParse => (vec![String], outcome(String)),
            UrlBuild => (vec![String], outcome(String)),
            UrlNormalize => (vec![String], outcome(String)),
            UrlResolve => (vec![String, String], outcome(String)),
            UrlParseQuery => (vec![String], outcome(String)),
            UrlBuildQuery => (vec![String], outcome(String)),
            UrlGetScheme => (vec![String], outcome(String)),
            UrlGetHost => (vec![String], outcome(String)),
            UrlGetPort => (vec![String], outcome(Int)),
            UrlGetPath => (vec![String], outcome(String)),
            UrlGetFragment => (vec![String], outcome(String)),
            UrlGetOrigin => (vec![String], outcome(String)),
            UuidV4 => (vec![], outcome(String)),
            UuidV5 => (vec![String, String], outcome(String)),
            UuidV7 => (vec![Int], outcome(String)),
            UuidVersion => (vec![String], outcome(Int)),
            UuidVariant => (vec![String], outcome(String)),
            UuidNil => (vec![], outcome(String)),
            UuidMax => (vec![], outcome(String)),
            UuidIsNil => (vec![String], Bool),
            UuidCompare => (vec![String, String], outcome(Int)),
            UuidTimestamp => (vec![String], outcome(Int)),
            Launch(LaunchOp::ArgCount) => (vec![], Int),
            Launch(LaunchOp::ArgGet) => (vec![Int], outcome(String)),
            Launch(LaunchOp::ArgAll | LaunchOp::EnvNames) => (vec![], slice(String)),
            Launch(LaunchOp::EnvGet) => (vec![String], outcome(String)),
            Launch(LaunchOp::EnvHas) => (vec![String], Bool),
            Launch(LaunchOp::EnvSet) => (vec![String, String], Type::Error),
            Launch(LaunchOp::EnvRemove) => (vec![String], Type::Error),
            Dynamic(crate::dynload::DynLibOp::Load) => (vec![String], outcome(String)),
            Dynamic(crate::dynload::DynLibOp::Resolve) => {
                (vec![String, String, Int, Int, Int], Type::Error)
            }
            PrivacyProvider => (vec![], Bool),
            PrivacyFocused | PrivacyVisible | PrivacyLocked => (vec![], Int),
            Upper | Lower | Trim => (vec![String], String),
            Contains | StartsWith | EndsWith => (vec![String, String], Bool),
            StringLen => (vec![String], Int),
            Replace => (vec![String, String, String], String),
            Split => (vec![String, String], slice(String)),
            Join => (vec![slice(String), String], String),
            StringSlice => (vec![String, Int, Int], outcome(String)),
            Abs => (vec![Int], Int),
            Min | Max | Gcd => (vec![Int, Int], Int),
            Clamp => (vec![Int, Int, Int], outcome(Int)),
            Pow => (vec![Int, Int], outcome(Int)),
            IntToString => (vec![Int], String),
            ParseInt => (vec![String], outcome(Int)),
            BoolToString => (vec![Bool], String),
            ParseBool => (vec![String], outcome(Bool)),
            Sum => (vec![slice(Int)], Int),
            SortInts | ReverseInts => (vec![slice(Int)], slice(Int)),
            SortStrings => (vec![slice(String)], slice(String)),
            ContainsInt => (vec![slice(Int), Int], Bool),
            HexEncode => (vec![slice(Byte)], outcome(String)),
            HexDecode => (vec![String], outcome(slice(Byte))),
            Utf8Encode => (vec![String], outcome(slice(Byte))),
            Utf8Decode => (vec![slice(Byte)], outcome(String)),
            BytesLen => (vec![slice(Byte)], Int),
            IsLeapYear => (vec![Int], Bool),
            DaysInMonth => (vec![Int, Int], outcome(Int)),
            Base64Encode => (vec![slice(Byte)], outcome(String)),
            Base64Decode => (vec![String], outcome(slice(Byte))),
            FloatAbs | Floor | Ceil | Round | Trunc => (vec![Float64], Float64),
            FloatMin | FloatMax => (vec![Float64, Float64], Float64),
            Sqrt => (vec![Float64], outcome(Float64)),
            FloatToString => (vec![Float64], String),
            ParseFloat => (vec![String], outcome(Float64)),
            BytesConcat => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            BytesEqual => (vec![slice(Byte), slice(Byte)], Bool),
            Repeat => (vec![String, Int], outcome(String)),
            StringIndex => (vec![String, String], Int),
            FormatInt => (vec![Int, Int], outcome(String)),
            FormatFloat => (vec![Float64, Int], outcome(String)),
            JsonValid => (vec![String], Bool),
            JsonQuote | JsonUnquote => (vec![String], outcome(String)),
            JsonInt => (vec![Int], outcome(String)),
            JsonFloat => (vec![Float64], outcome(String)),
            JsonBool => (vec![Bool], outcome(String)),
            JsonEncodeStrings => (vec![slice(String)], outcome(String)),
            JsonEncodeStringMap => (vec![string_map()], outcome(String)),
            JsonDecodeStringMap => (vec![String], outcome(string_map())),
            Base64UrlEncode | Base58Encode | UuidFormat | UuidV4FromBytes => {
                (vec![slice(Byte)], outcome(String))
            }
            Base64UrlDecode | Base58Decode | UuidParse => (vec![String], outcome(slice(Byte))),
            Bech32Encode | Bech32mEncode => (vec![String, slice(Byte)], outcome(String)),
            Bech32Decode | Bech32mDecode => (vec![String, String], outcome(slice(Byte))),
            ValidEmail | ValidUrl | ValidDomain | ValidIpv4 | ValidIpv6 | ValidUuid
            | ValidHostname => (vec![String], Bool),
            CsvEncode => (vec![slice(slice(String))], outcome(String)),
            CsvDecode => (vec![String], outcome(slice(slice(String)))),
            BytesSlice => (vec![slice(Byte), Int, Int], outcome(slice(Byte))),
            BytesReverse => (vec![slice(Byte)], slice(Byte)),
            ReverseStrings => (vec![slice(String)], slice(String)),
            ContainsString => (vec![slice(String), String], Bool),
            IndexInt => (vec![slice(Int), Int], Int),
            IndexString => (vec![slice(String), String], Int),
            DecimalNormalize => (vec![String], outcome(String)),
            DecimalAdd | DecimalSub | DecimalMul | DecimalDiv => {
                (vec![String, String], outcome(String))
            }
            DecimalCompare => (vec![String, String], outcome(Int)),
            ReadU16LE | ReadU16BE | ReadU32LE | ReadU32BE | ReadI64LE | ReadI64BE => {
                (vec![slice(Byte)], outcome(Int))
            }
            WriteU16LE | WriteU16BE | WriteU32LE | WriteU32BE | WriteI64LE | WriteI64BE => {
                (vec![Int], outcome(slice(Byte)))
            }
            Crc32 | Crc32c | Adler32 => (vec![slice(Byte)], Int),
            SemverValid => (vec![String], Bool),
            SemverParse => (vec![String], outcome(slice(String))),
            SemverCompare => (vec![String, String], outcome(Int)),
            Mean | Median | Variance | StandardDeviation => (vec![slice(Int)], outcome(Float64)),
            UrlEncodeComponent | UrlDecodeComponent => (vec![String], outcome(String)),
            ColorParseHex => (vec![String], outcome(slice(Float64))),
            ColorToHex => (vec![slice(Float64)], outcome(String)),
            ColorToHsl => (vec![slice(Float64)], outcome(slice(Float64))),
            ColorFromHsl => (vec![slice(Float64)], outcome(slice(Float64))),
            ColorInterpolate => (
                vec![slice(Float64), slice(Float64), Float64],
                outcome(slice(Float64)),
            ),
            ColorContrast => (vec![slice(Float64), slice(Float64)], outcome(Float64)),
            GeoDistance => (vec![slice(Float64), slice(Float64)], outcome(Float64)),
            GeoDot => (vec![slice(Float64), slice(Float64)], outcome(Float64)),
            GeoCross => (vec![slice(Float64), slice(Float64)], outcome(Float64)),
            GeoAdd => (
                vec![slice(Float64), slice(Float64)],
                outcome(slice(Float64)),
            ),
            GeoSub => (
                vec![slice(Float64), slice(Float64)],
                outcome(slice(Float64)),
            ),
            GeoScale => (vec![slice(Float64), Float64], outcome(slice(Float64))),
            GeoNormalize => (vec![slice(Float64)], outcome(slice(Float64))),
            GeoContains => (vec![slice(Float64), slice(Float64)], outcome(Bool)),
            GeoIntersection => (
                vec![slice(Float64), slice(Float64)],
                outcome(slice(Float64)),
            ),
            GeoCollides => (vec![slice(Float64), slice(Float64)], outcome(Bool)),
            GeoLength => (vec![slice(Float64)], outcome(Float64)),
            RandomNext => (vec![Int, Int], outcome(Int)),
            RandomFloat => (vec![Int, Int], outcome(Float64)),
            RandomRange => (vec![Int, Int, Int, Int], outcome(Int)),
            BigNormalize => (vec![String], outcome(String)),
            BigAdd => (vec![String, String], outcome(String)),
            BigSub => (vec![String, String], outcome(String)),
            BigMul => (vec![String, String], outcome(String)),
            BigDiv => (vec![String, String], outcome(String)),
            BigMod => (vec![String, String], outcome(String)),
            BigCompare => (vec![String, String], outcome(Int)),
            BigPow => (vec![String, Int], outcome(String)),
            BigNegate => (vec![String], outcome(String)),
            BigAbs => (vec![String], outcome(String)),
            RegexValidate => (vec![String], Bool),
            RegexMatch => (vec![String, String], outcome(Bool)),
            RegexFind => (vec![String, String], outcome(slice(String))),
            RegexFindAll => (vec![String, String], outcome(slice(String))),
            RegexReplace => (vec![String, String, String], outcome(String)),
            RegexReplaceAll => (vec![String, String, String], outcome(String)),
            RegexSplit => (vec![String, String], outcome(slice(String))),
            RegexCapture => (vec![String, String], outcome(slice(String))),
            HashSha256 => (vec![slice(Byte)], slice(Byte)),
            HashSha384 => (vec![slice(Byte)], slice(Byte)),
            HashSha512 => (vec![slice(Byte)], slice(Byte)),
            HashSha3_224 => (vec![slice(Byte)], slice(Byte)),
            HashSha3_256 => (vec![slice(Byte)], slice(Byte)),
            HashSha3_384 => (vec![slice(Byte)], slice(Byte)),
            HashSha3_512 => (vec![slice(Byte)], slice(Byte)),
            HashBlake2b512 => (vec![slice(Byte)], slice(Byte)),
            HashBlake2s256 => (vec![slice(Byte)], slice(Byte)),
            HashRipemd160 => (vec![slice(Byte)], slice(Byte)),
            HashShake128 => (vec![slice(Byte), Int], outcome(slice(Byte))),
            HashShake256 => (vec![slice(Byte), Int], outcome(slice(Byte))),
            Base58CheckEncode => (vec![slice(Byte)], outcome(String)),
            Base58CheckDecode => (vec![String], outcome(slice(Byte))),
            DeflateCompress => (vec![slice(Byte)], outcome(slice(Byte))),
            DeflateDecompress => (vec![slice(Byte), Int], outcome(slice(Byte))),
            GzipCompress => (vec![slice(Byte)], outcome(slice(Byte))),
            GzipDecompress => (vec![slice(Byte), Int], outcome(slice(Byte))),
            CborEncode => (vec![String], outcome(slice(Byte))),
            CborDecode => (vec![slice(Byte)], outcome(String)),
            MessagePackEncode => (vec![String], outcome(slice(Byte))),
            MessagePackDecode => (vec![slice(Byte)], outcome(String)),
            IniDecode => (vec![String], outcome(slice(slice(String)))),
            IniEncode => (vec![slice(slice(String))], outcome(String)),
            HtmlEscape => (vec![String], outcome(String)),
            BitcoinP2pkh => (vec![String, slice(Byte)], outcome(String)),
            BitcoinP2sh => (vec![String, slice(Byte)], outcome(String)),
            BitcoinWitness => (vec![String, Int, slice(Byte)], outcome(String)),
            BitcoinAddressKind => (vec![String, String], outcome(String)),
            BitcoinValidateAddress => (vec![String, String], Bool),
            BitcoinWifEncode => (vec![String, slice(Byte), Bool], outcome(String)),
            BitcoinWifDecode => (vec![String, String, Bool], outcome(slice(Byte))),
            BitcoinWalletPath => (vec![String, Int, Int, Int, Int], outcome(String)),
            BitcoinParsePath => (vec![String], outcome(slice(Int))),
            CryptoRandomBytes => (vec![Int], outcome(slice(Byte))),
            BitcoinMnemonicFromEntropy => (vec![String, slice(Byte)], outcome(String)),
            BitcoinMnemonicGenerate => (vec![String, Int], outcome(String)),
            BitcoinMnemonicValid => (vec![String, String], Bool),
            BitcoinMnemonicSeed => (vec![String, String, String], outcome(slice(Byte))),
            BitcoinDerivePrivate => (vec![String, slice(Byte), String], outcome(String)),
            BitcoinNeuter => (vec![String, String], outcome(String)),
            BitcoinDerivePublic => (vec![String, String, String], outcome(String)),
            BitcoinExtendedScalar => (vec![String, String], outcome(slice(Byte))),

            BitcoinGeneratePrivate => (vec![], outcome(slice(Byte))),
            BitcoinPublicKey => (vec![slice(Byte)], outcome(slice(Byte))),
            BitcoinEcdsaSign => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            BitcoinEcdsaVerify => (vec![slice(Byte), slice(Byte), slice(Byte)], Bool),
            BitcoinSchnorrPublicKey => (vec![slice(Byte)], outcome(slice(Byte))),
            BitcoinSchnorrSign => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            BitcoinSchnorrVerify => (vec![slice(Byte), slice(Byte), slice(Byte)], Bool),
            X25519GeneratePrivate => (vec![], outcome(slice(Byte))),
            X25519PublicKey => (vec![slice(Byte)], outcome(slice(Byte))),
            X25519SharedSecret => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            MlKemKeyGen => (vec![], outcome(slice(slice(Byte)))),
            MlKemEncapsulate => (vec![slice(Byte)], outcome(slice(slice(Byte)))),
            MlKemDecapsulate => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            MlDsaKeyGen => (vec![], outcome(slice(slice(Byte)))),
            MlDsaSign => (
                vec![slice(Byte), slice(Byte), slice(Byte)],
                outcome(slice(Byte)),
            ),
            MlDsaVerify => (
                vec![slice(Byte), slice(Byte), slice(Byte), slice(Byte)],
                Bool,
            ),
            SlhDsaKeyGen => (vec![], outcome(slice(slice(Byte)))),
            SlhDsaSign => (
                vec![slice(Byte), slice(Byte), slice(Byte)],
                outcome(slice(Byte)),
            ),
            SlhDsaVerify => (
                vec![slice(Byte), slice(Byte), slice(Byte), slice(Byte)],
                Bool,
            ),
            HybridClient => (vec![], outcome(slice(slice(Byte)))),
            HybridServer => (vec![slice(Byte)], outcome(slice(slice(Byte)))),
            HybridFinish => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            BitcoinConvertExtended => (vec![String, String, Int], outcome(String)),
            BitcoinExtendedPublic => (vec![String, String], outcome(slice(Byte))),
            BitcoinDeriveChildPrivate => (vec![String, String, String], outcome(String)),
            BitcoinTaprootOutput => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            BitcoinTaprootPrivate => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            BitcoinAddressFromPublic => (vec![String, Int, slice(Byte)], outcome(String)),
            BitcoinAddressFromScript => (vec![String, slice(Byte), Bool], outcome(String)),
            Ed25519GeneratePrivate => (vec![], outcome(slice(Byte))),
            Ed25519PublicKey => (vec![slice(Byte)], outcome(slice(Byte))),
            Ed25519Sign => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            Ed25519Verify => (vec![slice(Byte), slice(Byte), slice(Byte)], Bool),
            Aes128GcmSeal => (
                vec![slice(Byte), slice(Byte), slice(Byte)],
                outcome(slice(Byte)),
            ),
            Aes128GcmOpen => (
                vec![slice(Byte), slice(Byte), slice(Byte)],
                outcome(slice(Byte)),
            ),
            Aes256GcmSeal => (
                vec![slice(Byte), slice(Byte), slice(Byte)],
                outcome(slice(Byte)),
            ),
            Aes256GcmOpen => (
                vec![slice(Byte), slice(Byte), slice(Byte)],
                outcome(slice(Byte)),
            ),
            ChaCha20Poly1305Seal => (
                vec![slice(Byte), slice(Byte), slice(Byte)],
                outcome(slice(Byte)),
            ),
            ChaCha20Poly1305Open => (
                vec![slice(Byte), slice(Byte), slice(Byte)],
                outcome(slice(Byte)),
            ),
            HmacSha256 => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            HmacVerifySha256 => (vec![slice(Byte), slice(Byte), slice(Byte)], outcome(Bool)),
            HkdfSha256 => (
                vec![slice(Byte), slice(Byte), slice(Byte), Int],
                outcome(slice(Byte)),
            ),
            HmacSha384 => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            HmacVerifySha384 => (vec![slice(Byte), slice(Byte), slice(Byte)], outcome(Bool)),
            HkdfSha384 => (
                vec![slice(Byte), slice(Byte), slice(Byte), Int],
                outcome(slice(Byte)),
            ),
            HmacSha512 => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            HmacVerifySha512 => (vec![slice(Byte), slice(Byte), slice(Byte)], outcome(Bool)),
            HkdfSha512 => (
                vec![slice(Byte), slice(Byte), slice(Byte), Int],
                outcome(slice(Byte)),
            ),
            Pbkdf2Sha256 => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            Argon2id => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            HashBlake3 => (vec![slice(Byte)], slice(Byte)),
            P256GeneratePrivate => (vec![], outcome(slice(Byte))),
            P256PublicKey => (vec![slice(Byte)], outcome(slice(Byte))),
            P256EcdsaSign => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            P256EcdsaVerify => (vec![slice(Byte), slice(Byte), slice(Byte)], Bool),
            P256Ecdh => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            P256ExportPkcs8Der => (vec![slice(Byte)], outcome(slice(Byte))),
            P256ImportPkcs8Der => (vec![slice(Byte)], outcome(slice(Byte))),
            P256ExportPkcs8Pem => (vec![slice(Byte)], outcome(String)),
            P256ImportPkcs8Pem => (vec![String], outcome(slice(Byte))),
            P384GeneratePrivate => (vec![], outcome(slice(Byte))),
            P384PublicKey => (vec![slice(Byte)], outcome(slice(Byte))),
            P384EcdsaSign => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            P384EcdsaVerify => (vec![slice(Byte), slice(Byte), slice(Byte)], Bool),
            P384Ecdh => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            P384ExportPkcs8Der => (vec![slice(Byte)], outcome(slice(Byte))),
            P384ImportPkcs8Der => (vec![slice(Byte)], outcome(slice(Byte))),
            P384ExportPkcs8Pem => (vec![slice(Byte)], outcome(String)),
            P384ImportPkcs8Pem => (vec![String], outcome(slice(Byte))),
            Secp256k1Ecdh => (vec![slice(Byte), slice(Byte)], outcome(slice(Byte))),
            JoseSignHs256 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyHs256 => (vec![slice(Byte), String], outcome(String)),
            JoseEncryptDirA256Gcm => (vec![slice(Byte), slice(Byte)], outcome(String)),
            JoseDecryptDirA256Gcm => (vec![slice(Byte), String], outcome(slice(Byte))),
            P256ExportSpkiDer => (vec![slice(Byte)], outcome(slice(Byte))),
            P256ImportSpkiDer => (vec![slice(Byte)], outcome(slice(Byte))),
            P256ExportSpkiPem => (vec![slice(Byte)], outcome(String)),
            P256ImportSpkiPem => (vec![String], outcome(slice(Byte))),
            P384ExportSpkiDer => (vec![slice(Byte)], outcome(slice(Byte))),
            P384ImportSpkiDer => (vec![slice(Byte)], outcome(slice(Byte))),
            P384ExportSpkiPem => (vec![slice(Byte)], outcome(String)),
            P384ImportSpkiPem => (vec![String], outcome(slice(Byte))),
            Secp256k1ExportPkcs8Der => (vec![slice(Byte)], outcome(slice(Byte))),
            Secp256k1ImportPkcs8Der => (vec![slice(Byte)], outcome(slice(Byte))),
            Secp256k1ExportPkcs8Pem => (vec![slice(Byte)], outcome(String)),
            Secp256k1ImportPkcs8Pem => (vec![String], outcome(slice(Byte))),
            Secp256k1ExportSpkiDer => (vec![slice(Byte)], outcome(slice(Byte))),
            Secp256k1ImportSpkiDer => (vec![slice(Byte)], outcome(slice(Byte))),
            Secp256k1ExportSpkiPem => (vec![slice(Byte)], outcome(String)),
            Secp256k1ImportSpkiPem => (vec![String], outcome(slice(Byte))),
            Ed25519ExportPkcs8Der => (vec![slice(Byte)], outcome(slice(Byte))),
            X25519ExportPkcs8Der => (vec![slice(Byte)], outcome(slice(Byte))),
            Ed25519ImportPkcs8Der => (vec![slice(Byte)], outcome(slice(Byte))),
            X25519ImportPkcs8Der => (vec![slice(Byte)], outcome(slice(Byte))),
            Ed25519ExportPkcs8Pem => (vec![slice(Byte)], outcome(String)),
            X25519ExportPkcs8Pem => (vec![slice(Byte)], outcome(String)),
            Ed25519ImportPkcs8Pem => (vec![String], outcome(slice(Byte))),
            X25519ImportPkcs8Pem => (vec![String], outcome(slice(Byte))),
            Ed25519ExportSpkiDer => (vec![slice(Byte)], outcome(slice(Byte))),
            X25519ExportSpkiDer => (vec![slice(Byte)], outcome(slice(Byte))),
            Ed25519ImportSpkiDer => (vec![slice(Byte)], outcome(slice(Byte))),
            X25519ImportSpkiDer => (vec![slice(Byte)], outcome(slice(Byte))),
            Ed25519ExportSpkiPem => (vec![slice(Byte)], outcome(String)),
            X25519ExportSpkiPem => (vec![slice(Byte)], outcome(String)),
            Ed25519ImportSpkiPem => (vec![String], outcome(slice(Byte))),
            X25519ImportSpkiPem => (vec![String], outcome(slice(Byte))),
            JoseSignHs384 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyHs384 => (vec![slice(Byte), String], outcome(String)),
            JoseSignHs512 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyHs512 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyHs256Claims => (
                vec![slice(Byte), String, String, String, Int],
                outcome(String),
            ),
            JoseVerifyHs384Claims => (
                vec![slice(Byte), String, String, String, Int],
                outcome(String),
            ),
            JoseVerifyHs512Claims => (
                vec![slice(Byte), String, String, String, Int],
                outcome(String),
            ),
            JoseSignEs256 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyEs256 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyEs256Claims => (
                vec![slice(Byte), String, String, String, Int],
                outcome(String),
            ),
            JoseSignEs384 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyEs384 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyEs384Claims => (
                vec![slice(Byte), String, String, String, Int],
                outcome(String),
            ),
            JoseSignEd25519 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyEd25519 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyEd25519Claims => (
                vec![slice(Byte), String, String, String, Int],
                outcome(String),
            ),
            JoseSignPs256 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyPs256 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyPs256Claims => (
                vec![slice(Byte), String, String, String, Int],
                outcome(String),
            ),
            JoseSignPs384 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyPs384 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyPs384Claims => (
                vec![slice(Byte), String, String, String, Int],
                outcome(String),
            ),
            JoseSignPs512 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyPs512 => (vec![slice(Byte), String], outcome(String)),
            JoseVerifyPs512Claims => (
                vec![slice(Byte), String, String, String, Int],
                outcome(String),
            ),
            JoseEncryptRsaOaep256A256Gcm => (vec![slice(Byte), slice(Byte)], outcome(String)),
            JoseDecryptRsaOaep256A256Gcm => (vec![slice(Byte), String], outcome(slice(Byte))),
            SecureZeroize => (vec![slice(Byte)], Bool),
            ConstantTimeEqual => (vec![slice(Byte), slice(Byte)], Bool),
            ZipEncode | TarEncode => (vec![archive_map()], outcome(slice(Byte))),
            ZipDecode | TarDecode => (vec![slice(Byte), Int], outcome(archive_map())),
        };
        Signature {
            args,
            result: Some(result),
        }
    }
}

fn float_slice(values: Vec<f64>) -> Result<Value> {
    Value::make(
        slice(Type::Float64),
        values
            .into_iter()
            .map(Value::float)
            .collect::<Result<Vec<_>>>()?,
    )
}

fn string_slice(values: Vec<String>) -> Result<Value> {
    Value::make(
        slice(Type::String),
        values
            .iter()
            .map(|s| checked_text(s))
            .collect::<Result<Vec<_>>>()?,
    )
}

/// Borrows the contents of a validated guest string.
fn text(v: &Value) -> Result<&str> {
    if let Value::String(s) = v {
        Ok(s)
    } else {
        Err("expected string".into())
    }
}

/// Extracts the signed integer from `v` (`&Value`). Returns `Result<i64>`; rejects
/// non-integer values.
fn integer(v: &Value) -> Result<i64> {
    if let Value::Int(n) = v {
        Ok(*n)
    } else {
        Err("expected int".into())
    }
}

/// Borrows the elements of sequence `v` (`&Value`). Returns `Result<&[Value]>`; other value
/// variants are rejected.
fn sequence(v: &Value) -> Result<&[Value]> {
    if let Value::Sequence(_, a) = v {
        Ok(a)
    } else {
        Err("expected slice".into())
    }
}

/// Copies byte elements from `v` (`&Value`) into `Result<Vec<u8>>`. Rejects non-sequences
/// and elements that are not bytes.
fn byte_values(v: &Value) -> Result<Vec<u8>> {
    sequence(v)?
        .iter()
        .map(|x| {
            if let Value::Byte(n) = x {
                Ok(*n)
            } else {
                Err("expected byte".into())
            }
        })
        .collect()
}

// The guest Value model is not a secret store; only adapter-owned copies can be wiped.
fn secret_bytes(v: &Value) -> Result<zeroize::Zeroizing<Vec<u8>>> {
    byte_values(v).map(zeroize::Zeroizing::new)
}

fn secret_message(v: &Value) -> Result<zeroize::Zeroizing<Vec<u8>>> {
    byte_values(v).map(zeroize::Zeroizing::new)
}

// Never overwrite shared immutable values: an alias must not observe mutation.
// A false result means the consumed reference was shared and was not erased.
fn wipe_owned_bytes(value: &mut Value) -> Result<bool> {
    use zeroize::Zeroize;
    let Value::Sequence(_, items) = value else {
        return Err("expected byte slice".into());
    };
    let Some(items) = Arc::get_mut(items) else {
        return Ok(false);
    };
    for item in items {
        let Value::Byte(byte) = item else {
            return Err("expected byte".into());
        };
        byte.zeroize();
    }
    Ok(true)
}

#[cfg(all(
    not(any(feature = "without-byte", feature = "without-slice")),
    feature = "backend-pqc"
))]
fn secret_pair((public, private): pqc::SecretPair) -> Result<Value> {
    let ty = slice(slice(Type::Byte));
    Value::make(ty, vec![bytes(&public)?, bytes(&private)?])
}

/// Constructs a guest byte slice from `v` (`&[u8]`). Returns `Result<Value>`; rejects
/// excessive collection length and invalid aggregate construction.
fn bytes(v: &[u8]) -> Result<Value> {
    // A byte in a collection counts as much as any other value.
    limits::admit(v.len(), 64)?;
    let mut items = limits::room(v.len())?;
    items.extend(v.iter().copied().map(Value::Byte));
    Value::make(slice(Type::Byte), items)
}

/// Constructs a guest string from `s` (`&str`). Returns `Result<Value>`, propagating guest
/// text validation errors.
fn checked_text(s: &str) -> Result<Value> {
    Value::text(s)
}

/// Appends `s` (`&str`) to `out` (`&mut String`) only if the resulting byte length fits the
/// text limit. Returns `Result<()>`; on a size error, the buffer is unchanged.
fn append(out: &mut String, s: &str) -> Result<()> {
    limits::admit(out.len().saturating_add(s.len()), 1)?;
    out.push_str(s);
    Ok(())
}

/// Converts operation outcome `v` (`Result<Value>`) into a guest value/error tuple of value
/// type `t` (`Type`). Returns `Result<Value>`; a failed operation becomes a zero value plus
/// an error message, while tuple construction failures propagate.
fn result(t: Type, v: Result<Value>) -> Result<Value> {
    result_with_storage_budget(t, v, &mut { usize::MAX })
}

fn result_with_storage_budget(t: Type, v: Result<Value>, remaining: &mut usize) -> Result<Value> {
    let (value, err) = match v {
        Ok(v) => (v, Value::Error(None)),
        Err(e) => (
            Value::try_zero_with_storage_budget(t.clone(), remaining)?,
            Value::Error(Some(e.into())),
        ),
    };
    Value::make(outcome(t), vec![value, err])
}

/// Tests whether year `y` (`i64`) satisfies the Gregorian leap-year divisibility rule.
/// Returns `bool`.
fn leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

// Keep the catalogue available to the decoder and verifier even in reduced builds.
// A shared dispatch implementation must not expose a contract excluded by the build.
// The exclusion list is only empty in builds without `without-*` features.
#[allow(clippy::const_is_empty)]
fn require_build_signature(signature: &Signature) -> Result<()> {
    if !features::BUILD_DISABLED_CAPABILITIES.is_empty() {
        let disabled: Vec<String> = features::BUILD_DISABLED_CAPABILITIES
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
        for ty in signature.args.iter().chain(signature.result.iter()) {
            features::require_resolved_profile_type(&disabled, ty)
                .map_err(|error| error.replacen("compiler profile", "VM profile", 1))?;
        }
    }
    Ok(())
}

/// Whether the fixed standard function has an executable implementation in this build.
pub fn available_in_build(id: Id) -> bool {
    if let Some(op) = crate::fs_contract::FsOp::from_id(id) {
        return !cfg!(feature = "without-fs") && require_build_signature(&op.signature()).is_ok();
    }
    lookup(id).is_some_and(|op| {
        require_build_signature(&op.signature()).is_ok() && op.backend_available()
    })
}

impl Builtin {
    fn backend_available(self) -> bool {
        match self {
            FileSystem(_) => !cfg!(feature = "without-fs"),
            Network(op) => op.build_enabled(),
            Process(op) => op.build_enabled(),
            #[cfg(not(feature = "backend-bigint"))]
            BigAbs | BigAdd | BigCompare | BigDiv | BigMod | BigMul | BigNegate | BigNormalize
            | BigPow | BigSub => false,
            #[cfg(not(feature = "backend-regex"))]
            RegexCapture | RegexFind | RegexFindAll | RegexMatch | RegexReplace
            | RegexReplaceAll | RegexSplit | RegexValidate => false,
            #[cfg(not(feature = "backend-compression"))]
            DeflateCompress | DeflateDecompress | GzipCompress | GzipDecompress | TarDecode
            | TarDecodeTree | TarEncode | TarEncodeTree | ZipDecode | ZipDecodeTree | ZipEncode
            | ZipEncodeCompressed | ZipEncodeTree | ZstdCompress | ZstdDecompress => false,
            #[cfg(not(feature = "backend-hash"))]
            HashSha3_224 | HashSha3_256 | HashSha3_384 | HashSha3_512 | HashShake128
            | HashShake256 => false,
            #[cfg(not(feature = "backend-blake2"))]
            HashBlake2b512 | HashBlake2s256 => false,
            #[cfg(not(feature = "backend-ripemd"))]
            HashRipemd160 => false,
            #[cfg(not(feature = "backend-blake3"))]
            HashBlake3 => false,
            #[cfg(not(feature = "backend-subtle"))]
            ConstantTimeEqual => false,
            #[cfg(not(feature = "backend-bitcoin"))]
            BitcoinAddressKind
            | BitcoinP2pkh
            | BitcoinP2sh
            | BitcoinParsePath
            | BitcoinValidateAddress
            | BitcoinWalletPath
            | BitcoinWifDecode
            | BitcoinWifEncode
            | BitcoinWitness => false,
            #[cfg(not(feature = "backend-wallet"))]
            BitcoinAddressFromPublic
            | BitcoinAddressFromScript
            | BitcoinConvertExtended
            | BitcoinDeriveChildPrivate
            | BitcoinDerivePrivate
            | BitcoinDerivePublic
            | BitcoinEcdsaSign
            | BitcoinEcdsaVerify
            | BitcoinExtendedPublic
            | BitcoinExtendedScalar
            | BitcoinGeneratePrivate
            | BitcoinMnemonicFromEntropy
            | BitcoinMnemonicGenerate
            | BitcoinMnemonicSeed
            | BitcoinMnemonicValid
            | BitcoinNeuter
            | BitcoinPublicKey
            | BitcoinSchnorrPublicKey
            | BitcoinSchnorrSign
            | BitcoinSchnorrVerify
            | BitcoinTaprootOutput
            | BitcoinTaprootPrivate => false,
            #[cfg(not(feature = "backend-ed25519"))]
            Ed25519ExportPkcs8Der
            | Ed25519ExportPkcs8Pem
            | Ed25519ExportSpkiDer
            | Ed25519ExportSpkiPem
            | Ed25519GeneratePrivate
            | Ed25519ImportPkcs8Der
            | Ed25519ImportPkcs8Pem
            | Ed25519ImportSpkiDer
            | Ed25519ImportSpkiPem
            | Ed25519PublicKey
            | Ed25519Sign
            | Ed25519Verify => false,
            #[cfg(not(feature = "backend-pqc"))]
            HybridClient | HybridFinish | HybridServer | MlDsaKeyGen | MlDsaSign | MlDsaVerify
            | MlKemDecapsulate | MlKemEncapsulate | MlKemKeyGen | SlhDsaKeyGen | SlhDsaSign
            | SlhDsaVerify | X25519PublicKey | X25519SharedSecret => false,
            #[cfg(not(feature = "backend-symmetric"))]
            Aes128GcmOpen | Aes128GcmSeal | Aes256GcmOpen | Aes256GcmSeal
            | ChaCha20Poly1305Open | ChaCha20Poly1305Seal => false,
            #[cfg(not(feature = "backend-kdf"))]
            Argon2id | HkdfSha256 | HkdfSha384 | HkdfSha512 | HmacSha256 | HmacSha384
            | HmacSha512 | HmacVerifySha256 | HmacVerifySha384 | HmacVerifySha512
            | Pbkdf2Sha256 => false,
            #[cfg(not(feature = "backend-ecc"))]
            P256Ecdh
            | P256EcdsaSign
            | P256EcdsaVerify
            | P256ExportPkcs8Der
            | P256ExportPkcs8Pem
            | P256ExportSpkiDer
            | P256ExportSpkiPem
            | P256GeneratePrivate
            | P256ImportPkcs8Der
            | P256ImportPkcs8Pem
            | P256ImportSpkiDer
            | P256ImportSpkiPem
            | P256PublicKey
            | P384Ecdh
            | P384EcdsaSign
            | P384EcdsaVerify
            | P384ExportPkcs8Der
            | P384ExportPkcs8Pem
            | P384ExportSpkiDer
            | P384ExportSpkiPem
            | P384GeneratePrivate
            | P384ImportPkcs8Der
            | P384ImportPkcs8Pem
            | P384ImportSpkiDer
            | P384ImportSpkiPem
            | P384PublicKey
            | Secp256k1Ecdh
            | Secp256k1ExportPkcs8Der
            | Secp256k1ExportPkcs8Pem
            | Secp256k1ExportSpkiDer
            | Secp256k1ExportSpkiPem
            | Secp256k1ImportPkcs8Der
            | Secp256k1ImportPkcs8Pem
            | Secp256k1ImportSpkiDer
            | Secp256k1ImportSpkiPem => false,
            #[cfg(not(feature = "backend-jose"))]
            JoseDecryptDirA256Gcm
            | JoseDecryptRsaOaep256A256Gcm
            | JoseEncryptDirA256Gcm
            | JoseEncryptRsaOaep256A256Gcm
            | JoseSignEd25519
            | JoseSignEs256
            | JoseSignEs384
            | JoseSignHs256
            | JoseSignHs384
            | JoseSignHs512
            | JoseSignPs256
            | JoseSignPs384
            | JoseSignPs512
            | JoseVerifyEd25519
            | JoseVerifyEd25519Claims
            | JoseVerifyEs256
            | JoseVerifyEs256Claims
            | JoseVerifyEs384
            | JoseVerifyEs384Claims
            | JoseVerifyHs256
            | JoseVerifyHs256Claims
            | JoseVerifyHs384
            | JoseVerifyHs384Claims
            | JoseVerifyHs512
            | JoseVerifyHs512Claims
            | JoseVerifyPs256
            | JoseVerifyPs256Claims
            | JoseVerifyPs384
            | JoseVerifyPs384Claims
            | JoseVerifyPs512
            | JoseVerifyPs512Claims => false,
            #[cfg(not(feature = "backend-x25519"))]
            X25519ExportPkcs8Der | X25519ExportPkcs8Pem | X25519ExportSpkiDer
            | X25519ExportSpkiPem | X25519ImportPkcs8Der | X25519ImportPkcs8Pem
            | X25519ImportSpkiDer | X25519ImportSpkiPem => false,
            #[cfg(not(feature = "backend-documents"))]
            TomlEncode | TomlFromJson | TomlParse | TomlToJson | TomlValidate | YamlEncode
            | YamlParse | YamlParseAll | YamlValidate => false,
            #[cfg(not(feature = "backend-xml"))]
            XmlEncode | XmlEscape | XmlFormat | XmlMinify | XmlParse | XmlSelect | XmlUnescape
            | XmlValidate => false,
            #[cfg(not(feature = "backend-markdown"))]
            MarkdownEscape | MarkdownHeadings | MarkdownHtml | MarkdownImages | MarkdownLinks
            | MarkdownParse | MarkdownPlain => false,
            #[cfg(not(feature = "backend-url"))]
            UrlBuild | UrlBuildQuery | UrlDecodeComponent | UrlEncodeComponent | UrlGetFragment
            | UrlGetHost | UrlGetOrigin | UrlGetPath | UrlGetPort | UrlGetScheme | UrlNormalize
            | UrlParse | UrlParseQuery | UrlResolve => false,
            #[cfg(not(feature = "backend-uuid"))]
            UuidCompare | UuidTimestamp | UuidV4 | UuidV5 | UuidV7 | UuidVariant | UuidVersion => {
                false
            }
            #[cfg(not(feature = "backend-unicode"))]
            UnicodeCaseFold | UnicodeGraphemeCount | UnicodeGraphemes | UnicodeIsAlphabetic
            | UnicodeIsControl | UnicodeIsNumeric | UnicodeIsWhitespace | UnicodeNFC
            | UnicodeNFD | UnicodeNFKC | UnicodeNFKD => false,
            _ => true,
        }
    }
}

/// Executes a builtin with default privacy state, without arguments or environment.
pub fn execute(id: Id, stack: &mut Vec<Value>) -> Result<()> {
    execute_in_vm(
        id,
        stack,
        privacy::PrivacyState::default(),
        &mut crate::launch::Launch::new()?,
    )
}

/// Validates arguments and results without charging native execution costs.
pub(crate) fn execute_in_vm(
    id: Id,
    stack: &mut Vec<Value>,
    state: privacy::PrivacyState,
    launch: &mut crate::launch::Launch,
) -> Result<()> {
    let op = lookup(id).ok_or("unknown standard function ID")?;
    let sig = op.signature();
    require_build_signature(&sig)?;
    if !op.backend_available() {
        return Err("standard function disabled by build profile".into());
    }
    let base = stack
        .len()
        .checked_sub(sig.args.len())
        .ok_or("standard argument stack underflow")?;
    let args = &stack[base..];
    contracts::check_args(&sig.args, args)?;
    let v = match op {
        #[cfg(all(
            not(feature = "without-bool"),
            not(feature = "without-byte"),
            not(feature = "without-slice")
        ))]
        SecureZeroize => Value::Bool(wipe_owned_bytes(&mut stack[base])?),
        #[cfg(not(feature = "without-bool"))]
        PrivacyProvider => Value::Bool(state.provider),
        #[cfg(not(feature = "without-int"))]
        PrivacyFocused => Value::Int(state.focused as i64),
        #[cfg(not(feature = "without-int"))]
        PrivacyVisible => Value::Int(state.visible as i64),
        #[cfg(not(feature = "without-int"))]
        PrivacyLocked => Value::Int(state.screen_locked as i64),
        Dynamic(_) => return Err("loading libraries requires VM context".into()),
        Launch(op) => match (launch.run(op, args)?, &sig.result) {
            (Ok(v), Some(Type::Tuple(types))) => result(types[0].clone(), Ok(v))?,
            (Err(e), Some(Type::Tuple(types))) => result(types[0].clone(), Err(e))?,
            (Err(e), Some(Type::Error)) => Value::Error(Some(e.into())),
            (outcome, _) => outcome?,
        },
        _ => op.run(args)?,
    };
    v.validate()?;
    if Some(v.ty()) != sig.result {
        return Err("standard result type mismatch".into());
    }
    // Commit the operand-stack update only after the result has passed validation.
    stack.truncate(base);
    stack.push(v);
    Ok(())
}
impl Builtin {
    fn binary_format(self) -> Result<(usize, bool)> {
        match self {
            ReadU16LE | WriteU16LE => Ok((2, true)),
            ReadU16BE | WriteU16BE => Ok((2, false)),
            ReadU32LE | WriteU32LE => Ok((4, true)),
            ReadU32BE | WriteU32BE => Ok((4, false)),
            ReadI64LE | WriteI64LE => Ok((8, true)),
            ReadI64BE | WriteI64BE => Ok((8, false)),
            _ => Err("invalid binary operation".into()),
        }
    }

    /// Dispatches this builtin over prevalidated arguments `a` (`&[Value]`). Returns
    /// `Result<Value>`; propagates type, arithmetic, size and conversion errors, encoding
    /// recoverable failures in guest tuples where declared. Privacy operations require the
    /// separate VM-context path. May panic on missing arguments because the caller must
    /// check arity first.
    fn run(self, a: &[Value]) -> Result<Value> {
        let s = |i: usize| text(&a[i]);
        let n = |i: usize| integer(&a[i]);
        let ints =
            |i: usize| -> Result<Vec<i64>> { sequence(&a[i])?.iter().map(integer).collect() };
        let floats = |i: usize| -> Result<Vec<f64>> {
            if sequence(&a[i])?.len() > 4 {
                return Err("vector dimension limit".into());
            }
            sequence(&a[i])?.iter().map(extra::float).collect()
        };
        match self {
            FileSystem(_) => Err("filesystem requires a VM provider".into()),
            Network(_) => Err("network requires a VM provider".into()),
            Process(_) => Err("processes require a VM provider".into()),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-unicode"
            ))]
            UnicodeCaseFold => result(
                Type::String,
                unicode_ops::case_fold(s(0)?).and_then(|v| checked_text(&v)),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            TimeAddDays => result(Type::Int, time_ops::add_days(n(0)?, n(1)?).map(Value::Int)),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            TimeDayOfYear => result(Type::Int, time_ops::day_of_year(n(0)?).map(Value::Int)),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ReadI8 => result(
                Type::Int,
                (|| binary_codec::read_signed(&byte_values(&a[0])?, 1, true).map(Value::Int))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            WriteI8 => result(
                slice(Type::Byte),
                (|| binary_codec::write_signed(n(0)?, 1, true).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ReadI16LE => result(
                Type::Int,
                (|| binary_codec::read_signed(&byte_values(&a[0])?, 2, true).map(Value::Int))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            WriteI16LE => result(
                slice(Type::Byte),
                (|| binary_codec::write_signed(n(0)?, 2, true).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ReadI16BE => result(
                Type::Int,
                (|| binary_codec::read_signed(&byte_values(&a[0])?, 2, false).map(Value::Int))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            WriteI16BE => result(
                slice(Type::Byte),
                (|| binary_codec::write_signed(n(0)?, 2, false).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ReadI32LE => result(
                Type::Int,
                (|| binary_codec::read_signed(&byte_values(&a[0])?, 4, true).map(Value::Int))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            WriteI32LE => result(
                slice(Type::Byte),
                (|| binary_codec::write_signed(n(0)?, 4, true).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ReadI32BE => result(
                Type::Int,
                (|| binary_codec::read_signed(&byte_values(&a[0])?, 4, false).map(Value::Int))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            WriteI32BE => result(
                slice(Type::Byte),
                (|| binary_codec::write_signed(n(0)?, 4, false).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ReadF32LE => result(
                Type::Float64,
                (|| binary_codec::read_float(&byte_values(&a[0])?, 4, true).and_then(Value::float))(
                ),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            WriteF32LE => result(
                slice(Type::Byte),
                (|| {
                    binary_codec::write_float(extra::float(&a[0])?, 4, true).and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ReadF32BE => result(
                Type::Float64,
                (|| {
                    binary_codec::read_float(&byte_values(&a[0])?, 4, false).and_then(Value::float)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            WriteF32BE => result(
                slice(Type::Byte),
                (|| {
                    binary_codec::write_float(extra::float(&a[0])?, 4, false)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ReadF64LE => result(
                Type::Float64,
                (|| binary_codec::read_float(&byte_values(&a[0])?, 8, true).and_then(Value::float))(
                ),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            WriteF64LE => result(
                slice(Type::Byte),
                (|| {
                    binary_codec::write_float(extra::float(&a[0])?, 8, true).and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ReadF64BE => result(
                Type::Float64,
                (|| {
                    binary_codec::read_float(&byte_values(&a[0])?, 8, false).and_then(Value::float)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            WriteF64BE => result(
                slice(Type::Byte),
                (|| {
                    binary_codec::write_float(extra::float(&a[0])?, 8, false)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ReadU8 => result(
                Type::Int,
                (|| {
                    if sequence(&a[0])?.len() != 1 {
                        Err("invalid binary width".into())
                    } else {
                        Ok(Value::Int(i64::from(byte_values(&a[0])?[0])))
                    }
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            WriteU8 => result(
                slice(Type::Byte),
                (|| bytes(&[u8::try_from(n(0)?).map_err(|_| "binary integer out of range")?]))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            ReadU64LE => result(
                Type::String,
                (|| {
                    let raw: [u8; 8] = byte_values(&a[0])?
                        .try_into()
                        .map_err(|_| "invalid binary width")?;
                    checked_text(&u64::from_le_bytes(raw).to_string())
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            WriteU64LE => result(
                slice(Type::Byte),
                (|| {
                    let raw = s(0)?;
                    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
                        return Err("invalid unsigned integer".into());
                    }
                    let v: u64 = raw.parse().map_err(|_| "unsigned integer range")?;
                    bytes(&v.to_le_bytes())
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            ReadU64BE => result(
                Type::String,
                (|| {
                    let raw: [u8; 8] = byte_values(&a[0])?
                        .try_into()
                        .map_err(|_| "invalid binary width")?;
                    checked_text(&u64::from_be_bytes(raw).to_string())
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            WriteU64BE => result(
                slice(Type::Byte),
                (|| {
                    let raw = s(0)?;
                    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
                        return Err("invalid unsigned integer".into());
                    }
                    let v: u64 = raw.parse().map_err(|_| "unsigned integer range")?;
                    bytes(&v.to_be_bytes())
                })(),
            ),
            #[cfg(not(feature = "without-int"))]
            BitAnd => Ok(Value::Int(n(0)? & n(1)?)),
            #[cfg(not(feature = "without-int"))]
            BitOr => Ok(Value::Int(n(0)? | n(1)?)),
            #[cfg(not(feature = "without-int"))]
            BitXor => Ok(Value::Int(n(0)? ^ n(1)?)),
            #[cfg(not(feature = "without-int"))]
            BitNot => Ok(Value::Int(!n(0)?)),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            ShiftLeft => result(
                Type::Int,
                (|| {
                    let shift = u32::try_from(n(1)?).map_err(|_| "invalid bit shift")?;
                    if shift >= 64 {
                        return Err("invalid bit shift".into());
                    }
                    Ok(Value::Int(n(0)?.wrapping_shl(shift)))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            ShiftRight => result(
                Type::Int,
                (|| {
                    let shift = u32::try_from(n(1)?).map_err(|_| "invalid bit shift")?;
                    if shift >= 64 {
                        return Err("invalid bit shift".into());
                    }
                    Ok(Value::Int(n(0)? >> shift))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            ShiftRightLogical => result(
                Type::Int,
                (|| {
                    let shift = u32::try_from(n(1)?).map_err(|_| "invalid bit shift")?;
                    if shift >= 64 {
                        return Err("invalid bit shift".into());
                    }
                    Ok(Value::Int(((n(0)? as u64) >> shift) as i64))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            CborEncodeTyped => result(
                slice(Type::Byte),
                (|| {
                    data_formats::encode_typed(s(0)?, data_formats::Format::Cbor)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            CborDecodeTyped => result(
                Type::String,
                (|| {
                    data_formats::decode_typed(&byte_values(&a[0])?, data_formats::Format::Cbor)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            MpEncodeTyped => result(
                slice(Type::Byte),
                (|| {
                    data_formats::encode_typed(s(0)?, data_formats::Format::MessagePack)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            MpDecodeTyped => result(
                Type::String,
                (|| {
                    data_formats::decode_typed(
                        &byte_values(&a[0])?,
                        data_formats::Format::MessagePack,
                    )
                    .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            CborEncodeBytes => result(
                slice(Type::Byte),
                (|| {
                    data_formats::encode_bytes(&byte_values(&a[0])?, data_formats::Format::Cbor)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            CborDecodeBytes => result(
                slice(Type::Byte),
                (|| {
                    data_formats::decode_bytes(&byte_values(&a[0])?, data_formats::Format::Cbor)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            MpEncodeBytes => result(
                slice(Type::Byte),
                (|| {
                    data_formats::encode_bytes(
                        &byte_values(&a[0])?,
                        data_formats::Format::MessagePack,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            MpDecodeBytes => result(
                slice(Type::Byte),
                (|| {
                    data_formats::decode_bytes(
                        &byte_values(&a[0])?,
                        data_formats::Format::MessagePack,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            CborEncodeTag => result(
                slice(Type::Byte),
                (|| data_formats::cbor_tag_encode(n(0)?, s(1)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            CborDecodeTag => result(
                slice(Type::String),
                (|| {
                    let (tag, json) = data_formats::cbor_tag_decode(&byte_values(&a[0])?)?;
                    string_slice(vec![tag.to_string(), json])
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            MpEncodeExtension => result(
                slice(Type::Byte),
                (|| {
                    data_formats::mp_ext_encode(n(0)?, &byte_values(&a[1])?).and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            MpDecodeExtension => result(
                slice(slice(Type::Byte)),
                (|| {
                    let (kind, raw) = data_formats::mp_ext_decode(&byte_values(&a[0])?)?;
                    Value::make(
                        slice(slice(Type::Byte)),
                        vec![bytes(&[kind as u8])?, bytes(&raw)?],
                    )
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            MpEncodeTimestamp => result(
                slice(Type::Byte),
                (|| data_formats::mp_timestamp_encode(n(0)?, n(1)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            MpDecodeTimestamp => result(
                slice(Type::Int),
                (|| {
                    data_formats::mp_timestamp_decode(&byte_values(&a[0])?).and_then(|v| {
                        Value::make(slice(Type::Int), v.into_iter().map(Value::Int).collect())
                    })
                })(),
            ),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            IniValidate => Ok(Value::Bool(text_formats::ini_decode(s(0)?).is_ok())),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            IniNormalize => result(
                Type::String,
                (|| text_formats::ini_normalize(s(0)?).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            IniGet => result(
                Type::String,
                (|| text_formats::ini_get(s(0)?, s(1)?, s(2)?).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            ZstdCompress => result(
                slice(Type::Byte),
                (|| compression::zstd_compress(&byte_values(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            ZstdDecompress => result(
                slice(Type::Byte),
                (|| {
                    compression::zstd_decompress(&byte_values(&a[0])?, n(1)?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-map"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            ZipEncodeCompressed => result(slice(Type::Byte), {
                archive::from_value(&a[0])
                    .and_then(|files| archive::zip_encode_mode(&files, true))
                    .and_then(|v| bytes(&v))
            }),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-map"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            ZipEncodeTree => result(slice(Type::Byte), {
                archive::from_value_mode(&a[0], true)
                    .and_then(|files| archive::zip_encode_mode(&files, true))
                    .and_then(|v| bytes(&v))
            }),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-map"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            TarEncodeTree => result(slice(Type::Byte), {
                archive::from_value_mode(&a[0], true)
                    .and_then(|files| archive::tar_encode(&files))
                    .and_then(|v| bytes(&v))
            }),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-map"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            ZipDecodeTree => result(
                archive_map(),
                (|| {
                    archive::zip_decode_mode(&byte_values(&a[0])?, n(1)?, true)
                        .and_then(archive::to_value)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-map"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            TarDecodeTree => result(
                archive_map(),
                (|| {
                    archive::tar_decode_mode(&byte_values(&a[0])?, n(1)?, true)
                        .and_then(archive::to_value)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            BinarySearchInt => result(
                Type::Int,
                (|| {
                    let values = sequence(&a[0])?
                        .iter()
                        .map(integer)
                        .collect::<Result<Vec<_>>>()?;
                    let target = n(1)?;
                    if values.windows(2).any(|p| p[0] > p[1]) {
                        return Err("unsorted search input".into());
                    }
                    let i = values.partition_point(|v| *v < target);
                    Ok(Value::Int(if values.get(i) == Some(&target) {
                        i as i64
                    } else {
                        -1
                    }))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            BinarySearchString => result(
                Type::Int,
                (|| {
                    let values = sequence(&a[0])?
                        .iter()
                        .map(text)
                        .collect::<Result<Vec<_>>>()?;
                    let target = s(1)?;
                    if values.windows(2).any(|p| p[0] > p[1]) {
                        return Err("unsorted search input".into());
                    }
                    let i = values.partition_point(|v| *v < target);
                    Ok(Value::Int(if values.get(i) == Some(&target) {
                        i as i64
                    } else {
                        -1
                    }))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-unicode"
            ))]
            UnicodeNFC => result(
                Type::String,
                (|| unicode_ops::normalize(s(0)?, 0).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-unicode"
            ))]
            UnicodeNFD => result(
                Type::String,
                (|| unicode_ops::normalize(s(0)?, 1).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-unicode"
            ))]
            UnicodeNFKC => result(
                Type::String,
                (|| unicode_ops::normalize(s(0)?, 2).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-unicode"
            ))]
            UnicodeNFKD => result(
                Type::String,
                (|| unicode_ops::normalize(s(0)?, 3).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-unicode"
            ))]
            UnicodeGraphemes => result(
                slice(Type::String),
                (|| unicode_ops::graphemes(s(0)?).and_then(string_slice))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-unicode"
            ))]
            UnicodeGraphemeCount => result(
                Type::Int,
                (|| unicode_ops::graphemes(s(0)?).map(|v| Value::Int(v.len() as i64)))(),
            ),
            #[cfg(all(
                all(not(feature = "without-bool"), not(feature = "without-string")),
                feature = "backend-unicode"
            ))]
            UnicodeIsAlphabetic => Ok(Value::Bool(unicode_ops::class(s(0)?, 0))),
            #[cfg(all(
                all(not(feature = "without-bool"), not(feature = "without-string")),
                feature = "backend-unicode"
            ))]
            UnicodeIsNumeric => Ok(Value::Bool(unicode_ops::class(s(0)?, 1))),
            #[cfg(all(
                all(not(feature = "without-bool"), not(feature = "without-string")),
                feature = "backend-unicode"
            ))]
            UnicodeIsWhitespace => Ok(Value::Bool(unicode_ops::class(s(0)?, 2))),
            #[cfg(all(
                all(not(feature = "without-bool"), not(feature = "without-string")),
                feature = "backend-unicode"
            ))]
            UnicodeIsControl => Ok(Value::Bool(unicode_ops::class(s(0)?, 3))),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            TimeTimestamp => result(
                Type::Int,
                (|| time_ops::timestamp(n(0)?, n(1)?, n(2)?, n(3)?, n(4)?, n(5)?).map(Value::Int))(
                ),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            TimeParts => result(
                slice(Type::Int),
                (|| {
                    time_ops::parts(n(0)?).and_then(|v| {
                        Value::make(slice(Type::Int), v.into_iter().map(Value::Int).collect())
                    })
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            TimeParseIso8601 => result(Type::Int, (|| time_ops::parse(s(0)?).map(Value::Int))()),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            TimeFormatIso8601 => result(
                Type::String,
                (|| time_ops::format(n(0)?).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            TimeAddSeconds => result(
                Type::Int,
                (|| time_ops::add(n(0)?, n(1)?).map(Value::Int))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            TimeDifference => result(
                Type::Int,
                (|| time_ops::difference(n(0)?, n(1)?).map(Value::Int))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            TimeWeekday => result(Type::Int, (|| time_ops::weekday(n(0)?).map(Value::Int))()),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-xml"
            ))]
            XmlParse => result(
                Type::String,
                (|| (xml_docs::parse(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-xml"
            ))]
            XmlEncode => result(
                Type::String,
                (|| (xml_docs::encode(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(not(feature = "without-bool"), not(feature = "without-string")),
                feature = "backend-xml"
            ))]
            XmlValidate => Ok(Value::Bool(xml_docs::parse(s(0)?).is_ok())),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-xml"
            ))]
            XmlEscape => result(
                Type::String,
                (|| (xml_docs::escape(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-xml"
            ))]
            XmlUnescape => result(
                Type::String,
                (|| (xml_docs::unescape(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-xml"
            ))]
            XmlFormat => result(
                Type::String,
                (|| (xml_docs::format(s(0)?, true)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-xml"
            ))]
            XmlMinify => result(
                Type::String,
                (|| (xml_docs::format(s(0)?, false)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-xml"
            ))]
            XmlSelect => result(
                Type::String,
                (|| (xml_docs::select(s(0)?, s(1)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-documents"
            ))]
            YamlParse => result(
                Type::String,
                (|| (documents::yaml_parse(s(0)?, false)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-documents"
            ))]
            YamlEncode => result(
                Type::String,
                (|| (documents::yaml_encode(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(not(feature = "without-bool"), not(feature = "without-string")),
                feature = "backend-documents"
            ))]
            YamlValidate => Ok(Value::Bool(documents::yaml_parse(s(0)?, false).is_ok())),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-documents"
            ))]
            YamlParseAll => result(
                Type::String,
                (|| (documents::yaml_parse(s(0)?, true)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-documents"
            ))]
            TomlParse => result(
                Type::String,
                (|| (documents::toml_parse(s(0)?, true)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-documents"
            ))]
            TomlEncode => result(
                Type::String,
                (|| (documents::toml_encode(s(0)?, true)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(not(feature = "without-bool"), not(feature = "without-string")),
                feature = "backend-documents"
            ))]
            TomlValidate => Ok(Value::Bool(documents::toml_parse(s(0)?, true).is_ok())),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-documents"
            ))]
            TomlToJson => result(
                Type::String,
                (|| (documents::toml_parse(s(0)?, false)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-documents"
            ))]
            TomlFromJson => result(
                Type::String,
                (|| (documents::toml_encode(s(0)?, false)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-markdown"
            ))]
            MarkdownParse => result(
                Type::String,
                (|| (markdown::parse(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-markdown"
            ))]
            MarkdownHtml => result(
                Type::String,
                (|| (markdown::html(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-markdown"
            ))]
            MarkdownPlain => result(
                Type::String,
                (|| (markdown::plain(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-markdown"
            ))]
            MarkdownEscape => result(
                Type::String,
                (|| (markdown::escape(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-markdown"
            ))]
            MarkdownLinks => result(
                slice(Type::String),
                (|| markdown::extract(s(0)?, 0).and_then(string_slice))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-markdown"
            ))]
            MarkdownHeadings => result(
                slice(Type::String),
                (|| markdown::extract(s(0)?, 1).and_then(string_slice))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-markdown"
            ))]
            MarkdownImages => result(
                slice(Type::String),
                (|| markdown::extract(s(0)?, 2).and_then(string_slice))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatNumber => result(
                Type::String,
                (|| {
                    (formatting::number(extra::float(&a[0])?, n(1)?, s(2)?))
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatDecimal => result(
                Type::String,
                (|| (formatting::decimal(s(0)?, n(1)?, s(2)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatCurrency => result(
                Type::String,
                (|| {
                    (formatting::currency(s(0)?, s(1)?, n(2)?, s(3)?))
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatPercent => result(
                Type::String,
                (|| {
                    (formatting::percent(extra::float(&a[0])?, n(1)?, s(2)?))
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatByteSize => result(
                Type::String,
                (|| (formatting::byte_size(n(0)?, n(1)?, s(2)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatDuration => result(
                Type::String,
                (|| (formatting::duration(n(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatDate => result(
                Type::String,
                (|| (formatting::date(n(0)?, n(1)?, n(2)?, s(3)?)).and_then(|v| checked_text(&v)))(
                ),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatTime => result(
                Type::String,
                (|| (formatting::time(n(0)?, n(1)?, n(2)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatDateTime => result(
                Type::String,
                (|| {
                    (Ok::<std::string::String, std::string::String>(format!(
                        "{} {}",
                        formatting::date(n(0)?, n(1)?, n(2)?, s(6)?)?,
                        formatting::time(n(3)?, n(4)?, n(5)?)?
                    )))
                    .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatScientific => result(
                Type::String,
                (|| {
                    (formatting::scientific(extra::float(&a[0])?, n(1)?, s(2)?))
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatHex => result(
                Type::String,
                (|| {
                    (extra::radix(n(0)?, 16).map(|s| s.to_ascii_uppercase()))
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatBinary => result(
                Type::String,
                (|| (extra::radix(n(0)?, 2)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatOctal => result(
                Type::String,
                (|| (extra::radix(n(0)?, 8)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlParse => result(
                Type::String,
                (|| (url::parse(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlBuild => result(
                Type::String,
                (|| (url::build(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlNormalize => result(
                Type::String,
                (|| (url::normalize(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlResolve => result(
                Type::String,
                (|| (url::resolve(s(0)?, s(1)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlParseQuery => result(
                Type::String,
                (|| (url::parse_query(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlBuildQuery => result(
                Type::String,
                (|| (url::build_query(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlGetScheme => result(
                Type::String,
                (|| (url::field(s(0)?, 0)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlGetHost => result(
                Type::String,
                (|| (url::field(s(0)?, 1)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlGetPort => result(Type::Int, (|| url::port(s(0)?).map(Value::Int))()),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlGetPath => result(
                Type::String,
                (|| (url::field(s(0)?, 2)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlGetFragment => result(
                Type::String,
                (|| (url::field(s(0)?, 3)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlGetOrigin => result(
                Type::String,
                (|| (url::field(s(0)?, 4)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-uuid"
            ))]
            UuidV4 => result(
                Type::String,
                (uuid_ops::v4()).and_then(|v| checked_text(&v)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-uuid"
            ))]
            UuidV5 => result(
                Type::String,
                (|| (uuid_ops::v5(s(0)?, s(1)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-uuid"
            ))]
            UuidV7 => result(
                Type::String,
                (|| (uuid_ops::v7(n(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-uuid"
            ))]
            UuidVersion => result(Type::Int, (|| uuid_ops::version(s(0)?).map(Value::Int))()),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-uuid"
            ))]
            UuidVariant => result(
                Type::String,
                (|| (uuid_ops::variant(s(0)?)).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            UuidNil => result(Type::String, {
                (Ok::<std::string::String, std::string::String>(
                    "00000000-0000-0000-0000-000000000000".to_owned(),
                ))
                .and_then(|v| checked_text(&v))
            }),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            UuidMax => result(Type::String, {
                (Ok::<std::string::String, std::string::String>(
                    "ffffffff-ffff-ffff-ffff-ffffffffffff".to_owned(),
                ))
                .and_then(|v| checked_text(&v))
            }),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            UuidIsNil => Ok(Value::Bool(
                validation::uuid_parse(s(0)?).is_ok_and(|b| b == [0; 16]),
            )),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-uuid"
            ))]
            UuidCompare => result(
                Type::Int,
                (|| uuid_ops::compare(s(0)?, s(1)?).map(Value::Int))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-uuid"
            ))]
            UuidTimestamp => result(Type::Int, (|| uuid_ops::timestamp(s(0)?).map(Value::Int))()),
            Launch(_) => Err("arguments and environment require VM context".into()),
            Dynamic(_) => Err("loading libraries requires VM context".into()),
            #[cfg(any(not(feature = "without-bool"), not(feature = "without-int")))]
            PrivacyProvider | PrivacyFocused | PrivacyVisible | PrivacyLocked => {
                Err("privacy requires VM context".into())
            }
            #[cfg(not(feature = "without-string"))]
            Upper => checked_text(&s(0)?.to_uppercase()),
            #[cfg(not(feature = "without-string"))]
            Lower => checked_text(&s(0)?.to_lowercase()),
            #[cfg(not(feature = "without-string"))]
            Trim => checked_text(s(0)?.trim()),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            Contains => Ok(Value::Bool(s(0)?.contains(s(1)?))),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            StartsWith => Ok(Value::Bool(s(0)?.starts_with(s(1)?))),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            EndsWith => Ok(Value::Bool(s(0)?.ends_with(s(1)?))),
            #[cfg(all(not(feature = "without-int"), not(feature = "without-string")))]
            StringLen => Ok(Value::Int(s(0)?.chars().count() as i64)),
            #[cfg(not(feature = "without-string"))]
            Replace => {
                let source = s(0)?;
                let from = s(1)?;
                let to = s(2)?;
                let mut out = String::new();
                for (i, part) in source.split(from).enumerate() {
                    if i > 0 {
                        append(&mut out, to)?;
                    }
                    append(&mut out, part)?;
                }
                checked_text(&out)
            }
            #[cfg(all(not(feature = "without-slice"), not(feature = "without-string")))]
            Split => {
                let mut items = Vec::new();
                for p in s(0)?.split(s(1)?) {
                    items.push(checked_text(p)?);
                }
                Value::make(slice(Type::String), items)
            }
            #[cfg(all(not(feature = "without-slice"), not(feature = "without-string")))]
            Join => {
                let sep = s(1)?;
                let mut out = String::new();
                for (i, v) in sequence(&a[0])?.iter().enumerate() {
                    if i > 0 {
                        append(&mut out, sep)?;
                    }
                    append(&mut out, text(v)?)?;
                }
                checked_text(&out)
            }
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            StringSlice => result(
                Type::String,
                (|| {
                    let start = usize::try_from(n(1)?).map_err(|_| "slice bounds")?;
                    let end = usize::try_from(n(2)?).map_err(|_| "slice bounds")?;
                    // Use Unicode scalar indices rather than byte offsets to match the
                    // guest string contract.
                    let chars = s(0)?.chars().collect::<Vec<_>>();
                    let part = chars
                        .get(start..end)
                        .ok_or("slice bounds")?
                        .iter()
                        .collect::<String>();
                    checked_text(&part)
                })(),
            ),
            #[cfg(not(feature = "without-int"))]
            Abs => Ok(Value::Int(
                n(0)?.checked_abs().ok_or("arithmetic overflow")?,
            )),
            #[cfg(not(feature = "without-int"))]
            Min => Ok(Value::Int(n(0)?.min(n(1)?))),
            #[cfg(not(feature = "without-int"))]
            Max => Ok(Value::Int(n(0)?.max(n(1)?))),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            Clamp => result(
                Type::Int,
                (|| {
                    let (v, lo, hi) = (n(0)?, n(1)?, n(2)?);
                    if lo > hi {
                        return Err("invalid clamp bounds".into());
                    }
                    Ok(Value::Int(v.clamp(lo, hi)))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            Pow => result(
                Type::Int,
                (|| {
                    let exponent = u32::try_from(n(1)?).map_err(|_| "invalid exponent")?;
                    Ok(Value::Int(
                        n(0)?.checked_pow(exponent).ok_or("arithmetic overflow")?,
                    ))
                })(),
            ),
            #[cfg(not(feature = "without-int"))]
            Gcd => {
                // Unsigned magnitudes avoid overflow when taking the absolute value of
                // the minimum signed integer.
                let (mut x, mut y) = (n(0)?.unsigned_abs(), n(1)?.unsigned_abs());
                while y != 0 {
                    (x, y) = (y, x % y);
                }
                Ok(Value::Int(
                    i64::try_from(x).map_err(|_| "arithmetic overflow")?,
                ))
            }
            #[cfg(all(not(feature = "without-int"), not(feature = "without-string")))]
            IntToString => checked_text(&n(0)?.to_string()),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            ParseInt => result(
                Type::Int,
                s(0)?
                    .parse::<i64>()
                    .map(Value::Int)
                    .map_err(|_| "invalid integer".into()),
            ),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            BoolToString => Ok(a[0].clone().to_text()),
            #[cfg(all(
                not(feature = "without-bool"),
                not(feature = "without-error"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            ParseBool => result(
                Type::Bool,
                s(0)?
                    .parse::<bool>()
                    .map(Value::Bool)
                    .map_err(|_| "invalid boolean".into()),
            ),
            #[cfg(all(not(feature = "without-int"), not(feature = "without-slice")))]
            Sum => {
                let mut sum = 0i64;
                for x in ints(0)? {
                    sum = sum.checked_add(x).ok_or("arithmetic overflow")?;
                }
                Ok(Value::Int(sum))
            }
            #[cfg(all(not(feature = "without-int"), not(feature = "without-slice")))]
            SortInts | ReverseInts => {
                let mut items = ints(0)?;
                if self == SortInts {
                    items.sort_unstable();
                } else {
                    items.reverse();
                }
                Value::make(
                    slice(Type::Int),
                    items.into_iter().map(Value::Int).collect(),
                )
            }
            #[cfg(all(not(feature = "without-slice"), not(feature = "without-string")))]
            SortStrings => {
                let mut items = sequence(&a[0])?
                    .iter()
                    .map(text)
                    .collect::<Result<Vec<_>>>()?;
                items.sort_unstable();
                Value::make(
                    slice(Type::String),
                    items
                        .into_iter()
                        .map(checked_text)
                        .collect::<Result<Vec<_>>>()?,
                )
            }
            #[cfg(all(
                not(feature = "without-bool"),
                not(feature = "without-int"),
                not(feature = "without-slice")
            ))]
            ContainsInt => Ok(Value::Bool(ints(0)?.contains(&n(1)?))),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            HexEncode => result(
                Type::String,
                (|| {
                    const HEX: &[u8; 16] = b"0123456789abcdef";
                    let mut out = String::new();
                    for b in byte_values(&a[0])? {
                        out.push(HEX[(b >> 4) as usize] as char);
                        out.push(HEX[(b & 15) as usize] as char);
                    }
                    checked_text(&out)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            HexDecode => result(
                slice(Type::Byte),
                (|| {
                    let source = s(0)?.as_bytes();
                    if source.len() % 2 != 0 {
                        return Err("invalid hex length".into());
                    }
                    let mut out = Vec::new();
                    for p in source.chunks_exact(2) {
                        let hi = (p[0] as char).to_digit(16).ok_or("invalid hex digit")?;
                        let lo = (p[1] as char).to_digit(16).ok_or("invalid hex digit")?;
                        out.push(((hi << 4) | lo) as u8);
                    }
                    bytes(&out)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Utf8Encode => result(slice(Type::Byte), bytes(s(0)?.as_bytes())),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Utf8Decode => result(
                Type::String,
                (|| {
                    let raw = byte_values(&a[0])?;
                    checked_text(std::str::from_utf8(&raw).map_err(|_| "invalid UTF-8")?)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-int"),
                not(feature = "without-slice")
            ))]
            BytesLen => {
                let b = byte_values(&a[0])?;
                Ok(Value::Int(b.len() as i64))
            }
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Base64Encode => result(
                Type::String,
                extra::b64_encode(&byte_values(&a[0])?).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Base64Decode => result(
                slice(Type::Byte),
                extra::b64_decode(s(0)?).and_then(|b| bytes(&b)),
            ),
            #[cfg(not(feature = "without-float64"))]
            FloatAbs => Value::float(extra::float(&a[0])?.abs()),
            #[cfg(not(feature = "without-float64"))]
            FloatMin => Value::float(extra::float(&a[0])?.min(extra::float(&a[1])?)),
            #[cfg(not(feature = "without-float64"))]
            FloatMax => Value::float(extra::float(&a[0])?.max(extra::float(&a[1])?)),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-tuple")
            ))]
            Sqrt => result(
                Type::Float64,
                (|| {
                    let x = extra::float(&a[0])?;
                    if x < 0.0 {
                        return Err("negative square root".into());
                    }
                    Value::float(x.sqrt())
                })(),
            ),
            #[cfg(not(feature = "without-float64"))]
            Floor => Value::float(extra::float(&a[0])?.floor()),
            #[cfg(not(feature = "without-float64"))]
            Ceil => Value::float(extra::float(&a[0])?.ceil()),
            #[cfg(not(feature = "without-float64"))]
            Round => Value::float(extra::float(&a[0])?.round()),
            #[cfg(not(feature = "without-float64"))]
            Trunc => Value::float(extra::float(&a[0])?.trunc()),
            #[cfg(all(not(feature = "without-float64"), not(feature = "without-string")))]
            FloatToString => checked_text(&extra::float(&a[0])?.to_string()),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            ParseFloat => result(
                Type::Float64,
                s(0)?
                    .parse::<f64>()
                    .map_err(|_| "invalid float64".into())
                    .and_then(Value::float),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            BytesConcat => result(
                slice(Type::Byte),
                (|| {
                    let mut b = byte_values(&a[0])?;
                    let second = byte_values(&a[1])?;
                    b.extend(second);
                    bytes(&b)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-bool"),
                not(feature = "without-byte"),
                not(feature = "without-slice")
            ))]
            BytesEqual => Ok(Value::Bool(a[0] == a[1])),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Repeat => result(
                Type::String,
                (|| {
                    let s = s(0)?;
                    let count = n(1)?;
                    if count < 0 {
                        return Err("invalid repeat count".into());
                    }
                    if s.is_empty() {
                        return checked_text("");
                    }
                    let count = usize::try_from(count).map_err(|_| "out of memory")?;
                    // Check the expanded byte count before allocating the repeated string.
                    limits::admit(s.len(), count)?;
                    let mut text = String::new();
                    text.try_reserve_exact(s.len() * count)
                        .map_err(|_| "out of memory")?;
                    text.extend(std::iter::repeat_n(s, count));
                    checked_text(&text)
                })(),
            ),
            #[cfg(all(not(feature = "without-int"), not(feature = "without-string")))]
            StringIndex => {
                let source = s(0)?;
                Ok(Value::Int(
                    source
                        .find(s(1)?)
                        .map_or(-1, |i| source[..i].chars().count() as i64),
                ))
            }
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatInt => result(
                Type::String,
                extra::radix(n(0)?, n(1)?).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            FormatFloat => result(
                Type::String,
                (|| {
                    let precision = n(1)?;
                    if !(0..=18).contains(&precision) {
                        return Err("invalid float precision".into());
                    }
                    let v = extra::float(&a[0])?;
                    let precision = precision as usize;
                    checked_text(&format!("{v:.precision$}"))
                })(),
            ),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            JsonValid => Ok(Value::Bool(extra::validate_json(s(0)?).is_ok())),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            JsonQuote => result(
                Type::String,
                extra::quote_json(s(0)?).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            JsonUnquote => result(
                Type::String,
                extra::unquote_json(s(0)?).and_then(|s| checked_text(&s)),
            ),
            #[cfg(any(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                all(
                    not(feature = "without-error"),
                    not(feature = "without-float64"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                all(
                    not(feature = "without-error"),
                    not(feature = "without-map"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                all(
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                )
            ))]
            JsonInt | JsonFloat | JsonBool | JsonEncodeStrings | JsonEncodeStringMap => result(
                Type::String,
                extra::encode_json(&a[0]).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-map"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            JsonDecodeStringMap => result(string_map(), extra::decode_string_map(s(0)?)),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            DecimalNormalize => result(
                Type::String,
                decimal::parse(s(0)?)
                    .and_then(decimal::format)
                    .and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            DecimalAdd | DecimalSub | DecimalMul | DecimalDiv => result(
                Type::String,
                (|| {
                    let left = decimal::parse(s(0)?)?;
                    let right = decimal::parse(s(1)?)?;
                    let value = match self {
                        DecimalAdd => left + right,
                        DecimalSub => left - right,
                        DecimalMul => decimal::multiply(left, right)?,
                        DecimalDiv => decimal::divide(left, right)?,
                        _ => return Err("invalid decimal operation".into()),
                    };
                    checked_text(&decimal::format(value)?)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            DecimalCompare => result(
                Type::Int,
                (|| {
                    let left = decimal::parse(s(0)?)?;
                    let right = decimal::parse(s(1)?)?;
                    Ok(Value::Int(match left.cmp(&right) {
                        std::cmp::Ordering::Less => -1,
                        std::cmp::Ordering::Equal => 0,
                        std::cmp::Ordering::Greater => 1,
                    }))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Base64UrlEncode => result(
                Type::String,
                extra::b64_url_encode(&byte_values(&a[0])?).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Base64UrlDecode => result(
                slice(Type::Byte),
                extra::b64_url_decode(s(0)?).and_then(|b| bytes(&b)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Base58Encode => result(
                Type::String,
                encoding::base58_encode(&byte_values(&a[0])?).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Base58Decode => result(
                slice(Type::Byte),
                encoding::base58_decode(s(0)?).and_then(|b| bytes(&b)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Bech32Encode | Bech32mEncode => result(
                Type::String,
                encoding::bech32_encode(s(0)?, &byte_values(&a[1])?, self == Bech32mEncode)
                    .and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Bech32Decode | Bech32mDecode => result(
                slice(Type::Byte),
                encoding::bech32_decode(s(0)?, s(1)?, self == Bech32mDecode)
                    .and_then(|b| bytes(&b)),
            ),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            ValidEmail => Ok(Value::Bool(validation::email(s(0)?))),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            ValidUrl => Ok(Value::Bool(validation::url(s(0)?))),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            ValidDomain => Ok(Value::Bool(validation::domain(s(0)?))),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            ValidIpv4 => Ok(Value::Bool(validation::ipv4(s(0)?))),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            ValidIpv6 => Ok(Value::Bool(validation::ipv6(s(0)?))),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            ValidUuid => Ok(Value::Bool(validation::uuid_parse(s(0)?).is_ok())),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            ValidHostname => Ok(Value::Bool(validation::hostname(s(0)?))),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            UuidParse => result(
                slice(Type::Byte),
                validation::uuid_parse(s(0)?).and_then(|b| bytes(&b)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            UuidFormat => result(
                Type::String,
                validation::uuid_format(&byte_values(&a[0])?).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            UuidV4FromBytes => result(
                Type::String,
                validation::uuid_v4(&byte_values(&a[0])?).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            CsvEncode => result(
                Type::String,
                (|| {
                    let source = sequence(&a[0])?;
                    let mut rows = Vec::with_capacity(source.len());
                    for row in source {
                        let fields = sequence(row)?;
                        rows.push(fields.iter().map(text).collect::<Result<Vec<_>>>()?);
                    }
                    checked_text(&csv::encode(&rows)?)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            CsvDecode => result(
                slice(slice(Type::String)),
                (|| {
                    let rows = csv::decode(s(0)?)?
                        .into_iter()
                        .map(|row| {
                            Value::make(
                                slice(Type::String),
                                row.iter()
                                    .map(|s| checked_text(s))
                                    .collect::<Result<Vec<_>>>()?,
                            )
                        })
                        .collect::<Result<Vec<_>>>()?;
                    Value::make(slice(slice(Type::String)), rows)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            BytesSlice => result(
                slice(Type::Byte),
                (|| {
                    let start = usize::try_from(n(1)?).map_err(|_| "slice bounds")?;
                    let end = usize::try_from(n(2)?).map_err(|_| "slice bounds")?;
                    let values = sequence(&a[0])?.get(start..end).ok_or("slice bounds")?;
                    Value::make(slice(Type::Byte), values.to_vec())
                })(),
            ),
            #[cfg(any(
                all(not(feature = "without-byte"), not(feature = "without-slice")),
                all(not(feature = "without-slice"), not(feature = "without-string"))
            ))]
            BytesReverse | ReverseStrings => {
                let mut values = sequence(&a[0])?.to_vec();
                values.reverse();
                Value::make(a[0].ty(), values)
            }
            #[cfg(any(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-slice"),
                    not(feature = "without-string")
                ),
                all(not(feature = "without-int"), not(feature = "without-slice"))
            ))]
            ContainsString | IndexString | IndexInt => {
                let index = sequence(&a[0])?.iter().position(|v| v == &a[1]);
                if self == ContainsString {
                    Ok(Value::Bool(index.is_some()))
                } else {
                    Ok(Value::Int(index.map_or(-1, |i| i as i64)))
                }
            }
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ReadU16LE | ReadU16BE | ReadU32LE | ReadU32BE | ReadI64LE | ReadI64BE => result(
                Type::Int,
                (|| {
                    let (width, little) = self.binary_format()?;
                    if sequence(&a[0])?.len() != width {
                        return Err("invalid binary width".into());
                    }
                    binary_codec::read(&byte_values(&a[0])?, width, little).map(Value::Int)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            WriteU16LE | WriteU16BE | WriteU32LE | WriteU32BE | WriteI64LE | WriteI64BE => result(
                slice(Type::Byte),
                (|| {
                    let (width, little) = self.binary_format()?;
                    bytes(&binary_codec::write(n(0)?, width, little)?)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-int"),
                not(feature = "without-slice")
            ))]
            Crc32 | Crc32c => Ok(Value::Int(i64::from(checksum::crc32(
                &byte_values(&a[0])?,
                self == Crc32c,
            )))),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-int"),
                not(feature = "without-slice")
            ))]
            Adler32 => Ok(Value::Int(i64::from(checksum::adler32(&byte_values(
                &a[0],
            )?)))),
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-string")))]
            SemverValid => Ok(Value::Bool(semver::parse(s(0)?).is_ok())),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            SemverParse => result(
                slice(Type::String),
                (|| {
                    let v = semver::parse(s(0)?)?;
                    let fields = [
                        v.core[0],
                        v.core[1],
                        v.core[2],
                        v.pre.unwrap_or(""),
                        v.build.unwrap_or(""),
                    ];
                    Value::make(
                        slice(Type::String),
                        fields
                            .into_iter()
                            .map(checked_text)
                            .collect::<Result<Vec<_>>>()?,
                    )
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            SemverCompare => result(
                Type::Int,
                (|| {
                    use std::cmp::Ordering;
                    let order = semver::compare(&semver::parse(s(0)?)?, &semver::parse(s(1)?)?);
                    Ok(Value::Int(match order {
                        Ordering::Less => -1,
                        Ordering::Equal => 0,
                        Ordering::Greater => 1,
                    }))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            Mean | Median | Variance | StandardDeviation => result(
                Type::Float64,
                (|| {
                    let values = ints(0)?;
                    let value = match self {
                        Mean => statistics::mean(&values)?,
                        Median => statistics::median(values)?,
                        Variance => statistics::variance(&values)?,
                        StandardDeviation => statistics::variance(&values)?.sqrt(),
                        _ => unreachable!(),
                    };
                    Value::float(value)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlEncodeComponent => result(
                Type::String,
                url::encode(s(0)?).and_then(|v| checked_text(&v)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-url"
            ))]
            UrlDecodeComponent => result(
                Type::String,
                url::decode(s(0)?).and_then(|v| checked_text(&v)),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            ColorParseHex => result(
                slice(Type::Float64),
                (|| float_slice(color::parse_hex(s(0)?)?))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            ColorToHex => result(Type::String, (|| checked_text(&color::hex(&floats(0)?)?))()),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ColorToHsl => result(
                slice(Type::Float64),
                (|| float_slice(color::to_hsl(&floats(0)?)?))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ColorFromHsl => result(
                slice(Type::Float64),
                (|| float_slice(color::from_hsl(&floats(0)?)?))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ColorInterpolate => result(
                slice(Type::Float64),
                (|| {
                    float_slice(color::interpolate(
                        &floats(0)?,
                        &floats(1)?,
                        extra::float(&a[2])?,
                    )?)
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            ColorContrast => result(
                Type::Float64,
                (|| Value::float(color::contrast(&floats(0)?, &floats(1)?)?))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            GeoDistance => result(
                Type::Float64,
                (|| Value::float(geometry::distance(&floats(0)?, &floats(1)?)?))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            GeoDot => result(
                Type::Float64,
                (|| Value::float(geometry::dot(&floats(0)?, &floats(1)?)?))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            GeoCross => result(
                Type::Float64,
                (|| Value::float(geometry::cross(&floats(0)?, &floats(1)?)?))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            GeoAdd => result(
                slice(Type::Float64),
                (|| float_slice(geometry::add(&floats(0)?, &floats(1)?, false)?))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            GeoSub => result(
                slice(Type::Float64),
                (|| float_slice(geometry::add(&floats(0)?, &floats(1)?, true)?))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            GeoScale => result(
                slice(Type::Float64),
                (|| float_slice(geometry::scale(&floats(0)?, extra::float(&a[1])?)?))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            GeoNormalize => result(
                slice(Type::Float64),
                (|| float_slice(geometry::normalize(&floats(0)?)?))(),
            ),
            #[cfg(all(
                not(feature = "without-bool"),
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            GeoContains => result(
                Type::Bool,
                (|| Ok(Value::Bool(geometry::contains(&floats(0)?, &floats(1)?)?)))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            GeoIntersection => result(
                slice(Type::Float64),
                (|| float_slice(geometry::intersection(&floats(0)?, &floats(1)?)?))(),
            ),
            #[cfg(all(
                not(feature = "without-bool"),
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            GeoCollides => result(
                Type::Bool,
                (|| {
                    Ok(Value::Bool(
                        !geometry::intersection(&floats(0)?, &floats(1)?)?.is_empty(),
                    ))
                })(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            GeoLength => result(
                Type::Float64,
                (|| Value::float(geometry::distance(&floats(0)?, &[0.0, 0.0])?))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            RandomNext => result(
                Type::Int,
                (|| Ok(Value::Int(random::next(n(0)?, n(1)?)?)))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-float64"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            RandomFloat => result(
                Type::Float64,
                (|| Value::float(random::unit(n(0)?, n(1)?)?))(),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            RandomRange => result(
                Type::Int,
                (|| Ok(Value::Int(random::range(n(0)?, n(1)?, n(2)?, n(3)?)?)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bigint"
            ))]
            BigNormalize => result(
                Type::String,
                (|| checked_text(&bigint::format(bigint::parse(s(0)?)?)?))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bigint"
            ))]
            BigAdd => result(
                Type::String,
                (|| {
                    checked_text(&bigint::format(
                        bigint::parse(s(0)?)? + bigint::parse(s(1)?)?,
                    )?)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bigint"
            ))]
            BigSub => result(
                Type::String,
                (|| {
                    checked_text(&bigint::format(
                        bigint::parse(s(0)?)? - bigint::parse(s(1)?)?,
                    )?)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bigint"
            ))]
            BigMul => result(
                Type::String,
                (|| {
                    checked_text(&bigint::format(
                        bigint::parse(s(0)?)? * bigint::parse(s(1)?)?,
                    )?)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bigint"
            ))]
            BigDiv => result(
                Type::String,
                (|| {
                    checked_text(&bigint::format(bigint::divide(
                        bigint::parse(s(0)?)?,
                        bigint::parse(s(1)?)?,
                        false,
                    )?)?)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bigint"
            ))]
            BigMod => result(
                Type::String,
                (|| {
                    checked_text(&bigint::format(bigint::divide(
                        bigint::parse(s(0)?)?,
                        bigint::parse(s(1)?)?,
                        true,
                    )?)?)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bigint"
            ))]
            BigCompare => result(
                Type::Int,
                (|| {
                    Ok(Value::Int(
                        match bigint::parse(s(0)?)?.cmp(&bigint::parse(s(1)?)?) {
                            std::cmp::Ordering::Less => -1,
                            std::cmp::Ordering::Equal => 0,
                            std::cmp::Ordering::Greater => 1,
                        },
                    ))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bigint"
            ))]
            BigPow => result(
                Type::String,
                (|| {
                    checked_text(&bigint::format(bigint::power(
                        bigint::parse(s(0)?)?,
                        n(1)?,
                    )?)?)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bigint"
            ))]
            BigNegate => result(
                Type::String,
                (|| checked_text(&bigint::format(-bigint::parse(s(0)?)?)?))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bigint"
            ))]
            BigAbs => result(
                Type::String,
                (|| {
                    let v = bigint::format(bigint::parse(s(0)?)?)?;
                    checked_text(v.trim_start_matches('-'))
                })(),
            ),
            #[cfg(all(
                all(not(feature = "without-bool"), not(feature = "without-string")),
                feature = "backend-regex"
            ))]
            RegexValidate => Ok(Value::Bool(regex_ops::compile(s(0)?).is_ok())),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-regex"
            ))]
            RegexMatch => result(
                Type::Bool,
                (|| {
                    let re = regex_ops::compile(s(0)?)?;
                    Ok(Value::Bool(re.is_match(s(1)?)))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-regex"
            ))]
            RegexFind => result(
                slice(Type::String),
                (|| {
                    let re = regex_ops::compile(s(0)?)?;
                    string_slice(
                        re.find(s(1)?)
                            .map(|m| vec![m.as_str().to_owned()])
                            .unwrap_or_default(),
                    )
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-regex"
            ))]
            RegexFindAll => result(
                slice(Type::String),
                (|| string_slice(regex_ops::find_all(&regex_ops::compile(s(0)?)?, s(1)?)?))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-regex"
            ))]
            RegexReplace => result(
                Type::String,
                (|| {
                    checked_text(&regex_ops::replace(
                        &regex_ops::compile(s(0)?)?,
                        s(1)?,
                        s(2)?,
                        false,
                    )?)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-regex"
            ))]
            RegexReplaceAll => result(
                Type::String,
                (|| {
                    checked_text(&regex_ops::replace(
                        &regex_ops::compile(s(0)?)?,
                        s(1)?,
                        s(2)?,
                        true,
                    )?)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-regex"
            ))]
            RegexSplit => result(
                slice(Type::String),
                (|| string_slice(regex_ops::split(&regex_ops::compile(s(0)?)?, s(1)?)?))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-regex"
            ))]
            RegexCapture => result(
                slice(Type::String),
                (|| string_slice(regex_ops::capture(&regex_ops::compile(s(0)?)?, s(1)?)?))(),
            ),
            #[cfg(all(not(feature = "without-byte"), not(feature = "without-slice")))]
            HashSha256 => bytes(&hash::sha256(&byte_values(&a[0])?)),
            #[cfg(all(not(feature = "without-byte"), not(feature = "without-slice")))]
            HashSha384 => bytes(&<sha2::Sha384 as sha2::Digest>::digest(&byte_values(
                &a[0],
            )?)),
            #[cfg(all(not(feature = "without-byte"), not(feature = "without-slice")))]
            HashSha512 => bytes(&<sha2::Sha512 as sha2::Digest>::digest(&byte_values(
                &a[0],
            )?)),
            #[cfg(all(
                all(not(feature = "without-byte"), not(feature = "without-slice")),
                feature = "backend-hash"
            ))]
            HashSha3_224 => bytes(&<sha3::Sha3_224 as sha2::Digest>::digest(&byte_values(
                &a[0],
            )?)),
            #[cfg(all(
                all(not(feature = "without-byte"), not(feature = "without-slice")),
                feature = "backend-hash"
            ))]
            HashSha3_256 => bytes(&<sha3::Sha3_256 as sha2::Digest>::digest(&byte_values(
                &a[0],
            )?)),
            #[cfg(all(
                all(not(feature = "without-byte"), not(feature = "without-slice")),
                feature = "backend-hash"
            ))]
            HashSha3_384 => bytes(&<sha3::Sha3_384 as sha2::Digest>::digest(&byte_values(
                &a[0],
            )?)),
            #[cfg(all(
                all(not(feature = "without-byte"), not(feature = "without-slice")),
                feature = "backend-hash"
            ))]
            HashSha3_512 => bytes(&<sha3::Sha3_512 as sha2::Digest>::digest(&byte_values(
                &a[0],
            )?)),
            #[cfg(all(
                all(not(feature = "without-byte"), not(feature = "without-slice")),
                feature = "backend-blake2"
            ))]
            HashBlake2b512 => bytes(&<blake2::Blake2b512 as sha2::Digest>::digest(&byte_values(
                &a[0],
            )?)),
            #[cfg(all(
                all(not(feature = "without-byte"), not(feature = "without-slice")),
                feature = "backend-blake2"
            ))]
            HashBlake2s256 => bytes(&<blake2::Blake2s256 as sha2::Digest>::digest(&byte_values(
                &a[0],
            )?)),
            #[cfg(all(
                all(not(feature = "without-byte"), not(feature = "without-slice")),
                feature = "backend-ripemd"
            ))]
            HashRipemd160 => bytes(&<ripemd::Ripemd160 as sha2::Digest>::digest(&byte_values(
                &a[0],
            )?)),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-hash"
            ))]
            HashShake128 => result(
                slice(Type::Byte),
                hash::shake(&byte_values(&a[0])?, n(1)?, false).and_then(|b| bytes(&b)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-hash"
            ))]
            HashShake256 => result(
                slice(Type::Byte),
                hash::shake(&byte_values(&a[0])?, n(1)?, true).and_then(|b| bytes(&b)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Base58CheckEncode => result(
                Type::String,
                encoding::base58check_encode(&byte_values(&a[0])?).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            Base58CheckDecode => result(
                slice(Type::Byte),
                encoding::base58check_decode(s(0)?).and_then(|b| bytes(&b)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            DeflateCompress => result(
                slice(Type::Byte),
                compression::compress(&byte_values(&a[0])?, false).and_then(|b| bytes(&b)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            DeflateDecompress => result(
                slice(Type::Byte),
                compression::decompress_bytes(&byte_values(&a[0])?, n(1)?, false)
                    .and_then(|b| bytes(&b)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            GzipCompress => result(
                slice(Type::Byte),
                compression::compress(&byte_values(&a[0])?, true).and_then(|b| bytes(&b)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            GzipDecompress => result(
                slice(Type::Byte),
                compression::decompress_bytes(&byte_values(&a[0])?, n(1)?, true)
                    .and_then(|b| bytes(&b)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            CborEncode => result(
                slice(Type::Byte),
                data_formats::encode(s(0)?, data_formats::Format::Cbor).and_then(|b| bytes(&b)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            CborDecode => result(
                Type::String,
                data_formats::decode(&byte_values(&a[0])?, data_formats::Format::Cbor)
                    .and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            MessagePackEncode => result(
                slice(Type::Byte),
                data_formats::encode(s(0)?, data_formats::Format::MessagePack)
                    .and_then(|b| bytes(&b)),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            MessagePackDecode => result(
                Type::String,
                data_formats::decode(&byte_values(&a[0])?, data_formats::Format::MessagePack)
                    .and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            IniDecode => result(slice(slice(Type::String)), text_formats::ini_decode(s(0)?)),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            IniEncode => result(
                Type::String,
                text_formats::ini_encode(sequence(&a[0])?).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-string"),
                not(feature = "without-tuple")
            ))]
            HtmlEscape => result(
                Type::String,
                text_formats::escape_html(s(0)?).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bitcoin"
            ))]
            BitcoinP2pkh => result(
                Type::String,
                bitcoin::legacy(s(0)?, &byte_values(&a[1])?, false).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bitcoin"
            ))]
            BitcoinP2sh => result(
                Type::String,
                bitcoin::legacy(s(0)?, &byte_values(&a[1])?, true).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bitcoin"
            ))]
            BitcoinWitness => result(
                Type::String,
                bitcoin::witness(s(0)?, n(1)?, &byte_values(&a[2])?).and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bitcoin"
            ))]
            BitcoinAddressKind => result(
                Type::String,
                bitcoin::kind(s(0)?, s(1)?).and_then(checked_text),
            ),
            #[cfg(all(
                all(not(feature = "without-bool"), not(feature = "without-string")),
                feature = "backend-bitcoin"
            ))]
            BitcoinValidateAddress => Ok(Value::Bool(bitcoin::kind(s(0)?, s(1)?).is_ok())),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bitcoin"
            ))]
            BitcoinWifEncode => result(
                Type::String,
                (|| {
                    if sequence(&a[1])?.len() != 32 {
                        return Err("invalid Bitcoin private scalar".into());
                    }
                    bitcoin::wif_encode(
                        s(0)?,
                        &secret_bytes(&a[1])?,
                        matches!(&a[2], Value::Bool(true)),
                    )
                    .and_then(|s| checked_text(&s))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bitcoin"
            ))]
            BitcoinWifDecode => result(
                slice(Type::Byte),
                bitcoin::wif_decode(s(0)?, s(1)?, matches!(&a[2], Value::Bool(true)))
                    .and_then(|b| bytes(&b[..])),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bitcoin"
            ))]
            BitcoinWalletPath => result(
                Type::String,
                bitcoin::wallet_path(s(0)?, n(1)?, n(2)?, n(3)?, n(4)?)
                    .and_then(|s| checked_text(&s)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-bitcoin"
            ))]
            BitcoinParsePath => result(
                slice(Type::Int),
                bitcoin::parse_path(s(0)?).and_then(|path| {
                    Value::make(slice(Type::Int), path.into_iter().map(Value::Int).collect())
                }),
            ),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            CryptoRandomBytes => result(
                slice(Type::Byte),
                (|| trusted_entropy::bytes(n(0)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinMnemonicFromEntropy => result(
                Type::String,
                (|| {
                    wallet::mnemonic_from_entropy(s(0)?, &secret_bytes(&a[1])?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinMnemonicGenerate => result(
                Type::String,
                (|| wallet::mnemonic_generate(s(0)?, n(1)?).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(not(feature = "without-bool"), not(feature = "without-string")),
                feature = "backend-wallet"
            ))]
            BitcoinMnemonicValid => Ok(Value::Bool(wallet::mnemonic_valid(s(0)?, s(1)?))),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinMnemonicSeed => result(
                slice(Type::Byte),
                (|| wallet::mnemonic_seed(s(0)?, s(1)?, s(2)?).and_then(|v| bytes(&v[..])))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinDerivePrivate => result(
                Type::String,
                (|| {
                    wallet::derive_private(s(0)?, &secret_bytes(&a[1])?, s(2)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinNeuter => result(
                Type::String,
                (|| wallet::neuter(s(0)?, s(1)?).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinDerivePublic => result(
                Type::String,
                (|| wallet::derive_public(s(0)?, s(1)?, s(2)?).and_then(|v| checked_text(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinExtendedScalar => result(
                slice(Type::Byte),
                (|| wallet::extended_scalar(s(0)?, s(1)?).and_then(|v| bytes(&v[..])))(),
            ),

            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinGeneratePrivate => result(
                slice(Type::Byte),
                wallet::generate_private().and_then(|v| bytes(&v[..])),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinPublicKey => result(
                slice(Type::Byte),
                (|| wallet::public(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinEcdsaSign => result(
                slice(Type::Byte),
                (|| {
                    wallet::ecdsa_sign(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-slice")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinEcdsaVerify => Ok(Value::Bool(wallet::ecdsa_verify(
                &byte_values(&a[0])?,
                &byte_values(&a[1])?,
                &byte_values(&a[2])?,
            ))),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinSchnorrPublicKey => result(
                slice(Type::Byte),
                (|| wallet::schnorr_public(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinSchnorrSign => result(
                slice(Type::Byte),
                (|| {
                    wallet::schnorr_sign(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-slice")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinSchnorrVerify => Ok(Value::Bool(wallet::schnorr_verify(
                &byte_values(&a[0])?,
                &byte_values(&a[1])?,
                &byte_values(&a[2])?,
            ))),
            #[cfg(all(
                not(feature = "without-byte"),
                not(feature = "without-error"),
                not(feature = "without-slice"),
                not(feature = "without-tuple")
            ))]
            X25519GeneratePrivate => result(
                slice(Type::Byte),
                trusted_entropy::random::<32>().and_then(|v| bytes(&v[..])),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-pqc"
            ))]
            X25519PublicKey => result(
                slice(Type::Byte),
                (|| pqc::x25519_public(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-pqc"
            ))]
            X25519SharedSecret => result(
                slice(Type::Byte),
                (|| {
                    pqc::x25519_shared(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-pqc"
            ))]
            MlKemKeyGen => result(
                slice(slice(Type::Byte)),
                pqc::kem_keygen().and_then(secret_pair),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-pqc"
            ))]
            MlKemEncapsulate => result(
                slice(slice(Type::Byte)),
                (|| pqc::kem_encaps(&byte_values(&a[0])?).and_then(secret_pair))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-pqc"
            ))]
            MlKemDecapsulate => result(
                slice(Type::Byte),
                (|| {
                    pqc::kem_decaps(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-pqc"
            ))]
            MlDsaKeyGen => result(
                slice(slice(Type::Byte)),
                pqc::dsa_keygen().and_then(secret_pair),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-pqc"
            ))]
            MlDsaSign => result(
                slice(Type::Byte),
                (|| {
                    pqc::dsa_sign(
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                        &byte_values(&a[2])?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-slice")
                ),
                feature = "backend-pqc"
            ))]
            MlDsaVerify => Ok(Value::Bool(pqc::dsa_verify(
                &byte_values(&a[0])?,
                &byte_values(&a[1])?,
                &byte_values(&a[2])?,
                &byte_values(&a[3])?,
            ))),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-pqc"
            ))]
            SlhDsaKeyGen => result(
                slice(slice(Type::Byte)),
                pqc::slh_keygen().and_then(secret_pair),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-pqc"
            ))]
            SlhDsaSign => result(
                slice(Type::Byte),
                (|| {
                    pqc::slh_sign(
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                        &byte_values(&a[2])?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-slice")
                ),
                feature = "backend-pqc"
            ))]
            SlhDsaVerify => Ok(Value::Bool(pqc::slh_verify(
                &byte_values(&a[0])?,
                &byte_values(&a[1])?,
                &byte_values(&a[2])?,
                &byte_values(&a[3])?,
            ))),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-pqc"
            ))]
            HybridClient => result(
                slice(slice(Type::Byte)),
                pqc::hybrid_client().and_then(secret_pair),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-pqc"
            ))]
            HybridServer => result(
                slice(slice(Type::Byte)),
                (|| pqc::hybrid_server(&byte_values(&a[0])?).and_then(secret_pair))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-pqc"
            ))]
            HybridFinish => result(
                slice(Type::Byte),
                (|| {
                    pqc::hybrid_finish(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-map"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            ZipEncode | TarEncode => result(
                slice(Type::Byte),
                archive::from_value(&a[0])
                    .and_then(|files| {
                        if self == ZipEncode {
                            archive::zip_encode(&files)
                        } else {
                            archive::tar_encode(&files)
                        }
                    })
                    .and_then(|raw| bytes(&raw)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-map"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-compression"
            ))]
            ZipDecode | TarDecode => result(
                archive_map(),
                (|| {
                    let raw = byte_values(&a[0])?;
                    let files = if self == ZipDecode {
                        archive::zip_decode(&raw, n(1)?)?
                    } else {
                        archive::tar_decode(&raw, n(1)?)?
                    };
                    archive::to_value(files)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinConvertExtended => result(
                Type::String,
                wallet::convert_extended(s(0)?, s(1)?, n(2)?).and_then(|v| checked_text(&v)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinExtendedPublic => result(
                slice(Type::Byte),
                wallet::extended_public(s(0)?, s(1)?).and_then(|v| bytes(&v)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-error"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinDeriveChildPrivate => result(
                Type::String,
                wallet::derive_child_private(s(0)?, s(1)?, s(2)?).and_then(|v| checked_text(&v)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinTaprootOutput => result(
                slice(Type::Byte),
                wallet::taproot_output(&byte_values(&a[0])?, &byte_values(&a[1])?)
                    .and_then(|v| bytes(&v)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinTaprootPrivate => result(
                slice(Type::Byte),
                (|| {
                    wallet::taproot_private(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v[..]))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinAddressFromPublic => result(
                Type::String,
                wallet::address_from_public(s(0)?, n(1)?, &byte_values(&a[2])?)
                    .and_then(|v| checked_text(&v)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-wallet"
            ))]
            BitcoinAddressFromScript => result(
                Type::String,
                wallet::address_from_script(
                    s(0)?,
                    &byte_values(&a[1])?,
                    matches!(&a[2], Value::Bool(true)),
                )
                .and_then(|v| checked_text(&v)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ed25519"
            ))]
            Ed25519GeneratePrivate => result(
                slice(Type::Byte),
                ed25519_ops::generate().and_then(|v| bytes(&v[..])),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ed25519"
            ))]
            Ed25519PublicKey => result(
                slice(Type::Byte),
                (|| ed25519_ops::public(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ed25519"
            ))]
            Ed25519Sign => result(
                slice(Type::Byte),
                (|| {
                    ed25519_ops::sign(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-slice")
                ),
                feature = "backend-ed25519"
            ))]
            Ed25519Verify => Ok(Value::Bool(ed25519_ops::verify(
                &byte_values(&a[0])?,
                &byte_values(&a[1])?,
                &byte_values(&a[2])?,
            ))),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-symmetric"
            ))]
            Aes128GcmSeal => result(
                slice(Type::Byte),
                (|| {
                    symmetric::seal(
                        symmetric::Cipher::Aes128,
                        &secret_bytes(&a[0])?,
                        &secret_message(&a[1])?,
                        &byte_values(&a[2])?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-symmetric"
            ))]
            Aes128GcmOpen => result(
                slice(Type::Byte),
                (|| {
                    symmetric::open(
                        symmetric::Cipher::Aes128,
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                        &byte_values(&a[2])?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-symmetric"
            ))]
            Aes256GcmSeal => result(
                slice(Type::Byte),
                (|| {
                    symmetric::seal(
                        symmetric::Cipher::Aes256,
                        &secret_bytes(&a[0])?,
                        &secret_message(&a[1])?,
                        &byte_values(&a[2])?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-symmetric"
            ))]
            Aes256GcmOpen => result(
                slice(Type::Byte),
                (|| {
                    symmetric::open(
                        symmetric::Cipher::Aes256,
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                        &byte_values(&a[2])?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-symmetric"
            ))]
            ChaCha20Poly1305Seal => result(
                slice(Type::Byte),
                (|| {
                    symmetric::seal(
                        symmetric::Cipher::ChaCha,
                        &secret_bytes(&a[0])?,
                        &secret_message(&a[1])?,
                        &byte_values(&a[2])?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-symmetric"
            ))]
            ChaCha20Poly1305Open => result(
                slice(Type::Byte),
                (|| {
                    symmetric::open(
                        symmetric::Cipher::ChaCha,
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                        &byte_values(&a[2])?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-kdf"
            ))]
            HmacSha256 => result(
                slice(Type::Byte),
                (|| {
                    kdf::mac(
                        kdf::Hash::Sha256,
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-kdf"
            ))]
            HmacVerifySha256 => result(
                Type::Bool,
                (|| {
                    kdf::verify(
                        kdf::Hash::Sha256,
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                        &byte_values(&a[2])?,
                    )
                    .map(Value::Bool)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-kdf"
            ))]
            HkdfSha256 => result(
                slice(Type::Byte),
                (|| {
                    kdf::hkdf(
                        kdf::Hash::Sha256,
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                        &byte_values(&a[2])?,
                        n(3)?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-kdf"
            ))]
            HmacSha384 => result(
                slice(Type::Byte),
                (|| {
                    kdf::mac(
                        kdf::Hash::Sha384,
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-kdf"
            ))]
            HmacVerifySha384 => result(
                Type::Bool,
                (|| {
                    kdf::verify(
                        kdf::Hash::Sha384,
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                        &byte_values(&a[2])?,
                    )
                    .map(Value::Bool)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-kdf"
            ))]
            HkdfSha384 => result(
                slice(Type::Byte),
                (|| {
                    kdf::hkdf(
                        kdf::Hash::Sha384,
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                        &byte_values(&a[2])?,
                        n(3)?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-kdf"
            ))]
            HmacSha512 => result(
                slice(Type::Byte),
                (|| {
                    kdf::mac(
                        kdf::Hash::Sha512,
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-kdf"
            ))]
            HmacVerifySha512 => result(
                Type::Bool,
                (|| {
                    kdf::verify(
                        kdf::Hash::Sha512,
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                        &byte_values(&a[2])?,
                    )
                    .map(Value::Bool)
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-kdf"
            ))]
            HkdfSha512 => result(
                slice(Type::Byte),
                (|| {
                    kdf::hkdf(
                        kdf::Hash::Sha512,
                        &secret_bytes(&a[0])?,
                        &byte_values(&a[1])?,
                        &byte_values(&a[2])?,
                        n(3)?,
                    )
                    .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-kdf"
            ))]
            Pbkdf2Sha256 => result(
                slice(Type::Byte),
                (|| {
                    kdf::pbkdf2(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v[..]))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-kdf"
            ))]
            Argon2id => result(
                slice(Type::Byte),
                (|| {
                    kdf::argon2id(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v[..]))
                })(),
            ),
            #[cfg(all(
                all(not(feature = "without-byte"), not(feature = "without-slice")),
                feature = "backend-blake3"
            ))]
            HashBlake3 => bytes(blake3::hash(&byte_values(&a[0])?).as_bytes()),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P256GeneratePrivate => result(
                slice(Type::Byte),
                ecc::p256_ops::generate().and_then(|v| bytes(&v)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P256PublicKey => result(
                slice(Type::Byte),
                (|| ecc::p256_ops::public(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P256EcdsaSign => result(
                slice(Type::Byte),
                (|| {
                    ecc::p256_ops::sign(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-slice")
                ),
                feature = "backend-ecc"
            ))]
            P256EcdsaVerify => Ok(Value::Bool(ecc::p256_ops::verify(
                &byte_values(&a[0])?,
                &byte_values(&a[1])?,
                &byte_values(&a[2])?,
            ))),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P256Ecdh => result(
                slice(Type::Byte),
                (|| {
                    ecc::p256_ops::shared(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P256ExportPkcs8Der => result(
                slice(Type::Byte),
                (|| ecc::p256_ops::export_der(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P256ImportPkcs8Der => result(
                slice(Type::Byte),
                (|| ecc::p256_ops::import_der(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P256ExportPkcs8Pem => result(
                Type::String,
                (|| {
                    ecc::p256_ops::export_pem(&secret_bytes(&a[0])?).and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P256ImportPkcs8Pem => result(
                slice(Type::Byte),
                (|| ecc::p256_ops::import_pem(s(0)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P384GeneratePrivate => result(
                slice(Type::Byte),
                ecc::p384_ops::generate().and_then(|v| bytes(&v)),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P384PublicKey => result(
                slice(Type::Byte),
                (|| ecc::p384_ops::public(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P384EcdsaSign => result(
                slice(Type::Byte),
                (|| {
                    ecc::p384_ops::sign(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-slice")
                ),
                feature = "backend-ecc"
            ))]
            P384EcdsaVerify => Ok(Value::Bool(ecc::p384_ops::verify(
                &byte_values(&a[0])?,
                &byte_values(&a[1])?,
                &byte_values(&a[2])?,
            ))),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P384Ecdh => result(
                slice(Type::Byte),
                (|| {
                    ecc::p384_ops::shared(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P384ExportPkcs8Der => result(
                slice(Type::Byte),
                (|| ecc::p384_ops::export_der(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P384ImportPkcs8Der => result(
                slice(Type::Byte),
                (|| ecc::p384_ops::import_der(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P384ExportPkcs8Pem => result(
                Type::String,
                (|| {
                    ecc::p384_ops::export_pem(&secret_bytes(&a[0])?).and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P384ImportPkcs8Pem => result(
                slice(Type::Byte),
                (|| ecc::p384_ops::import_pem(s(0)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            Secp256k1Ecdh => result(
                slice(Type::Byte),
                (|| {
                    ecc::secp256k1_shared(&secret_bytes(&a[0])?, &byte_values(&a[1])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseSignHs256 => result(
                Type::String,
                (|| {
                    jose::sign(jose::Jws::Hs256, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyHs256 => result(
                Type::String,
                (|| {
                    jose::verify(jose::Jws::Hs256, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseEncryptDirA256Gcm => result(
                Type::String,
                (|| {
                    jose::encrypt(&secret_bytes(&a[0])?, &secret_bytes(&a[1])?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseDecryptDirA256Gcm => result(
                slice(Type::Byte),
                (|| jose::decrypt(&secret_bytes(&a[0])?, s(1)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P256ExportSpkiDer => result(
                slice(Type::Byte),
                (|| ecc::p256_ops::export_spki_der(&byte_values(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P256ImportSpkiDer => result(
                slice(Type::Byte),
                (|| ecc::p256_ops::import_spki_der(&byte_values(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P256ExportSpkiPem => result(
                Type::String,
                (|| {
                    ecc::p256_ops::export_spki_pem(&byte_values(&a[0])?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P256ImportSpkiPem => result(
                slice(Type::Byte),
                (|| ecc::p256_ops::import_spki_pem(s(0)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P384ExportSpkiDer => result(
                slice(Type::Byte),
                (|| ecc::p384_ops::export_spki_der(&byte_values(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P384ImportSpkiDer => result(
                slice(Type::Byte),
                (|| ecc::p384_ops::import_spki_der(&byte_values(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P384ExportSpkiPem => result(
                Type::String,
                (|| {
                    ecc::p384_ops::export_spki_pem(&byte_values(&a[0])?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            P384ImportSpkiPem => result(
                slice(Type::Byte),
                (|| ecc::p384_ops::import_spki_pem(s(0)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            Secp256k1ExportPkcs8Der => result(
                slice(Type::Byte),
                (|| ecc::secp256k1_keys::export_der(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(
                ),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            Secp256k1ImportPkcs8Der => result(
                slice(Type::Byte),
                (|| ecc::secp256k1_keys::import_der(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(
                ),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            Secp256k1ExportPkcs8Pem => result(
                Type::String,
                (|| {
                    ecc::secp256k1_keys::export_pem(&secret_bytes(&a[0])?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            Secp256k1ImportPkcs8Pem => result(
                slice(Type::Byte),
                (|| ecc::secp256k1_keys::import_pem(s(0)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            Secp256k1ExportSpkiDer => result(
                slice(Type::Byte),
                (|| {
                    ecc::secp256k1_keys::export_spki_der(&byte_values(&a[0])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            Secp256k1ImportSpkiDer => result(
                slice(Type::Byte),
                (|| {
                    ecc::secp256k1_keys::import_spki_der(&byte_values(&a[0])?)
                        .and_then(|v| bytes(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            Secp256k1ExportSpkiPem => result(
                Type::String,
                (|| {
                    ecc::secp256k1_keys::export_spki_pem(&byte_values(&a[0])?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ecc"
            ))]
            Secp256k1ImportSpkiPem => result(
                slice(Type::Byte),
                (|| ecc::secp256k1_keys::import_spki_pem(s(0)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ed25519"
            ))]
            Ed25519ExportPkcs8Der => result(
                slice(Type::Byte),
                (|| ed25519_ops::export_der(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-x25519"
            ))]
            X25519ExportPkcs8Der => result(
                slice(Type::Byte),
                (|| x25519_keys::export_der(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ed25519"
            ))]
            Ed25519ImportPkcs8Der => result(
                slice(Type::Byte),
                (|| ed25519_ops::import_der(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-x25519"
            ))]
            X25519ImportPkcs8Der => result(
                slice(Type::Byte),
                (|| x25519_keys::import_der(&secret_bytes(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ed25519"
            ))]
            Ed25519ExportPkcs8Pem => result(
                Type::String,
                (|| ed25519_ops::export_pem(&secret_bytes(&a[0])?).and_then(|v| checked_text(&v)))(
                ),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-x25519"
            ))]
            X25519ExportPkcs8Pem => result(
                Type::String,
                (|| x25519_keys::export_pem(&secret_bytes(&a[0])?).and_then(|v| checked_text(&v)))(
                ),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ed25519"
            ))]
            Ed25519ImportPkcs8Pem => result(
                slice(Type::Byte),
                (|| ed25519_ops::import_pem(s(0)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-x25519"
            ))]
            X25519ImportPkcs8Pem => result(
                slice(Type::Byte),
                (|| x25519_keys::import_pem(s(0)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ed25519"
            ))]
            Ed25519ExportSpkiDer => result(
                slice(Type::Byte),
                (|| ed25519_ops::export_spki_der(&byte_values(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-x25519"
            ))]
            X25519ExportSpkiDer => result(
                slice(Type::Byte),
                (|| x25519_keys::export_spki_der(&byte_values(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ed25519"
            ))]
            Ed25519ImportSpkiDer => result(
                slice(Type::Byte),
                (|| ed25519_ops::import_spki_der(&byte_values(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-x25519"
            ))]
            X25519ImportSpkiDer => result(
                slice(Type::Byte),
                (|| x25519_keys::import_spki_der(&byte_values(&a[0])?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ed25519"
            ))]
            Ed25519ExportSpkiPem => result(
                Type::String,
                (|| {
                    ed25519_ops::export_spki_pem(&byte_values(&a[0])?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-x25519"
            ))]
            X25519ExportSpkiPem => result(
                Type::String,
                (|| {
                    x25519_keys::export_spki_pem(&byte_values(&a[0])?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-ed25519"
            ))]
            Ed25519ImportSpkiPem => result(
                slice(Type::Byte),
                (|| ed25519_ops::import_spki_pem(s(0)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-x25519"
            ))]
            X25519ImportSpkiPem => result(
                slice(Type::Byte),
                (|| x25519_keys::import_spki_pem(s(0)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseSignHs384 => result(
                Type::String,
                (|| {
                    jose::sign(jose::Jws::Hs384, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyHs384 => result(
                Type::String,
                (|| {
                    jose::verify(jose::Jws::Hs384, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseSignHs512 => result(
                Type::String,
                (|| {
                    jose::sign(jose::Jws::Hs512, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyHs512 => result(
                Type::String,
                (|| {
                    jose::verify(jose::Jws::Hs512, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyHs256Claims => result(
                Type::String,
                (|| {
                    jose::verify_claims(
                        jose::Jws::Hs256,
                        &secret_bytes(&a[0])?,
                        s(1)?,
                        s(2)?,
                        s(3)?,
                        n(4)?,
                    )
                    .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyHs384Claims => result(
                Type::String,
                (|| {
                    jose::verify_claims(
                        jose::Jws::Hs384,
                        &secret_bytes(&a[0])?,
                        s(1)?,
                        s(2)?,
                        s(3)?,
                        n(4)?,
                    )
                    .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyHs512Claims => result(
                Type::String,
                (|| {
                    jose::verify_claims(
                        jose::Jws::Hs512,
                        &secret_bytes(&a[0])?,
                        s(1)?,
                        s(2)?,
                        s(3)?,
                        n(4)?,
                    )
                    .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseSignEs256 => result(
                Type::String,
                (|| {
                    jose::sign(jose::Jws::Es256, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyEs256 => result(
                Type::String,
                (|| {
                    jose::verify(jose::Jws::Es256, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyEs256Claims => result(
                Type::String,
                (|| {
                    jose::verify_claims(
                        jose::Jws::Es256,
                        &secret_bytes(&a[0])?,
                        s(1)?,
                        s(2)?,
                        s(3)?,
                        n(4)?,
                    )
                    .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseSignEs384 => result(
                Type::String,
                (|| {
                    jose::sign(jose::Jws::Es384, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyEs384 => result(
                Type::String,
                (|| {
                    jose::verify(jose::Jws::Es384, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyEs384Claims => result(
                Type::String,
                (|| {
                    jose::verify_claims(
                        jose::Jws::Es384,
                        &secret_bytes(&a[0])?,
                        s(1)?,
                        s(2)?,
                        s(3)?,
                        n(4)?,
                    )
                    .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseSignEd25519 => result(
                Type::String,
                (|| {
                    jose::sign(jose::Jws::Ed25519, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyEd25519 => result(
                Type::String,
                (|| {
                    jose::verify(jose::Jws::Ed25519, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyEd25519Claims => result(
                Type::String,
                (|| {
                    jose::verify_claims(
                        jose::Jws::Ed25519,
                        &secret_bytes(&a[0])?,
                        s(1)?,
                        s(2)?,
                        s(3)?,
                        n(4)?,
                    )
                    .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseSignPs256 => result(
                Type::String,
                (|| {
                    jose::sign(jose::Jws::Ps256, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyPs256 => result(
                Type::String,
                (|| {
                    jose::verify(jose::Jws::Ps256, &byte_values(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyPs256Claims => result(
                Type::String,
                (|| {
                    jose::verify_claims(
                        jose::Jws::Ps256,
                        &byte_values(&a[0])?,
                        s(1)?,
                        s(2)?,
                        s(3)?,
                        n(4)?,
                    )
                    .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseSignPs384 => result(
                Type::String,
                (|| {
                    jose::sign(jose::Jws::Ps384, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyPs384 => result(
                Type::String,
                (|| {
                    jose::verify(jose::Jws::Ps384, &byte_values(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyPs384Claims => result(
                Type::String,
                (|| {
                    jose::verify_claims(
                        jose::Jws::Ps384,
                        &byte_values(&a[0])?,
                        s(1)?,
                        s(2)?,
                        s(3)?,
                        n(4)?,
                    )
                    .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseSignPs512 => result(
                Type::String,
                (|| {
                    jose::sign(jose::Jws::Ps512, &secret_bytes(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyPs512 => result(
                Type::String,
                (|| {
                    jose::verify(jose::Jws::Ps512, &byte_values(&a[0])?, s(1)?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-int"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseVerifyPs512Claims => result(
                Type::String,
                (|| {
                    jose::verify_claims(
                        jose::Jws::Ps512,
                        &byte_values(&a[0])?,
                        s(1)?,
                        s(2)?,
                        s(3)?,
                        n(4)?,
                    )
                    .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseEncryptRsaOaep256A256Gcm => result(
                Type::String,
                (|| {
                    jose::encrypt_rsa(&byte_values(&a[0])?, &secret_message(&a[1])?)
                        .and_then(|v| checked_text(&v))
                })(),
            ),
            #[cfg(all(
                all(
                    not(feature = "without-byte"),
                    not(feature = "without-error"),
                    not(feature = "without-slice"),
                    not(feature = "without-string"),
                    not(feature = "without-tuple")
                ),
                feature = "backend-jose"
            ))]
            JoseDecryptRsaOaep256A256Gcm => result(
                slice(Type::Byte),
                (|| jose::decrypt_rsa(&secret_bytes(&a[0])?, s(1)?).and_then(|v| bytes(&v)))(),
            ),
            #[cfg(all(
                not(feature = "without-bool"),
                not(feature = "without-byte"),
                not(feature = "without-slice")
            ))]
            SecureZeroize => Err("zeroization requires owned operand".into()),
            #[cfg(all(
                all(
                    not(feature = "without-bool"),
                    not(feature = "without-byte"),
                    not(feature = "without-slice")
                ),
                feature = "backend-subtle"
            ))]
            ConstantTimeEqual => {
                let left = sequence(&a[0])?;
                let right = sequence(&a[1])?;
                // Length is public. Read each byte without copying either secret buffer.
                if left.len() != right.len() {
                    return Ok(Value::Bool(false));
                }
                use subtle::{Choice, ConstantTimeEq};
                let mut equal = Choice::from(1u8);
                for (x, y) in left.iter().zip(right.iter()) {
                    if let (Value::Byte(x), Value::Byte(y)) = (x, y) {
                        equal &= x.ct_eq(y);
                    } else {
                        return Err("expected byte".into());
                    }
                }
                Ok(Value::Bool(bool::from(equal)))
            }
            #[cfg(all(not(feature = "without-bool"), not(feature = "without-int")))]
            IsLeapYear => Ok(Value::Bool(leap(n(0)?))),
            #[cfg(all(
                not(feature = "without-error"),
                not(feature = "without-int"),
                not(feature = "without-tuple")
            ))]
            DaysInMonth => result(
                Type::Int,
                (|| time_ops::days_in_month(n(0)?, n(1)?).map(Value::Int))(),
            ),
            #[cfg(any(
                any(
                    feature = "without-bool",
                    feature = "without-byte",
                    feature = "without-error",
                    feature = "without-float64",
                    feature = "without-int",
                    feature = "without-map",
                    feature = "without-slice",
                    feature = "without-string",
                    feature = "without-tuple"
                ),
                not(feature = "stdlib-backends")
            ))]
            _ => Err("standard function disabled by build profile".into()),
        }
    }
}

// Generic JSON operations use the same reserved positive 128-bit ID domain.
// A concrete, independently checked type is part of the import signature.
const TYPED_JSON_ENCODE: u128 = DOMAIN | 910;
const TYPED_JSON_DECODE: u128 = DOMAIN | 911;

/// Resolves generic JSON function `name` within package `path` (both `&str`). Returns
/// `Option<Id>`; unrecognized names and other packages return `None`.
pub fn typed_named(path: &str, name: &str) -> Option<Id> {
    if path != "std/json" {
        return None;
    }
    let raw = match name {
        "Encode" => TYPED_JSON_ENCODE,
        "Decode" => TYPED_JSON_DECODE,
        _ => return None,
    };
    Id::new(raw).ok()
}

/// Returns an iterator of `(package, name, Id, signature text)` entries for the two generic
/// JSON operations. Panics only if a fixed nonzero builtin ID is invalid.
pub fn typed_catalog() -> impl Iterator<Item = (&'static str, &'static str, Id, &'static str)> {
    [
        (
            "std/json",
            "Encode",
            Id::new(TYPED_JSON_ENCODE).expect("fixed ID"),
            "[T json](T) (string,error)",
        ),
        (
            "std/json",
            "Decode",
            Id::new(TYPED_JSON_DECODE).expect("fixed ID"),
            "[T json](string) (T,error)",
        ),
    ]
    .into_iter()
}

/// Builds the concrete `Signature` for generic JSON builtin `id` (`Id`) and guest type `ty`
/// (`&Type`). Returns `Result<Signature>`; rejects unsupported JSON types, unknown IDs and
/// invalid argument or result types.
pub fn typed_signature(id: Id, ty: &Type) -> Result<Signature> {
    extra::validate_json_type(ty)?;
    let (arg, ret) = match id.get() {
        TYPED_JSON_ENCODE => (ty.clone(), outcome(Type::String)),
        TYPED_JSON_DECODE => (Type::String, outcome(ty.clone())),
        _ => return Err("unknown typed standard function ID".into()),
    };
    arg.validate()?;
    ret.validate()?;
    Ok(Signature {
        args: vec![arg],
        result: Some(ret),
    })
}

/// Resolves a standard-library import against the trusted catalog. Generic JSON
/// specializations carry their concrete type in the existing import signature.
/// None denotes a fixed-signature native function; Some denotes a typed one.
pub(crate) fn resolve_import(import: &Import) -> Result<Option<Type>> {
    if (import.asynchronous && !external(import.target)) || !reserved_path(&import.alias) {
        return Err("invalid standard import".into());
    }
    if let Some((id, signature)) = named(&import.alias, &import.symbol) {
        if id == import.target && signature == import.signature {
            return Ok(None);
        }
        return Err("standard import signature or ID mismatch".into());
    }
    let id = typed_named(&import.alias, &import.symbol).ok_or("unknown standard import")?;
    if id != import.target {
        return Err("standard import ID mismatch".into());
    }
    let ty = match id.get() {
        TYPED_JSON_ENCODE => import.signature.args.first(),
        TYPED_JSON_DECODE => match import.signature.result.as_ref() {
            Some(Type::Tuple(types)) => types.first(),
            _ => None,
        },
        _ => None,
    }
    .ok_or("missing concrete standard import type")?;
    if typed_signature(id, ty)? != import.signature {
        return Err("typed standard import signature mismatch".into());
    }
    Ok(Some(ty.clone()))
}

/// Executes a typed builtin without VM-specific storage charges.
pub fn execute_typed(id: Id, ty: &Type, stack: &mut Vec<Value>) -> Result<()> {
    execute_typed_with_storage_budget(id, ty, stack, &mut { usize::MAX })
}

/// Executes a typed builtin without native fuel or temporary-memory charges.
#[cfg(feature = "without-generics")]
pub(crate) fn execute_typed_with_storage_budget(
    id: Id,
    ty: &Type,
    stack: &mut Vec<Value>,
    _remaining: &mut usize,
) -> Result<()> {
    Err("feature disabled by VM profile: generics".into())
}
#[cfg(all(
    not(feature = "without-generics"),
    any(
        feature = "without-string",
        feature = "without-tuple",
        feature = "without-error"
    )
))]
pub(crate) fn execute_typed_with_storage_budget(
    id: Id,
    ty: &Type,
    _stack: &mut Vec<Value>,
    _remaining: &mut usize,
) -> Result<()> {
    require_build_signature(&typed_signature(id, ty)?)?;
    Err("standard function disabled by build profile".into())
}
#[cfg(not(any(
    feature = "without-generics",
    feature = "without-string",
    feature = "without-tuple",
    feature = "without-error"
)))]
pub(crate) fn execute_typed_with_storage_budget(
    id: Id,
    ty: &Type,
    stack: &mut Vec<Value>,
    remaining: &mut usize,
) -> Result<()> {
    let sig = typed_signature(id, ty)?;
    require_build_signature(&sig)?;
    let arg = stack.last().ok_or("standard argument stack underflow")?;
    contracts::check_args(&sig.args, std::slice::from_ref(arg))?;
    let value = match id.get() {
        TYPED_JSON_ENCODE => {
            let encoded = extra::encode_json_with_storage_budget(arg, remaining)
                .and_then(|s| checked_text(&s));
            result_with_storage_budget(Type::String, encoded, remaining)?
        }
        TYPED_JSON_DECODE => {
            let decoded = extra::decode_json_with_storage_budget(text(arg)?, ty, remaining);
            result_with_storage_budget(ty.clone(), decoded, remaining)?
        }
        _ => return Err("unknown typed standard function ID".into()),
    };
    value.validate()?;
    if Some(value.ty()) != sig.result {
        return Err("standard result type mismatch".into());
    }
    stack.pop();
    stack.push(value);
    Ok(())
}

/// Whether the function changes the environment, which a hook must not do: a render
/// that is thrown away afterwards could not take the change back.
pub(crate) fn changes_environment(id: Id) -> bool {
    matches!(lookup(id), Some(Builtin::Launch(op)) if op.writes())
        || matches!(lookup(id), Some(Builtin::Dynamic(_)))
}

// Keep experimental wallet and asymmetric cryptography out of reactive caches.
// This also rejects entropy-consuming calls through forged bytecode or aliases.
pub(crate) fn reactive_safe(id: Id) -> bool {
    crate::fs_contract::FsOp::from_id(id).is_none()
        && !external(id)
        && !matches!(lookup(id), Some(Builtin::Launch(op)) if !op.reactive_safe())
        && !matches!(lookup(id), Some(Builtin::Dynamic(_)))
        && !matches!(
            lookup(id),
            Some(
                Builtin::CryptoRandomBytes
                    | Builtin::UuidV4
                    | Builtin::UuidV7
                    | Builtin::BitcoinMnemonicFromEntropy
                    | Builtin::BitcoinMnemonicGenerate
                    | Builtin::BitcoinMnemonicValid
                    | Builtin::BitcoinMnemonicSeed
                    | Builtin::BitcoinDerivePrivate
                    | Builtin::BitcoinNeuter
                    | Builtin::BitcoinDerivePublic
                    | Builtin::BitcoinExtendedScalar
                    | Builtin::BitcoinGeneratePrivate
                    | Builtin::BitcoinPublicKey
                    | Builtin::BitcoinEcdsaSign
                    | Builtin::BitcoinEcdsaVerify
                    | Builtin::BitcoinSchnorrPublicKey
                    | Builtin::BitcoinSchnorrSign
                    | Builtin::BitcoinSchnorrVerify
                    | Builtin::X25519GeneratePrivate
                    | Builtin::X25519PublicKey
                    | Builtin::X25519SharedSecret
                    | Builtin::MlKemKeyGen
                    | Builtin::MlKemEncapsulate
                    | Builtin::MlKemDecapsulate
                    | Builtin::MlDsaKeyGen
                    | Builtin::MlDsaSign
                    | Builtin::MlDsaVerify
                    | Builtin::SlhDsaKeyGen
                    | Builtin::SlhDsaSign
                    | Builtin::SlhDsaVerify
                    | Builtin::BitcoinWifEncode
                    | Builtin::BitcoinWifDecode
                    | Builtin::BitcoinConvertExtended
                    | Builtin::BitcoinExtendedPublic
                    | Builtin::BitcoinDeriveChildPrivate
                    | Builtin::BitcoinTaprootOutput
                    | Builtin::BitcoinTaprootPrivate
                    | Builtin::BitcoinAddressFromPublic
                    | Builtin::BitcoinAddressFromScript
                    | Builtin::Ed25519GeneratePrivate
                    | Builtin::Ed25519PublicKey
                    | Builtin::Ed25519Sign
                    | Builtin::Ed25519Verify
                    | Builtin::Aes128GcmSeal
                    | Builtin::Aes128GcmOpen
                    | Builtin::Aes256GcmSeal
                    | Builtin::Aes256GcmOpen
                    | Builtin::ChaCha20Poly1305Seal
                    | Builtin::ChaCha20Poly1305Open
                    | Builtin::HmacSha256
                    | Builtin::HmacVerifySha256
                    | Builtin::HkdfSha256
                    | Builtin::HmacSha384
                    | Builtin::HmacVerifySha384
                    | Builtin::HkdfSha384
                    | Builtin::HmacSha512
                    | Builtin::HmacVerifySha512
                    | Builtin::HkdfSha512
                    | Builtin::Pbkdf2Sha256
                    | Builtin::Argon2id
                    | Builtin::P256GeneratePrivate
                    | Builtin::P256PublicKey
                    | Builtin::P256EcdsaSign
                    | Builtin::P256EcdsaVerify
                    | Builtin::P256Ecdh
                    | Builtin::P256ExportPkcs8Der
                    | Builtin::P256ImportPkcs8Der
                    | Builtin::P256ExportPkcs8Pem
                    | Builtin::P256ImportPkcs8Pem
                    | Builtin::P384GeneratePrivate
                    | Builtin::P384PublicKey
                    | Builtin::P384EcdsaSign
                    | Builtin::P384EcdsaVerify
                    | Builtin::P384Ecdh
                    | Builtin::P384ExportPkcs8Der
                    | Builtin::P384ImportPkcs8Der
                    | Builtin::P384ExportPkcs8Pem
                    | Builtin::P384ImportPkcs8Pem
                    | Builtin::Secp256k1Ecdh
                    | Builtin::JoseSignHs256
                    | Builtin::JoseVerifyHs256
                    | Builtin::JoseEncryptDirA256Gcm
                    | Builtin::JoseDecryptDirA256Gcm
                    | Builtin::P256ExportSpkiDer
                    | Builtin::P256ImportSpkiDer
                    | Builtin::P256ExportSpkiPem
                    | Builtin::P256ImportSpkiPem
                    | Builtin::P384ExportSpkiDer
                    | Builtin::P384ImportSpkiDer
                    | Builtin::P384ExportSpkiPem
                    | Builtin::P384ImportSpkiPem
                    | Builtin::Secp256k1ExportPkcs8Der
                    | Builtin::Secp256k1ImportPkcs8Der
                    | Builtin::Secp256k1ExportPkcs8Pem
                    | Builtin::Secp256k1ImportPkcs8Pem
                    | Builtin::Secp256k1ExportSpkiDer
                    | Builtin::Secp256k1ImportSpkiDer
                    | Builtin::Secp256k1ExportSpkiPem
                    | Builtin::Secp256k1ImportSpkiPem
                    | Builtin::Ed25519ExportPkcs8Der
                    | Builtin::X25519ExportPkcs8Der
                    | Builtin::Ed25519ImportPkcs8Der
                    | Builtin::X25519ImportPkcs8Der
                    | Builtin::Ed25519ExportPkcs8Pem
                    | Builtin::X25519ExportPkcs8Pem
                    | Builtin::Ed25519ImportPkcs8Pem
                    | Builtin::X25519ImportPkcs8Pem
                    | Builtin::Ed25519ExportSpkiDer
                    | Builtin::X25519ExportSpkiDer
                    | Builtin::Ed25519ImportSpkiDer
                    | Builtin::X25519ImportSpkiDer
                    | Builtin::Ed25519ExportSpkiPem
                    | Builtin::X25519ExportSpkiPem
                    | Builtin::Ed25519ImportSpkiPem
                    | Builtin::X25519ImportSpkiPem
                    | Builtin::JoseSignHs384
                    | Builtin::JoseVerifyHs384
                    | Builtin::JoseSignHs512
                    | Builtin::JoseVerifyHs512
                    | Builtin::JoseVerifyHs256Claims
                    | Builtin::JoseVerifyHs384Claims
                    | Builtin::JoseVerifyHs512Claims
                    | Builtin::JoseSignEs256
                    | Builtin::JoseVerifyEs256
                    | Builtin::JoseVerifyEs256Claims
                    | Builtin::JoseSignEs384
                    | Builtin::JoseVerifyEs384
                    | Builtin::JoseVerifyEs384Claims
                    | Builtin::JoseSignEd25519
                    | Builtin::JoseVerifyEd25519
                    | Builtin::JoseVerifyEd25519Claims
                    | Builtin::JoseSignPs256
                    | Builtin::JoseVerifyPs256
                    | Builtin::JoseVerifyPs256Claims
                    | Builtin::JoseSignPs384
                    | Builtin::JoseVerifyPs384
                    | Builtin::JoseVerifyPs384Claims
                    | Builtin::JoseSignPs512
                    | Builtin::JoseVerifyPs512
                    | Builtin::JoseVerifyPs512Claims
                    | Builtin::JoseEncryptRsaOaep256A256Gcm
                    | Builtin::JoseDecryptRsaOaep256A256Gcm
                    | Builtin::SecureZeroize
                    | Builtin::HybridClient
                    | Builtin::HybridServer
                    | Builtin::HybridFinish
            )
        )
}

#[cfg(all(
    test,
    feature = "without-int",
    not(any(feature = "without-bool", feature = "without-string"))
))]
#[test]
fn build_excluded_standard_integer_contract_does_not_execute() {
    let (id, _) = named("std/convert", "IntToString").unwrap();
    let mut stack = vec![Value::Int(42)];
    assert!(execute(id, &mut stack)
        .unwrap_err()
        .contains("feature disabled by VM profile: int"));
    assert_eq!(stack, vec![Value::Int(42)]);
    let (id, _) = named("std/convert", "BoolToString").unwrap();
    let mut stack = vec![Value::Bool(true)];
    execute(id, &mut stack).unwrap();
    assert_eq!(stack, vec![Value::text("true").unwrap()]);
}

#[cfg(all(
    test,
    feature = "without-map",
    not(any(
        feature = "without-string",
        feature = "without-error",
        feature = "without-tuple"
    ))
))]
#[test]
fn build_excluded_shared_standard_contract_does_not_execute() {
    let (id, _) = named("std/json", "EncodeStringMap").unwrap();
    let mut stack = Vec::new();
    assert!(execute(id, &mut stack)
        .unwrap_err()
        .contains("feature disabled by VM profile: map"));
    assert!(stack.is_empty());
}

#[cfg(all(test, feature = "without-string", not(feature = "without-bool")))]
#[test]
fn build_excluded_regex_contract_does_not_execute() {
    let (id, _) = named("std/regex", "Validate").unwrap();
    let mut stack = vec![Value::text("a").unwrap()];
    assert!(execute(id, &mut stack)
        .unwrap_err()
        .contains("feature disabled by VM profile: string"));
    assert_eq!(stack, vec![Value::text("a").unwrap()]);
}

#[cfg(all(
    test,
    not(feature = "backend-regex"),
    not(any(feature = "without-string", feature = "without-bool"))
))]
#[test]
fn omitted_regex_backend_keeps_contract_but_cannot_execute() {
    let (id, _) = named("std/regex", "Validate").unwrap();
    assert!(!available_in_build(id));
    let mut stack = vec![Value::text("a").unwrap()];
    assert!(execute(id, &mut stack)
        .unwrap_err()
        .contains("standard function disabled by build profile"));
    assert_eq!(stack, vec![Value::text("a").unwrap()]);
}
