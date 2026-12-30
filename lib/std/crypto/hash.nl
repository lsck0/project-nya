//! Digests and message authentication codes. SHA-256 for what another program must agree with, BLAKE2b for what only
//! this one reads. SHA-1 stands here for the two old protocols that name it and is offered to nobody else.
scope hash;

const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const library := scope "std/crypto/library";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const monocypher := scope "monocypher";
const secrets := scope "std/crypto/secret";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const tomcrypt := scope "tomcrypt";

pub const SHA256_BYTES: u64 = 32;
pub const SHA1_BYTES: u64 = 20;
pub const BLAKE2B_BYTES_MAX: u64 = 64;
pub const BLAKE2B_KEY_BYTES_MAX: u64 = 64;

/// A shorter key can be guessed.
const KEY_BYTES_MIN: u64 = 16;

/// What SHA-1 and SHA-256 take at a time, and so the block HMAC pads its key to.
const BLOCK_BYTES: u64 = 64;

/// LibTomCrypt counts in C's `unsigned long`, which is 32 bits wide on Windows, and refuses a length whose
/// bits do not fit there: 2^29 bytes are too many. So a longer message goes in pieces.
const PIECE_BYTES_MAX: u64 = 268435456;

/// A digest of public data, which is public itself: it compares with `==` and prints as hexadecimal.
pub const Digest := struct(COUNT: u64) {
    bytes: u8[COUNT];
};

pub const Digest.format := fn(
    digest: *Digest($COUNT),
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    // Two digits of a table for each byte, written once, so that no byte is a formatted string of its own.
    const DIGITS := "0123456789abcdef";
    let mut written := u8[2 * COUNT].{};
    for index in 0 .. COUNT {
        let byte := digest.bytes[index];
        written[2 * index] = DIGITS.bytes()[byte >> 4];
        written[2 * index + 1] = DIGITS.bytes()[byte & 15];
    }
    out.write(String.{ start = &written[0], count = 2 * COUNT })!;
};

/// An authentication code. It has no `==`, which would tell a forger how much of a guess was right, and does not print,
/// since a code for a message under a live key is what a forger wants: `is` compares it and `bytes` sends it.
#secret
@not(Equatable)
@not(Hashable)
@not(Formattable)
pub const Code := struct(COUNT: u64) {
    bytes: u8[COUNT];
};

/// Whether `received` is this code, in a time that depends on the lengths alone.
@must_use
pub const Code.is := fn(code: *Code($COUNT), received: Slice(*u8)) -> b8 {
    let is_same := secrets.equal(code.bytes[..], received);
    if not is_same {
        log.count("crypto.hash.refused", 1);
        log.debug("a message code did not match", .{ bytes = COUNT, received = received.count });
    }
    return is_same;
};

/// SHA-256, FIPS 180-4.
pub const sha256 := fn(message: Slice(*u8)) -> Digest(SHA256_BYTES) {
    let mut running := Sha256.create();
    running.write(message);
    return running.finish();
};

/// SHA-256 of input that arrives in pieces. A copy continues from the same prefix on its own.
#secret
@not(Equatable)
@not(Hashable)
@not(Formattable)
pub const Sha256 := struct {
    state: tomcrypt.hash_state;
};

pub const Sha256.create := fn() -> Sha256 {
    let mut running: Sha256 = .{ state = meta.zero(tomcrypt.hash_state) };
    state_begin(.sha256, &mut running.state);
    return running;
};

pub const Sha256.write := fn(running: *mut Sha256, message: Slice(*u8)) {
    state_write(.sha256, &mut running.state, message);
};

/// Gives the digest and wipes the state, which `create` alone makes usable again.
pub const Sha256.finish := fn(running: *mut Sha256) -> Digest(SHA256_BYTES) {
    let mut digest: Digest(SHA256_BYTES) = .{ bytes = .{} };
    state_finish(.sha256, &mut running.state, digest.bytes[..]);
    if live.IS_MEASURING {
        log.count("crypto.hash.sha256", 1);
    }
    return digest;
};

/// HMAC-SHA256, RFC 2104, for a protocol that names it, such as a JWT's `HS256`. A key below 16 bytes can be
/// guessed, so it traps in every build; any other is taken as the RFC says. For a code of one's own, `blake2b_code`.
pub const hmac_sha256 := fn(key: secrets.Sensitive, message: Slice(*u8)) -> Code(SHA256_BYTES) {
    if key.bytes.count < KEY_BYTES_MIN {
        meta.trap(.bounds, f"an HMAC key has {key.bytes.count} bytes, below {KEY_BYTES_MIN}");
    }
    let mut code := Code(SHA256_BYTES).{ bytes = .{} };
    hmac(.sha256, key, message, code.bytes[..]);
    return code;
};

/// HMAC-SHA256 of a message that arrives in pieces, which is `hmac_sha256` of the pieces joined, under the same rules
/// for the key. It holds the key's padded form until `finish`, which wipes it: a program that stops before it calls
/// `finish` anyway.
#secret
@not(Equatable)
@not(Hashable)
@not(Formattable)
pub const Hmac := struct {
    /// The hash of the key's inner pad and what was written so far.
    inner: tomcrypt.hash_state;
    /// The key padded to a block, with the outer pad, for `finish`.
    outer_key: secrets.Scratch(BLOCK_BYTES);
};

pub const Hmac.create := fn(key: secrets.Sensitive) -> Hmac {
    if key.bytes.count < KEY_BYTES_MIN {
        meta.trap(.bounds, f"an HMAC key has {key.bytes.count} bytes, below {KEY_BYTES_MIN}");
    }
    let mut running := Hmac.{ inner = meta.zero(tomcrypt.hash_state), outer_key = .{} };
    if key.bytes.count > BLOCK_BYTES {
        let mut state := meta.zero(tomcrypt.hash_state);
        state_begin(.sha256, &mut state);
        state_write(.sha256, &mut state, key.bytes);
        state_finish(.sha256, &mut state, running.outer_key.bytes[0 .. SHA256_BYTES]);
    } else {
        for index in 0 .. key.bytes.count {
            running.outer_key.bytes[index] = key.bytes[index];
        }
    }
    for byte in &mut running.outer_key.bytes {
        *byte ^= INNER_PAD;
    }
    state_begin(.sha256, &mut running.inner);
    state_write(.sha256, &mut running.inner, running.outer_key.bytes[..]);
    for byte in &mut running.outer_key.bytes {
        *byte ^= INNER_PAD ^ OUTER_PAD;
    }
    return running;
};

pub const Hmac.write := fn(running: *mut Hmac, message: Slice(*u8)) {
    state_write(.sha256, &mut running.inner, message);
};

/// Gives the code and wipes what the key left, after which `create` alone makes it usable again.
pub const Hmac.finish := fn(running: *mut Hmac) -> Code(SHA256_BYTES) {
    let mut inner := secrets.Scratch(SHA256_BYTES).{};
    defer secrets.wipe(inner.bytes[..]);
    state_finish(.sha256, &mut running.inner, inner.bytes[..]);
    let mut outer := meta.zero(tomcrypt.hash_state);
    let mut code := Code(SHA256_BYTES).{ bytes = .{} };
    state_begin(.sha256, &mut outer);
    state_write(.sha256, &mut outer, running.outer_key.bytes[..]);
    state_write(.sha256, &mut outer, inner.bytes[..]);
    state_finish(.sha256, &mut outer, code.bytes[..]);
    secrets.wipe(running.outer_key.bytes[..]);
    if live.IS_MEASURING {
        log.count("crypto.hash.hmac", 1);
    }
    return code;
};

/// BLAKE2b, RFC 7693, of `COUNT` bytes, 1 to 64: `hash.blake2b(32, message)`.
pub const blake2b := fn($COUNT: u64, message: Slice(*u8)) -> Digest(COUNT)
requires COUNT >= 1 and COUNT <= BLAKE2B_BYTES_MAX
{
    let mut digest: Digest(COUNT) = .{ bytes = .{} };
    monocypher.crypto_blake2b(&mut digest.bytes[0], COUNT, message.start, message.count);
    if live.IS_MEASURING {
        log.count("crypto.hash.blake2b", 1);
    }
    return digest;
};

/// BLAKE2b of 64 bytes of input that arrives in pieces, as a file too large for memory does. Written to, one `write` for
/// each piece, then asked for its digest, which is what `blake2b(64, whole)` gives for the pieces joined.
pub const Blake2b := struct {
    state: monocypher.crypto_blake2b_ctx;
};

pub const Blake2b.create := fn() -> Blake2b {
    let mut running := Blake2b.{ state = meta.zero(monocypher.crypto_blake2b_ctx) };
    monocypher.crypto_blake2b_init(&mut running.state, BLAKE2B_BYTES_MAX);
    return running;
};

pub const Blake2b.write := fn(running: *mut Blake2b, message: Slice(*u8)) {
    monocypher.crypto_blake2b_update(&mut running.state, message.start, message.count);
};

/// Gives the digest, after which `create` alone makes it usable again.
pub const Blake2b.finish := fn(running: *mut Blake2b) -> Digest(BLAKE2B_BYTES_MAX) {
    let mut digest := Digest(BLAKE2B_BYTES_MAX).{ bytes = .{} };
    monocypher.crypto_blake2b_final(&mut running.state, &mut digest.bytes[0]);
    if live.IS_MEASURING {
        log.count("crypto.hash.blake2b", 1);
    }
    return digest;
};

/// BLAKE2b under a key of 16 to 64 bytes, as an authentication code. For a new key, `blake2b_fill`.
pub const blake2b_code := fn($COUNT: u64, key: secrets.Sensitive, message: Slice(*u8)) -> Code(COUNT)
requires COUNT >= 1 and COUNT <= BLAKE2B_BYTES_MAX
{
    let mut code: Code(COUNT) = .{ bytes = .{} };
    blake2b_fill(code.bytes[..], key, message);
    return code;
};

/// `blake2b_code` written where the caller wants it, which a new key has to be: `message` says what it is for.
pub const blake2b_fill := fn(into: Slice(*mut u8), key: secrets.Sensitive, message: Slice(*u8)) {
    // Monocypher checks neither, and an empty key makes a digest anyone can work out.
    if key.bytes.count < KEY_BYTES_MIN or key.bytes.count > BLAKE2B_KEY_BYTES_MAX {
        meta.trap(
            .bounds,
            f"a BLAKE2b key has {key.bytes.count} bytes, not {KEY_BYTES_MIN} to {BLAKE2B_KEY_BYTES_MAX}",
        );
    }
    if into.count == 0 or into.count > BLAKE2B_BYTES_MAX {
        meta.trap(.bounds, f"BLAKE2b gives 1 to {BLAKE2B_BYTES_MAX} bytes, not {into.count}");
    }
    monocypher.crypto_blake2b_keyed(
        into.start,
        into.count,
        key.bytes.start,
        key.bytes.count,
        message.start,
        message.count,
    );
    if live.IS_MEASURING {
        log.count("crypto.hash.blake2b", 1);
    }
};

/// A secret of any length as a BLAKE2b key: itself where it fits, its hash where it does not.
pub const blake2b_key := fn(source: secrets.Sensitive, key: *mut secrets.Scratch(BLAKE2B_KEY_BYTES_MAX)) -> u64 {
    let count := source.bytes.count;
    if count > BLAKE2B_KEY_BYTES_MAX {
        monocypher.crypto_blake2b(&mut key.bytes[0], BLAKE2B_KEY_BYTES_MAX, source.bytes.start, count);
        return BLAKE2B_KEY_BYTES_MAX;
    }
    for index in 0 .. count {
        key.bytes[index] = source.bytes[index];
    }
    return count;
};

/// SHA-1 for the `Sec-WebSocket-Accept` of RFC 6455 and nothing else. Two messages with one digest are cheap to make,
/// which that handshake does not mind.
pub const websocket_sha1 := fn(message: Slice(*u8)) -> Digest(SHA1_BYTES) {
    let mut state := meta.zero(tomcrypt.hash_state);
    let mut digest: Digest(SHA1_BYTES) = .{ bytes = .{} };
    state_begin(.sha1, &mut state);
    state_write(.sha1, &mut state, message);
    state_finish(.sha1, &mut state, digest.bytes[..]);
    return digest;
};

/// HMAC-SHA1, which RFC 6238 defines one time codes over. `std/crypto/totp` is its one caller.
pub const totp_hmac_sha1 := fn(key: secrets.Sensitive, message: Slice(*u8)) -> Code(SHA1_BYTES) {
    let mut code: Code(SHA1_BYTES) = .{ bytes = .{} };
    hmac(.sha1, key, message, code.bytes[..]);
    return code;
};

/// RFC 2104 over either hash. LibTomCrypt's own takes memory from C's heap and frees the padded key there unwiped.
const hmac := fn(sha: Sha, key: secrets.Sensitive, message: Slice(*u8), code: Slice(*mut u8)) {
    let mut state := meta.zero(tomcrypt.hash_state);
    let mut padded: secrets.Scratch(BLOCK_BYTES) = .{};
    defer secrets.wipe(padded.bytes[..]);
    if key.bytes.count > BLOCK_BYTES {
        state_begin(sha, &mut state);
        state_write(sha, &mut state, key.bytes);
        state_finish(sha, &mut state, padded.bytes[0 .. code.count]);
    } else {
        for index in 0 .. key.bytes.count {
            padded.bytes[index] = key.bytes[index];
        }
    }

    for byte in &mut padded.bytes {
        *byte ^= INNER_PAD;
    }
    state_begin(sha, &mut state);
    state_write(sha, &mut state, padded.bytes[..]);
    state_write(sha, &mut state, message);
    let mut inner := secrets.Scratch(SHA256_BYTES).{};
    defer secrets.wipe(inner.bytes[..]);
    state_finish(sha, &mut state, inner.bytes[0 .. code.count]);

    for byte in &mut padded.bytes {
        *byte ^= INNER_PAD ^ OUTER_PAD;
    }
    state_begin(sha, &mut state);
    state_write(sha, &mut state, padded.bytes[..]);
    state_write(sha, &mut state, inner.bytes[0 .. code.count]);
    state_finish(sha, &mut state, code);
    if live.IS_MEASURING {
        log.count("crypto.hash.hmac", 1);
    }
};

const INNER_PAD: u8 = 0x36;
const OUTER_PAD: u8 = 0x5C;

/// The two hashes of LibTomCrypt. None of these calls takes memory, so none can fail.
const Sha := enum {
    sha1;
    sha256;
};

const state_begin := fn(sha: Sha, state: *mut tomcrypt.hash_state) {
    library.done(
        switch sha {
            case .sha1: { tomcrypt.sha1_init(state) };
            case .sha256: { tomcrypt.sha256_init(state) };
        },
    );
};

const state_write := fn(sha: Sha, state: *mut tomcrypt.hash_state, message: Slice(*u8)) {
    let mut rest := message;
    while rest.count > 0 limit none {
        let piece := rest[0 .. math.min(rest.count, PIECE_BYTES_MAX)];
        let count := convert.exact(c_ulong, piece.count);
        library.done(
            switch sha {
                case .sha1: { tomcrypt.sha1_process(state, piece.start, count) };
                case .sha256: { tomcrypt.sha256_process(state, piece.start, count) };
            },
        );
        rest = rest[piece.count..];
    }
};

/// Writes the digest and wipes the state.
const state_finish := fn(sha: Sha, state: *mut tomcrypt.hash_state, digest: Slice(*mut u8)) {
    meta.check(
        digest.count == (if sha == .sha1 { SHA1_BYTES } else { SHA256_BYTES }),
        .assert,
        "a digest has the length of its hash",
    );
    library.done(
        switch sha {
            case .sha1: { tomcrypt.sha1_done(state, digest.start) };
            case .sha256: { tomcrypt.sha256_done(state, digest.start) };
        },
    );
    secrets.wipe_value(state);
};
