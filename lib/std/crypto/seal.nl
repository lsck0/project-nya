//! Text only this program can read and nobody can change, for a value that leaves it and comes back: a cookie, a link
//! in an email, a database column. The expiry is inside, under the same tag as the value.
//!
//! ```nya
//! let secrets := seal.Secrets.from_bytes(secret_from_file).or_error(.secret_too_short)!;
//! let token := seal.token_seal(&secrets, "login link", user_id, time.minutes(15), context.clock.now(), memory)!;
//! let opened := seal.token_open(&secrets, "login link", token, context.clock.now(), memory)!;
//! let user_id := opened.reveal();
//! ```
//!
//! A token can be used until it expires, as often as anyone likes. One that is good once needs a row that says so.
scope seal;

const aead := scope "std/crypto/aead";
const arena := scope "std/arena";
const convert := scope "std/convert";
const encoding := scope "std/crypto/encoding";
const hash := scope "std/crypto/hash";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";
const secrets := scope "std/crypto/secret";
const time := scope "std/time";
const .{ secret } := scope "std/text";

/// The format's first byte, so another one can stand beside it later.
const VERSION: u8 = 2;
const EXPIRY_BYTES: u64 = 8;
const MESSAGE_AT: u64 = 1 + aead.NONCE_BYTES;
const NANOSECONDS_PER_SECOND: u64 = 1000000000;

/// The bytes a box holds beside its plaintext, before base64url.
pub const OVERHEAD_BYTES: u64 = MESSAGE_AT + EXPIRY_BYTES + aead.TAG_BYTES;

/// As much as the keys made of it: a shorter secret is the weakest part.
pub const SECRET_BYTES_MIN: u64 = 32;

/// A token fits where a cookie or a link has to. What is larger goes into a row, and its id into the token.
pub const TOKEN_PLAINTEXT_BYTES_MAX: u64 = 300;
pub const TOKEN_LIFE_DAYS_MAX: s64 = 3650;

const KEY_ID_BYTES: u64 = 4;

/// The label's bytes that go into its key. The label is authenticated whole, so two that share these stay apart.
const LABEL_BYTES_MAX: u64 = 64;

/// What the two values made of a token's secret are derived under, so neither is the other, nor the secret itself.
const SEAL_DOMAIN := "nyangine-http-seal-v1";
const KEY_ID_DOMAIN := "nyangine-http-key-id-v1";

pub const TokenError := union {
    /// Another key, another label, a changed or cut text, or no sealed text at all: one answer for all of them.
    refused;
    /// The text was this program's own, and its time is over.
    expired;
    out_of_memory;
};

/// `plaintext` sealed without an expiry, for data at rest under a key of its own. `associated` says what the value is,
/// such as its table and row, and `open` needs it again: a value copied to another row then does not open.
pub const seal := fn(
    key: *aead.Key,
    associated: String,
    plaintext: secrets.Sensitive,
    memory: *mut arena.Arena,
) -> Result(String, union { entropy_unavailable; out_of_memory; }) {
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let box := scratch.push_uninitialized(u8, OVERHEAD_BYTES + plaintext.bytes.count)!;
    box_close(key.view(), associated, plaintext, 0, box)!;
    return encoding.base64url_encode(box[..], memory)!;
};

/// What `seal` sealed, which the caller wipes.
pub const open := fn(
    key: *aead.Key,
    associated: String,
    sealed: String,
    memory: *mut arena.Arena,
) -> Result(secrets.Opened, union { refused; out_of_memory; }) {
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let box := box_decode(sealed, scratch)!;
    defer secrets.wipe(box);
    let message := box_open(key.view(), associated, box)!;
    // A box with an expiry is a token's, and there is no clock here to hold it to.
    if message.expires_seconds != 0 {
        return refused(associated, "it is a token");
    }
    return copied(message.plaintext, memory)!;
};

/// The secrets tokens are made with, each random and at least `SECRET_BYTES_MIN` long. To change the secret, move it to
/// `previous`: new tokens take `current`, and those already out still open until they expire or `previous` goes.
///
/// It holds views, so what it was made from outlives it.
@opaque
pub const Secrets := struct {
    newest: secrets.Sensitive;
    older: ?secrets.Sensitive;
    /// What `key_id` gives for each, made once, since a token names its secret by it.
    newest_id: u8[KEY_ID_BYTES];
    older_id: ?u8[KEY_ID_BYTES];
};

/// `.none` when either is shorter than `SECRET_BYTES_MIN`.
pub const Secrets.from_bytes := fn(current: secrets.Sensitive, previous: ?secrets.Sensitive = .none) -> ?Secrets {
    let is_previous_short := if let .some(older) := previous { older.bytes.count < SECRET_BYTES_MIN } else { false };
    if current.bytes.count < SECRET_BYTES_MIN or is_previous_short {
        log.error(
            "a secret for sealing is too short",
            .{ bytes = current.bytes.count, is_previous_short, bytes_min = SECRET_BYTES_MIN },
        );
        return .none;
    }
    let older_id: ?u8[KEY_ID_BYTES] = if let .some(older) := previous { .some(key_id(older)) } else { .none };
    return .some(.{ newest = current, older = previous, newest_id = key_id(current), older_id });
};

/// A new secret, drawn into `held`. For a program that keeps none: what it seals opens only until it ends.
pub const Secrets.create := fn(
    held: *mut secrets.Secret(SECRET_BYTES_MIN),
    site: meta.Location = meta.caller(),
) -> Result(Secrets, secrets.Unavailable) {
    held.draw("seal secret", site)!;
    let newest := held.view();
    return Secrets.{ newest, older = .none, newest_id = key_id(newest), older_id = .none };
};

pub const Secrets.current := fn(seal_secrets: *Secrets) -> secrets.Sensitive {
    return seal_secrets.newest;
};

pub const Secrets.previous := fn(seal_secrets: *Secrets) -> ?secrets.Sensitive {
    return seal_secrets.older;
};

/// A sealed value for one use, named by `label`, that stops opening after `life`. A token for one label never opens
/// under another.
pub const token_seal := fn(
    seal_secrets: *Secrets,
    label: String,
    plaintext: secrets.Sensitive,
    life: time.Duration,
    now: time.Instant,
    memory: *mut arena.Arena,
) -> Result(String, union { entropy_unavailable; too_long; out_of_memory; })
requires
    label.count > 0 and life >= time.seconds(1) and
    life <= time.hours(24 * TOKEN_LIFE_DAYS_MAX) and now >= time.EPOCH
{
    let count := plaintext.bytes.count;
    if count > TOKEN_PLAINTEXT_BYTES_MAX {
        log.warn("a token's value is too long", .{ label, bytes = count, bytes_max = TOKEN_PLAINTEXT_BYTES_MAX });
        return .error(.too_long);
    }
    let mut blob: u8[KEY_ID_BYTES + OVERHEAD_BYTES + TOKEN_PLAINTEXT_BYTES_MAX] = .{};
    storage.copy(blob[..KEY_ID_BYTES], seal_secrets.newest_id[..]);
    // The key lives for this call alone, so it is not listed in `context.live`, whose lock every thread shares.
    let mut key := secrets.Scratch(aead.KEY_BYTES).{};
    defer secrets.wipe(key.bytes[..]);
    token_key(seal_secrets.newest, label, &mut key);
    let end := KEY_ID_BYTES + OVERHEAD_BYTES + count;
    box_close(key.bytes[..], label, plaintext, seconds_of(now + life), blob[KEY_ID_BYTES .. end])!;
    return encoding.base64url_encode(blob[0 .. end], memory)!;
};

/// The value of a token, which the caller wipes.
pub const token_open := fn(
    seal_secrets: *Secrets,
    label: String,
    token: String,
    now: time.Instant,
    memory: *mut arena.Arena,
) -> Result(secrets.Opened, TokenError)
requires label.count > 0
{
    // Such a clock is not set, and no token would ever expire by it.
    if now < time.EPOCH {
        log.error("the clock stands before 1970, so no token opens");
        return refused(label, "the clock stands before 1970");
    }
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let blob := box_decode(token, scratch)!;
    defer secrets.wipe(blob);
    if blob.count < KEY_ID_BYTES + OVERHEAD_BYTES {
        return refused(label, "it is too short");
    }
    // The id stands in the clear, so the secret to try is known before any key is made.
    let .some(chosen) := seal_secrets.named(blob[0 .. KEY_ID_BYTES]) else {
        return refused(label, "no secret has its id");
    };
    let mut key := secrets.Scratch(aead.KEY_BYTES).{};
    defer secrets.wipe(key.bytes[..]);
    token_key(chosen, label, &mut key);
    let message := box_open(key.bytes[..], label, blob[KEY_ID_BYTES..])!;
    if message.expires_seconds == 0 {
        return refused(label, "it has no expiry");
    }
    if seconds_of(now) >= message.expires_seconds {
        log.count("crypto.seal.expired", 1);
        log.debug("a token expired", .{ label, expired_seconds = message.expires_seconds });
        return .error(.expired);
    }
    return copied(message.plaintext, memory)!;
};

const Secrets.named := fn(seal_secrets: *Secrets, id: Slice(*u8)) -> ?secrets.Sensitive {
    if secrets.equal(seal_secrets.newest_id[..], id) {
        return .some(seal_secrets.newest);
    }
    let older := seal_secrets.older?;
    let older_id := seal_secrets.older_id?;
    return if secrets.equal(older_id[..], id) { .some(older) } else { .none };
};

/// Why a text was refused goes to the log alone; the caller, and so whoever sent it, gets the one answer.
const refused := fn(label: String, reason: String) -> Result(noreturn, union { refused; }) {
    log.count("crypto.seal.refused", 1);
    log.debug("a sealed text was refused", .{ label, reason });
    return .error(.refused);
};

const seconds_of := fn(now: time.Instant) -> u64
requires now >= time.EPOCH
{
    return convert.exact(u64, (now - time.EPOCH).nanoseconds()) / NANOSECONDS_PER_SECOND;
};

/// Four public bytes that name a secret and say nothing about it.
const key_id := fn(source: secrets.Sensitive) -> u8[KEY_ID_BYTES] {
    // All 64 bytes, though four are used: BLAKE2b's length goes into its result.
    let mut code: secrets.Scratch(hash.BLAKE2B_BYTES_MAX) = .{};
    defer secrets.wipe(code.bytes[..]);
    derive(source, KEY_ID_DOMAIN.bytes(), code.bytes[..]);
    let mut id: u8[KEY_ID_BYTES] = .{};
    storage.copy(id[..], code.bytes[..KEY_ID_BYTES]);
    return id;
};

/// One key for each label: BLAKE2b of the domain, a zero byte and the label under the secret.
const token_key := fn(source: secrets.Sensitive, label: String, key: *mut secrets.Scratch(aead.KEY_BYTES)) {
    let domain := SEAL_DOMAIN.bytes();
    let mut message: u8[SEAL_DOMAIN.count + 1 + LABEL_BYTES_MAX] = .{};
    storage.copy(message[..domain.count], domain);
    let label_count := math.min(label.count, LABEL_BYTES_MAX);
    storage.copy(message[domain.count + 1 .. domain.count + 1 + label_count], label.bytes()[..label_count]);
    derive(source, message[0 .. domain.count + 1 + label_count], key.bytes[..]);
};

const derive := fn(source: secrets.Sensitive, message: Slice(*u8), into: Slice(*mut u8)) {
    let mut key: secrets.Scratch(hash.BLAKE2B_KEY_BYTES_MAX) = .{};
    defer secrets.wipe(key.bytes[..]);
    let count := hash.blake2b_key(source, &mut key);
    hash.blake2b_fill(into, key.bytes[0 .. count], message);
};

/// The version, the nonce, then the expiry and the plaintext encrypted together, then the tag. `expires_seconds` is 0
/// for none.
const box_close := fn(
    key: secrets.Sensitive,
    associated: String,
    plaintext: secrets.Sensitive,
    expires_seconds: u64,
    box: Slice(*mut u8),
) -> Result(void, secrets.Unavailable)
requires box.count == OVERHEAD_BYTES + plaintext.bytes.count
{
    let end := box.count - aead.TAG_BYTES;
    let message := box[MESSAGE_AT .. end];
    for index in 0 .. EXPIRY_BYTES {
        message[index] = convert.truncate(u8, expires_seconds >> (index * 8));
    }
    storage.copy(message[EXPIRY_BYTES..], plaintext.bytes);
    let .value(sealed) := aead.seal_in_place_with(key, associated.bytes(), message) else {
        secrets.wipe(box);
        return .error(.entropy_unavailable);
    };
    box[0] = VERSION;
    storage.copy(box[1 .. 1 + aead.NONCE_BYTES], sealed.nonce.bytes[..]);
    storage.copy(box[end .. end + aead.TAG_BYTES], sealed.tag.bytes[..]);
    log.count("crypto.seal.seal", 1);
};

#secret
const Message := struct {
    expires_seconds: u64;
    plaintext: Slice(*u8);
};

/// Decrypts `box` where it stands.
const box_open := fn(key: secrets.Sensitive, associated: String, box: Slice(*mut u8)) -> Result(Message, aead.Refused) {
    if box.count < OVERHEAD_BYTES or box[0] != VERSION {
        return refused(associated, "it is no box of this version");
    }
    let end := box.count - aead.TAG_BYTES;
    let mut nonce: aead.Nonce = .{};
    for index in 0 .. aead.NONCE_BYTES {
        nonce.bytes[index] = box[1 + index];
    }
    let mut tag: aead.Tag = .{};
    for index in 0 .. aead.TAG_BYTES {
        tag.bytes[index] = box[end + index];
    }
    let message := box[MESSAGE_AT .. end];
    if aead.open_in_place_with(key, &nonce, associated.bytes(), message, &tag) is .error(_) {
        return refused(associated, "its tag does not match");
    }
    let mut expires_seconds: u64 = 0;
    for index in 0 .. EXPIRY_BYTES {
        expires_seconds |= u64.(message[index]) << (index * 8);
    }
    log.count("crypto.seal.open", 1);
    return Message.{ expires_seconds, plaintext = message[EXPIRY_BYTES..] };
};

/// A text that is no base64url gets the same answer as a wrong key.
const box_decode := fn(
    sealed: String,
    memory: *mut arena.Arena,
) -> Result(Slice(*mut u8), union { refused; out_of_memory; }) {
    switch encoding.base64url_decode(sealed, memory) {
        case .value(box): {
            return box;
        };
        case .error(.malformed(at)): {
            log.count("crypto.seal.refused", 1);
            log.debug("a sealed text is no base64url", .{ at });
            return .error(.refused);
        };
        case .error(.out_of_memory): {
            return .error(.out_of_memory);
        };
    }
};

const copied := fn(bytes: Slice(*u8), memory: *mut arena.Arena) -> Result(secrets.Opened, arena.OutOfMemory) {
    let copy := memory.push_uninitialized(u8, bytes.count)!;
    storage.copy(copy[..], bytes);
    return secrets.Opened.{ bytes = copy };
};
