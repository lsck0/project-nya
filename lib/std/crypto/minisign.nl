//! Files signed as minisign signs them, so a person can check a release with that tool. Only its prehashed form `ED` is
//! written and read: the older `Ed` signs the bytes themselves under a marker no signature covers, so a signature of a
//! file also passed there for the 64 bytes of that file's hash.
scope minisign;

const arena := scope "std/arena";
const encoding := scope "std/encoding";
const hash := scope "std/crypto/hash";
const log := scope "std/log";
const meta := scope "std/meta";
const signature := scope "std/crypto/signature";
const storage := scope "std/memory";
const text := scope "std/text";

pub const KEY_ID_BYTES: u64 = 8;
pub const COMMENT_BYTES_MAX: u64 = 1023;

const UNTRUSTED := "untrusted comment: ";
const TRUSTED := "trusted comment: ";
const KEY_ALGORITHM: u8[2] = .{ 'E', 'd' };
const ALGORITHM: u8[2] = .{ 'E', 'D' };
const PREHASH_BYTES: u64 = 64;

/// What the base64 line of each file holds.
const KeyLine := struct {
    algorithm: u8[2];
    id: u8[KEY_ID_BYTES];
    key: u8[signature.PUBLIC_KEY_BYTES];
};

const SignatureLine := struct {
    algorithm: u8[2];
    id: u8[KEY_ID_BYTES];
    signature: u8[signature.SIGNATURE_BYTES];
};

pub const PublicKey := struct {
    /// Tells keys apart in a file. It proves nothing.
    id: u8[KEY_ID_BYTES];
    key: signature.PublicKey;
};

/// A text that is not the file it should be, named by the line, from 1, where it stops being one.
pub const ParseError := union {
    malformed: struct { line: u32; };
    out_of_memory;
};

pub const VerifyError := union {
    malformed: struct { line: u32; };
    /// Signed the older way, `Ed`, which minisign writes only with `-l`.
    legacy;
    /// Signed by the key of this id.
    other_key: u8[KEY_ID_BYTES];
    refused;
    weak_key;
    out_of_memory;
};

/// The id is made of the key, where minisign draws it, so one key always has the same.
pub const PublicKey.from := fn(key: *signature.PublicKey) -> PublicKey {
    return .{ id = hash.blake2b(KEY_ID_BYTES, key.bytes[..]).bytes, key = *key };
};

/// The public key file minisign's `-p` reads.
pub const PublicKey.encode := fn(key: *PublicKey, memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let line := KeyLine.{ algorithm = KEY_ALGORITHM, id = key.id, key = key.key.bytes };
    let encoded := encoding.base64_encode(memory, meta.bytes(&line))!;
    return arena.print(memory, f"{UNTRUSTED}minisign public key {id_text(&key.id)}\n{encoded}\n")!;
};

pub const PublicKey.decode := fn(file: String, memory: *mut arena.Arena) -> Result(PublicKey, ParseError) {
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut lines := text.lines(file);
    if not text.starts_with(lines.next().or(""), UNTRUSTED) {
        return .error(.malformed(.{ line = 1 }));
    }
    let line := line_decode(KeyLine, lines.next().or(""), 2, memory)!;
    if line.algorithm != KEY_ALGORITHM {
        return .error(.malformed(.{ line = 2 }));
    }
    return PublicKey.{ id = line.id, key = .{ bytes = line.key } };
};

/// The `.minisig` file for `message`. `comment` is signed with it: a version, a file name, a date.
pub const sign := fn(
    pair: *signature.KeyPair,
    message: Slice(*u8),
    comment: String,
    memory: *mut arena.Arena,
) -> Result(String, arena.OutOfMemory)
requires comment.count <= COMMENT_BYTES_MAX and is_one_line(comment)
{
    let prehash := hash.blake2b(PREHASH_BYTES, message);
    return sign_prehashed(pair, &prehash, comment, memory);
};

/// `sign` for a message that was hashed in pieces, with `hash.Blake2b`: a release file is read in blocks and never held
/// whole.
pub const sign_prehashed := fn(
    pair: *signature.KeyPair,
    prehash: *hash.Digest(PREHASH_BYTES),
    comment: String,
    memory: *mut arena.Arena,
) -> Result(String, arena.OutOfMemory)
requires comment.count <= COMMENT_BYTES_MAX and is_one_line(comment)
{
    let key := PublicKey.from(&pair.public);
    let first := pair.sign(prehash.bytes[..]);
    // The second signature covers the first one and the comment, so a comment cannot be moved to another file.
    let whole := pair.sign(comment_bind(&first, comment, memory)!);

    let line := SignatureLine.{ algorithm = ALGORITHM, id = key.id, signature = first.bytes };
    let first_text := encoding.base64_encode(memory, meta.bytes(&line))!;
    let whole_text := encoding.base64_encode(memory, whole.bytes[..])!;
    let id := id_text(&key.id);
    return arena.print(
        memory,
        f"{UNTRUSTED}signature from minisign key {id}\n{first_text}\n{TRUSTED}{comment}\n{whole_text}\n",
    )!;
};

/// The trusted comment, a view into `file`, once both signatures hold. Nothing may follow the fourth line.
pub const verify := fn(
    key: *PublicKey,
    message: Slice(*u8),
    file: String,
    memory: *mut arena.Arena,
) -> Result(String, VerifyError) {
    let prehash := hash.blake2b(PREHASH_BYTES, message);
    return verify_prehashed(key, &prehash, file, memory);
};

/// `verify` for a message that was hashed in pieces, with `hash.Blake2b`, so that a file is checked as it is read and is
/// never held whole.
pub const verify_prehashed := fn(
    key: *PublicKey,
    prehash: *hash.Digest(PREHASH_BYTES),
    file: String,
    memory: *mut arena.Arena,
) -> Result(String, VerifyError) {
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut lines := text.lines(file);
    if not text.starts_with(lines.next().or(""), UNTRUSTED) {
        return malformed(1);
    }
    let line := line_decode(SignatureLine, lines.next().or(""), 2, memory)!;
    if line.algorithm == KEY_ALGORITHM {
        log.warn("minisign refused a signature in the legacy form", .{ key = id_text(&line.id) });
        return .error(.legacy);
    }
    if line.algorithm != ALGORITHM {
        return malformed(2);
    }
    if line.id != key.id {
        log.debug(
            "minisign was given another key's signature",
            .{ signed_by = id_text(&line.id), expected = id_text(&key.id) },
        );
        return .error(.other_key(line.id));
    }
    let first := signature.Signature.{ bytes = line.signature };
    key.key.verify(prehash.bytes[..], &first)!;

    let .some(comment) := text.strip_prefix(lines.next().or(""), TRUSTED) else {
        return malformed(3);
    };
    if comment.count > COMMENT_BYTES_MAX {
        return malformed(3);
    }
    let whole := line_decode(signature.Signature, lines.next().or(""), 4, memory)!;
    if lines.next() is .some(_) {
        return malformed(5);
    }
    key.key.verify(comment_bind(&first, comment, memory)!, &whole)!;
    return comment;
};

/// The id a signature file names, to choose the key to verify it with.
pub const key_id := fn(file: String, memory: *mut arena.Arena) -> Result(u8[KEY_ID_BYTES], ParseError) {
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut lines := text.lines(file);
    if not text.starts_with(lines.next().or(""), UNTRUSTED) {
        return .error(.malformed(.{ line = 1 }));
    }
    let line := line_decode(SignatureLine, lines.next().or(""), 2, memory)!;
    if line.algorithm != ALGORITHM {
        return .error(.malformed(.{ line = 2 }));
    }
    return line.id;
};

/// The id as minisign prints it: a number, its lowest byte first in the file, in capital hexadecimal.
pub const id_text := fn(id: *u8[KEY_ID_BYTES]) -> String {
    const DIGITS := "0123456789ABCDEF";
    let mut written: u8[2 * KEY_ID_BYTES] = .{};
    for index in 0 .. KEY_ID_BYTES {
        let byte := id[KEY_ID_BYTES - 1 - index];
        written[index * 2] = DIGITS.bytes()[byte >> 4];
        written[index * 2 + 1] = DIGITS.bytes()[byte & 15];
    }
    // Copied into the frame's text, since `written` ends here.
    return f"{String.{ start = &written[0], count = 2 * KEY_ID_BYTES }}";
};

const malformed := fn(line: u32) -> Result(noreturn, VerifyError) {
    log.debug("a minisign signature file is malformed", .{ line });
    return .error(.malformed(.{ line }));
};

const is_one_line := fn(comment: String) -> b8 {
    return not text.contains(comment, "\n") and not text.contains(comment, "\r");
};

/// What the second signature covers: the first one's bytes, then the comment's.
const comment_bind := fn(
    first: *signature.Signature,
    comment: String,
    memory: *mut arena.Arena,
) -> Result(Slice(*u8), arena.OutOfMemory) {
    let bound := memory.push_uninitialized(u8, signature.SIGNATURE_BYTES + comment.count)!;
    storage.copy(bound[..signature.SIGNATURE_BYTES], first.bytes[..]);
    storage.copy(bound[signature.SIGNATURE_BYTES..], comment.bytes());
    return bound[..];
};

/// A base64 line that holds exactly the bytes of a `T`; `number` is its place in the file.
const line_decode := fn(T: type, line: String, number: u32, memory: *mut arena.Arena) -> Result(T, ParseError)
requires T: Plain
{
    switch encoding.base64_decode(memory, line) {
        case .value(bytes): {
            if bytes.count != meta.size_of(T) {
                return .error(.malformed(.{ line = number }));
            }
            let mut read := meta.zero(T);
            storage.copy(meta.bytes_mut(&mut read), bytes);
            return read;
        };
        case .error(.malformed(_)): {
            return .error(.malformed(.{ line = number }));
        };
        case .error(.out_of_memory): {
            return .error(.out_of_memory);
        };
    }
};
