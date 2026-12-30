//! XChaCha20-Poly1305, RFC 8439 with the 24 byte nonce of XChaCha20. No call takes a nonce from its caller: a random
//! one never repeats in practice, and a `Channel` counts its own.
//!
//! ```nya
//! let mut key: aead.Key = .{};
//! key.draw()!;
//! defer key.destroy();
//! let box := aead.seal(&key, "save-1".bytes(), plaintext, context.allocator)!;
//! let opened := aead.open(&key, "save-1".bytes(), box, context.allocator)!;
//! defer opened.wipe();
//! ```
//!
//! A box does not say which key made it: whoever knows two keys can make one box that opens under both. So never try
//! several keys on a box someone else made, least of all keys made of passwords. Store which key it takes beside it, as
//! `std/crypto/seal` does, or put a `hash.blake2b_code` of the box under each key there.
scope aead;

const arena := scope "std/arena";
const convert := scope "std/convert";
const counter := scope "std/crypto/counter";
const hash := scope "std/crypto/hash";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const monocypher := scope "monocypher";
const storage := scope "std/memory";
const secrets := scope "std/crypto/secret";

pub const KEY_BYTES: u64 = 32;
pub const NONCE_BYTES: u64 = 24;
pub const TAG_BYTES: u64 = 16;

/// What `seal` adds to a plaintext.
pub const OVERHEAD_BYTES: u64 = NONCE_BYTES + TAG_BYTES;

pub const Nonce := struct {
    bytes: u8[NONCE_BYTES] = .{};
};

/// Proves the text and its associated data are what the key's holder wrote. A MAC is compared inside `open` alone.
@not(Equatable)
@not(Hashable)
pub const Tag := struct {
    bytes: u8[TAG_BYTES] = .{};
};

/// None until `draw` or `set` fills it where it stands.
pub const Key := struct {
    secret: secrets.Secret(KEY_BYTES) = .{};
};

pub const Key.draw := fn(key: *mut Key, site: meta.Location = meta.caller()) -> Result(void, secrets.Unavailable) {
    key.secret.draw("aead key", site)!;
};

/// A key that was stored, or derived with `password.derive`.
pub const Key.set := fn(key: *mut Key, bytes: secrets.Sensitive, site: meta.Location = meta.caller()) {
    key.secret.set("aead key", bytes, site);
};

pub const Key.view := fn(key: *Key) -> secrets.Sensitive {
    return key.secret.view();
};

#resource.Release
pub const Key.destroy := fn(key: *mut Key, site: meta.Location = meta.caller()) {
    key.secret.destroy(site);
};

/// The one answer to a wrong key, changed text, changed associated data and cut bytes, so it tells a forger nothing.
pub const Refused := union {
    refused;
};

/// The nonce, the ciphertext and the tag in one slice, `OVERHEAD_BYTES` longer than `plaintext`. `associated` is
/// authenticated and not stored: `open` needs the same bytes again, so say there what the box is for.
pub const seal := fn(
    key: *Key,
    associated: Slice(*u8),
    plaintext: secrets.Sensitive,
    memory: *mut arena.Arena,
) -> Result(Slice(*u8), union { entropy_unavailable; out_of_memory; }) {
    let count := plaintext.bytes.count;
    let box := memory.push_uninitialized(u8, count + OVERHEAD_BYTES)!;
    let mut nonce: Nonce = .{};
    secrets.entropy_fill(nonce.bytes[..])!;
    storage.copy(box[..NONCE_BYTES], nonce.bytes[..]);
    monocypher.crypto_aead_lock(
        meta.element(box.start, NONCE_BYTES),
        meta.element(box.start, NONCE_BYTES + count),
        key.view().bytes.start,
        &nonce.bytes[0],
        associated.start,
        associated.count,
        plaintext.bytes.start,
        count,
    );
    log.count("crypto.aead.seal", 1);
    log.count("crypto.aead.seal.bytes", count);
    return box[..];
};

/// The plaintext of a box `seal` made, in `memory`. Nothing is written there unless the tag holds. The caller wipes it.
pub const open := fn(
    key: *Key,
    associated: Slice(*u8),
    box: Slice(*u8),
    memory: *mut arena.Arena,
) -> Result(secrets.Opened, union { refused; out_of_memory; }) {
    if box.count < OVERHEAD_BYTES {
        return refused(box.count);
    }
    let count := box.count - OVERHEAD_BYTES;
    let plaintext := memory.push_uninitialized(u8, count)!;
    let answer := monocypher.crypto_aead_unlock(
        plaintext.start,
        meta.element(box.start, NONCE_BYTES + count),
        key.view().bytes.start,
        box.start,
        associated.start,
        associated.count,
        meta.element(box.start, NONCE_BYTES),
        count,
    );
    if answer != 0 {
        // The push held whatever the arena's bytes were, which is not the caller's to read either.
        secrets.wipe(plaintext);
        return refused(box.count);
    }
    log.count("crypto.aead.open", 1);
    log.count("crypto.aead.open.bytes", count);
    return secrets.Opened.{ bytes = plaintext };
};

/// Encrypts `text` where it stands, for a buffer whose layout is the caller's. The nonce and the tag travel with it.
pub const seal_in_place := fn(
    key: *Key,
    associated: Slice(*u8),
    text: Slice(*mut u8),
) -> Result(struct { nonce: Nonce; tag: Tag; }, secrets.Unavailable) {
    return seal_in_place_with(key.view(), associated, text);
};

/// `seal_in_place` under key bytes that are not a `Key`: one that is made for a single use and wiped by its maker, which
/// a `Key` would list in `context.live`, under the lock of its registry, to be listed and unlisted at once.
pub const seal_in_place_with := fn(
    key: secrets.Sensitive,
    associated: Slice(*u8),
    text: Slice(*mut u8),
) -> Result(struct { nonce: Nonce; tag: Tag; }, secrets.Unavailable)
requires key.bytes.count == KEY_BYTES
{
    let mut nonce: Nonce = .{};
    secrets.entropy_fill(nonce.bytes[..])!;
    return .{ nonce, tag = lock(key, &nonce, associated, text) };
};

/// Decrypts `text` where it stands, or leaves it as it was.
pub const open_in_place := fn(
    key: *Key,
    nonce: *Nonce,
    associated: Slice(*u8),
    text: Slice(*mut u8),
    tag: *Tag,
) -> Result(void, Refused) {
    return open_in_place_with(key.view(), nonce, associated, text, tag);
};

/// `open_in_place` under key bytes that are not a `Key`, as `seal_in_place_with` takes them.
pub const open_in_place_with := fn(
    key: secrets.Sensitive,
    nonce: *Nonce,
    associated: Slice(*u8),
    text: Slice(*mut u8),
    tag: *Tag,
) -> Result(void, Refused)
requires key.bytes.count == KEY_BYTES
{
    let answer := monocypher.crypto_aead_unlock(
        text.start,
        &tag.bytes[0],
        key.bytes.start,
        &nonce.bytes[0],
        associated.start,
        associated.count,
        text.start,
        text.count,
    );
    if answer != 0 {
        return refused(text.count);
    }
    log.count("crypto.aead.open", 1);
    log.count("crypto.aead.open.bytes", text.count);
};

const lock := fn(key: secrets.Sensitive, nonce: *Nonce, associated: Slice(*u8), text: Slice(*mut u8)) -> Tag {
    let mut tag: Tag = .{};
    monocypher.crypto_aead_lock(
        text.start,
        &mut tag.bytes[0],
        key.bytes.start,
        &nonce.bytes[0],
        associated.start,
        associated.count,
        text.start,
        text.count,
    );
    log.count("crypto.aead.seal", 1);
    log.count("crypto.aead.seal.bytes", text.count);
    return tag;
};

const refused := fn(count: u64) -> Result(noreturn, Refused) {
    log.count("crypto.aead.refused", 1);
    log.debug("aead refused a box", .{ bytes = count });
    return .error(.refused);
};

/// Which end of a channel this is, so that each writes under the key the other reads with. Two ends that pass the same
/// one write under one key with the same counters, which gives both sides' messages away.
pub const Side := enum {
    first;
    second;
};

const CHANNEL_DOMAIN := "nya-crypto-aead-channel-v1";
const CHANNEL_ID_DOMAIN := "nya-crypto-aead-channel-id-v1";

const SENT: u64 = 0;
const OPENED: u64 = 1;
const CHANNEL: live.Kind = .{ name = "aead channel", numbers = .{ .{ name = "sent" }, .{ name = "opened" } } };

const ChannelState := struct {
    sending: Key = .{};
    receiving: Key = .{};
    sent: counter.Counter;
    object: live.Object = .{};
    is_open: b8 = false;
};

/// Messages with a counter for a nonce, 24 bytes less on the wire than `seal`, under a key for each direction. A
/// counter that starts again under the same keys gives both messages away, so the two keys must be new in every
/// session: `exchange.KeyPair.channel` makes such a channel, and is what to use. It does not notice a message opened
/// twice: the counter comes back with each, and the protocol decides which it still takes.
///
/// A copy is another handle on the same keys and the same count, for one thread at a time. The keys live in the arena
/// it was made in, the count beside every arena. So a channel whose arena was put back, by `Arena.restore`, by
/// `engine/rewind` or from a file, does not count from an old number: it traps in every build, and a new session is the
/// way on. Better, keep it in an arena nobody takes snapshots of, since they hold its keys too.
@opaque
pub const Channel := struct {
    state: *mut ChannelState;
};

/// For a protocol that proves by itself that no other channel ever had `key`, in this session or another, on either
/// side: a key that rests on fresh randomness of this one session. One that was stored, or that only two lasting key
/// pairs give, is the same every time and breaks the channel. `memory` keeps its state until `destroy`.
/// A target without pages of its own, the web, has no place for the count and is `unsupported`; `seal`, whose nonces
/// are random, works there.
pub const Channel.create_from_fresh_key := fn(
    memory: *mut arena.Arena,
    name: String,
    key: secrets.Sensitive,
    side: Side,
    site: meta.Location = meta.caller(),
) -> Result(Channel, counter.CreateError) {
    if key.bytes.count != KEY_BYTES {
        meta.trap(.bounds, f"a channel's key has {KEY_BYTES} bytes, not {key.bytes.count}");
    }
    let state := memory.push_uninitialized(ChannelState, 1, site)!.start;
    let id := hash.blake2b_code(counter.ID_BYTES, key, CHANNEL_ID_DOMAIN.bytes());
    *state = .{ sent = counter.Counter.create(id.bytes[..])! };

    let mut derived: secrets.Scratch(2 * KEY_BYTES) = .{};
    defer secrets.wipe(derived.bytes[..]);
    hash.blake2b_fill(derived.bytes[..], key, CHANNEL_DOMAIN.bytes());
    // The first half is for what the first side sends.
    let (of_first, of_second) := switch side {
        case .first: { (&mut state.sending, &mut state.receiving) };
        case .second: { (&mut state.receiving, &mut state.sending) };
    };
    of_first.set(derived.bytes[0 .. KEY_BYTES], site);
    of_second.set(derived.bytes[KEY_BYTES..], site);
    state.object = context.live.open(&CHANNEL, name, site);
    state.is_open = true;
    return Channel.{ state };
};

/// Wipes the keys for every copy, and does nothing to a channel that is destroyed.
#resource.Release
pub const Channel.destroy := fn(channel: Channel, site: meta.Location = meta.caller()) {
    let state := channel.state;
    if not state.is_open {
        return;
    }
    state.is_open = false;
    state.sending.destroy(site);
    state.receiving.destroy(site);
    context.live.close(state.object, site);
    state.object = .{};
    state.sent.destroy();
};

/// The counter the next `seal` gives, for a header that carries it and is part of `associated`.
pub const Channel.counter_next := fn(channel: Channel) -> u64 {
    return channel.state.sent.peek();
};

/// Encrypts `text` where it stands. The other side opens it with the same `associated` and the counter.
pub const Channel.seal := fn(channel: Channel, associated: Slice(*u8), text: Slice(*mut u8)) -> struct {
    counter: u64;
    tag: Tag;
} {
    let state := channel.opened_state();
    // The number is taken first, so no trap or refusal behind this line gives it out again.
    let number := state.sent.advance();
    let nonce := nonce_counted(number);
    context.live.add(state.object, SENT);
    return .{ counter = number, tag = lock(state.sending.view(), &nonce, associated, text) };
};

pub const Channel.open := fn(
    channel: Channel,
    number: u64,
    associated: Slice(*u8),
    text: Slice(*mut u8),
    tag: *Tag,
) -> Result(void, Refused) {
    let state := channel.opened_state();
    state.sent.check();
    let nonce := nonce_counted(number);
    let opened := open_in_place(&state.receiving, &nonce, associated, text, tag);
    if opened is .value(_) {
        context.live.add(state.object, OPENED);
    } else {
        context.live.failed(state.object, "refused a message");
    }
    return opened;
};

const Channel.opened_state := fn(channel: Channel) -> *mut ChannelState {
    if not channel.state.is_open {
        meta.trap(.handle, "an aead channel was used after its destroy");
    }
    return channel.state;
};

/// The counter's bytes, lowest first; the rest stay zero.
const nonce_counted := fn(number: u64) -> Nonce {
    let mut nonce: Nonce = .{};
    for index in u64.(0) .. 8 {
        nonce.bytes[index] = convert.truncate(u8, number >> (index * 8));
    }
    return nonce;
};
