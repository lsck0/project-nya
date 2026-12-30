//! A signed statement that an origin serves exactly these bytes, so that a reader of a mirror can tell whether it is
//! honest: the mirror passes the statement on and cannot change it.
//!
//! ```nya
//! let content := attestation.content_hash(.{ .{ path = "/", bytes = PAGE }, .{ path = "/app.js", bytes = APP } });
//! let made := attestation.sign(&pair, .{ origin = "https://rooms.example", issued = now, content })!;
//! let document := made.write(memory)!;                       // served at `attestation.PATH`
//!
//! // The reader, who knew the origin's key beforehand:
//! let statement := attestation.read(fetched, &pinned_key, memory)!;
//! ```
scope attestation;

const arena := scope "std/arena";
const convert := scope "std/convert";
const encoding := scope "std/crypto/encoding";
const error := scope "std/error";
const hash := scope "std/crypto/hash";
const serde := scope "std/serde";
const signature := scope "std/crypto/signature";
const text := scope "std/text";
const time := scope "std/time";

pub const PATH := "/.well-known/mirror-attestation";
/// Its last byte is the version: another form of message gets another one, and no signature of one counts for the
/// other.
const MAGIC := "NYAATST1";
const VERSION: u64 = 1;
pub const ORIGIN_BYTES_MAX: u64 = 255;
const DOCUMENT_BYTES_MAX: u64 = 4096;
const NANOSECONDS_PER_SECOND: s64 = 1000000000;
const MESSAGE_BYTES_MAX: u64 = 8 + 8 + ORIGIN_BYTES_MAX + 8 + 8 + hash.SHA256_BYTES;

pub const Content := hash.Digest(hash.SHA256_BYTES);

pub const Statement := struct {
    /// `https://rooms.example`, without a slash at its end.
    origin: String;
    /// In whole seconds. A reader refuses one too old for its taste, since a mirror may keep an honest old one.
    issued: time.Instant;
    content: Content;
};

pub const BundleFile := struct {
    path: String;
    bytes: Slice(*u8);
};

/// One hash over files with their paths, in the order given. Each part stands behind its length, so no two bundles run
/// together into the same bytes.
pub const content_hash := fn(files: Slice(*BundleFile)) -> Content {
    let mut running := hash.Sha256.create();
    for file in files {
        running.write(length_bytes(file.path.count)[..]);
        running.write(file.path.bytes());
        running.write(length_bytes(file.bytes.count)[..]);
        running.write(file.bytes);
    }
    return running.finish();
};

/// Little endian, on every machine.
const length_bytes := fn(value: u64) -> u8[8] {
    let mut bytes: u8[8] = .{};
    let mut rest := value;
    for index in u64.(0) .. 8 {
        bytes[index] = convert.exact(u8, rest & 0xFF);
        rest >>= 8;
    }
    return bytes;
};

const Message := struct {
    bytes: u8[MESSAGE_BYTES_MAX] = .{};
    count: u64 = 0;
};

const Message.push := fn(message: *mut Message, part: Slice(*u8)) {
    for byte in part {
        message.bytes[message.count] = *byte;
        message.count += 1;
    }
};

pub const Malformed := union {
    /// Empty, or past `ORIGIN_BYTES_MAX`.
    origin_malformed;
    /// Before 1970.
    time_malformed;
};

const message_of := fn(statement: *Statement) -> Result(Message, Malformed) {
    if statement.origin.count == 0 or statement.origin.count > ORIGIN_BYTES_MAX {
        return .error(.origin_malformed);
    }
    if statement.issued < time.EPOCH {
        return .error(.time_malformed);
    }
    let mut message: Message = .{};
    message.push(MAGIC.bytes());
    message.push(length_bytes(statement.origin.count)[..]);
    message.push(statement.origin.bytes());
    message.push(length_bytes(seconds_of(statement.issued))[..]);
    message.push(length_bytes(hash.SHA256_BYTES)[..]);
    message.push(statement.content.bytes[..]);
    return message;
};

const seconds_of := fn(issued: time.Instant) -> u64 {
    return convert.exact(u64, (issued - time.EPOCH).nanoseconds() / NANOSECONDS_PER_SECOND);
};

pub const SignedStatement := struct {
    statement: Statement;
    key: signature.PublicKey;
    signature: signature.Signature;
};

pub const sign := fn(pair: *signature.KeyPair, statement: Statement) -> Result(SignedStatement, Malformed) {
    let message := message_of(&statement)!;
    return SignedStatement.{ statement, key = pair.public, signature = pair.sign(message.bytes[0 .. message.count]) };
};

/// As it is served. Bytes are base64url.
const Document := struct {
    version: u64;
    origin: String;
    issued_at_s: u64;
    content_sha256: String;
    public_key: String;
    signature: String;
};

pub const SignedStatement.write := fn(
    signed: *SignedStatement,
    memory: *mut arena.Arena,
) -> Result(String, error.Error) {
    let document := Document.{
        version = VERSION,
        origin = signed.statement.origin,
        issued_at_s = seconds_of(signed.statement.issued),
        content_sha256 = encoding.base64url_encode(signed.statement.content.bytes[..], memory)!,
        public_key = encoding.base64url_encode(signed.key.bytes[..], memory)!,
        signature = encoding.base64url_encode(signed.signature.bytes[..], memory)!,
    };
    let mut out := text.Buffer.create(memory);
    serde.json_write(&mut out, &document)!;
    return out.view();
};

pub const ReadError := union {
    /// No document of this version, or a field missing, of another size or no base64url.
    malformed;
    /// Signed by another key than `pinned`, or changed since.
    refused;
    out_of_memory;
};

/// The statement of a fetched document, once it is `pinned`'s. The key in the document is only for people to look at:
/// whoever changes the bytes can put their own there.
pub const read := fn(
    document: Slice(*u8),
    pinned: *signature.PublicKey,
    memory: *mut arena.Arena,
) -> Result(Statement, ReadError) {
    if document.count > DOCUMENT_BYTES_MAX {
        return .error(.malformed);
    }
    let .value(fields) := serde.json_parse(Document, document, memory) else {
        return .error(.malformed);
    };
    if fields.version != VERSION {
        return .error(.malformed);
    }
    let .some(issued) := instant_of(fields.issued_at_s) else {
        return .error(.malformed);
    };
    let content := bytes_read(hash.SHA256_BYTES, fields.content_sha256, memory)!;
    let signed := signature.Signature.{ bytes = bytes_read(signature.SIGNATURE_BYTES, fields.signature, memory)! };
    let statement := Statement.{ origin = fields.origin, issued, content = .{ bytes = content } };
    let .value(message) := message_of(&statement) else {
        return .error(.malformed);
    };
    if pinned.verify(message.bytes[0 .. message.count], &signed) is .error(_) {
        return .error(.refused);
    }
    return statement;
};

const instant_of := fn(seconds: u64) -> ?time.Instant {
    // The last second an `Instant` holds.
    if seconds > 9223372036 {
        return .none;
    }
    return time.EPOCH + time.seconds(convert.exact(s64, seconds));
};

const bytes_read := fn($COUNT: u64, source: String, memory: *mut arena.Arena) -> Result(u8[COUNT], ReadError) {
    let decoded := switch encoding.base64url_decode(source, memory) {
        case .value(bytes): { bytes };
        case .error(.malformed(_)): {
            return .error(.malformed);
        };
        case .error(.out_of_memory): {
            return .error(.out_of_memory);
        };
    };
    if decoded.count != COUNT {
        return .error(.malformed);
    }
    let mut bytes: u8[COUNT] = .{};
    for index in 0 .. COUNT {
        bytes[index] = decoded[index];
    }
    return bytes;
};
