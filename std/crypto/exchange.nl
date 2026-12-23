//! X25519, RFC 7748: two parties who know each other's public key compute one secret nobody listening can.
//!
//! ```nya
//! let mut ours: exchange.KeyPair = .{};
//! ours.draw()!;
//! defer ours.destroy();
//! let opening := exchange.Opening.create(memory)!;
//! defer opening.destroy();
//! let own := ours.party("host.example", opening);
//! // Send `own` and receive `theirs`, then send `proof` and receive `their_proof`.
//! let proof := own.sign(&theirs, "game session v1", &identity);
//! let channel := ours.channel_signed(
//!     memory, "host.example", &theirs, "player 7", &their_identity, &their_proof, opening, "game session v1",
//! )!;
//! defer channel.destroy();
//! let sealed := channel.seal("".bytes(), message);
//! ```
//!
//! What `channel` and `agree` alone do not give, which a protocol over them has to know:
//!
//! - Who the other is. An attacker between two sides holds a channel with each. `channel_signed` closes that. A
//!   signature over the public key alone does not: it says nothing of whom the key was meant for, and is good for every
//!   later session. Both keys, both random values and both names belong under it.
//! - That the other side has the same key. A channel is made whatever they sent, and only a first message that opens
//!   proves it. Someone who sends an old public key and an old random value again gets a channel that nothing they have
//!   opens, since this side's random value is new.
//! - The past, once a stored key is stolen. The random values travel in the clear, so with two stored pairs either
//!   secret key opens every session that was ever recorded. Draw a pair for each session and destroy it behind
//!   `channel`; what lasts is the `signature.KeyPair` that signs.
//! - Who the other is, to a side whose stored exchange key was stolen: the thief can pose as anyone to its owner.
scope exchange;

const aead := scope "std/crypto/aead";
const arena := scope "std/arena";
const counter := scope "std/crypto/counter";
const hash := scope "std/crypto/hash";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const monocypher := scope "monocypher";
const secrets := scope "std/crypto/secret";
const signature := scope "std/crypto/signature";

pub const KEY_BYTES: u64 = 32;
pub const FRESH_BYTES: u64 = 32;

pub const PublicKey := struct {
    bytes: u8[KEY_BYTES];
};

/// None until `draw` or `set` fills it where it stands.
pub const KeyPair := struct {
    secret: secrets.Secret(KEY_BYTES) = .{};
    public: PublicKey = .{ bytes = .{} };
};

/// The random value one side adds to one channel. It is no secret and goes to the other side with the public key.
pub const Fresh := struct {
    bytes: u8[FRESH_BYTES] = .{};
};

const OPENING: live.Kind = .{ name = "key exchange" };

const OpeningState := struct {
    fresh: Fresh;
    /// 0 until a channel took the value.
    taken: counter.Counter;
    object: live.Object;
    is_open: b8 = true;
};

/// This side's random value for one channel. The channel spends it, for every copy: two channels from one value could
/// be given the same keys by whoever sends an old message again. That it was spent stands beside every arena, so one
/// whose arena was put back, by a snapshot, `engine/rewind` or a file, traps in every build and is not good again.
@opaque
pub const Opening := struct {
    state: *mut OpeningState;
};

/// `memory` keeps its state until it is spent or destroyed. A target without pages of its own, the web, has no place
/// for the mark that it was spent and is `unsupported`; `agree` works there.
pub const Opening.create := fn(
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Opening, union { entropy_unavailable; unsupported; out_of_memory; }) {
    let state := memory.push_uninitialized(OpeningState, 1, site)!.start;
    let mut fresh: Fresh = .{};
    secrets.entropy_fill(fresh.bytes[..])!;
    *state = .{
        fresh,
        taken = counter.Counter.create(fresh.bytes[0 .. counter.ID_BYTES])!,
        object = context.live.open(&OPENING, "", site),
    };
    return Opening.{ state };
};

/// What goes to the other side.
pub const Opening.fresh := fn(opening: Opening) -> Fresh {
    return opening.state.fresh;
};

/// For one no channel took, and nothing to one that was spent.
#resource.Release
pub const Opening.destroy := fn(opening: Opening, site: meta.Location = meta.caller()) {
    let state := opening.state;
    if not state.is_open {
        return;
    }
    state.is_open = false;
    context.live.close(state.object, site);
    state.object = .{};
    state.taken.destroy();
};

/// The value, once.
const Opening.spend := fn(opening: Opening, site: meta.Location) -> Fresh {
    if not opening.state.is_open {
        meta.trap(.handle, "an `Opening` was used for a second channel, or after its destroy");
    }
    _ = opening.state.taken.advance();
    opening.destroy(site);
    return opening.state.fresh;
};

/// The other's public key is one of the few points that force a secret everyone knows.
pub const WeakKey := union {
    weak_key;
};

pub const KeyPair.draw := fn(
    pair: *mut KeyPair,
    site: meta.Location = meta.caller(),
) -> Result(void, secrets.Unavailable) {
    pair.secret.draw("x25519 key", site)!;
    pair.public_derive();
};

/// A pair from a secret key that was stored.
pub const KeyPair.set := fn(pair: *mut KeyPair, bytes: secrets.Sensitive, site: meta.Location = meta.caller()) {
    pair.secret.set("x25519 key", bytes, site);
    pair.public_derive();
};

const KeyPair.public_derive := fn(pair: *mut KeyPair) {
    monocypher.crypto_x25519_public_key(&mut pair.public.bytes[0], pair.secret.view().bytes.start);
    log.count("crypto.exchange.pair", 1);
};

#resource.Release
pub const KeyPair.destroy := fn(pair: *mut KeyPair, site: meta.Location = meta.caller()) {
    pair.secret.destroy(site);
};

/// Opens a channel with whoever holds `other`, which may be anyone: `channel_signed` is for a side that has a name.
/// Each side calls it with its own pair and its own `opening`, the other's public key and random value, and one
/// `purpose`; they need not agree who is first. The keys rest on both random values, so two channels never share one,
/// even between two pairs that are stored. Until a first message opens, nothing proves the other side has the keys.
pub const KeyPair.channel := fn(
    pair: *KeyPair,
    memory: *mut arena.Arena,
    other: *PublicKey,
    other_fresh: *Fresh,
    opening: Opening,
    purpose: String,
    site: meta.Location = meta.caller(),
) -> Result(
    aead.Channel,
    union {
        weak_key;
        /// Its public key is this pair's own, as when a message comes back to its sender. No side would be the first.
        own_key;
        unsupported;
        out_of_memory;
    },
) {
    if pair.public.bytes == other.bytes {
        log.count("crypto.exchange.refused", 1);
        log.warn("x25519 refused its own public key");
        return .error(.own_key);
    }
    let own_fresh := opening.spend(site);
    let is_first := is_before(&pair.public, other);
    let (first, second) := if is_first { (&own_fresh, other_fresh) } else { (other_fresh, &own_fresh) };
    let mut derived: secrets.Scratch(aead.KEY_BYTES) = .{};
    defer secrets.wipe(derived.bytes[..]);
    pair.derive(other, purpose, .{ *first, *second }, &mut derived)!;
    let side := if is_first { aead.Side.first } else { aead.Side.second };
    return aead.Channel.create_from_fresh_key(memory, purpose, derived.bytes[..], side, site)!;
};

/// One side of a signed channel as the other sees it. It is no secret and travels as it stands.
pub const Party := struct {
    /// Whom the side says it is, the name its `signature.PublicKey` is known under. The two sides' names differ.
    name: String;
    public: PublicKey;
    fresh: Fresh;
};

/// This side, to send to the other and to sign.
pub const KeyPair.party := fn(pair: *KeyPair, name: String, opening: Opening) -> Party {
    return .{ name, public = pair.public, fresh = opening.fresh() };
};

const PROOF_DOMAIN := "nya-crypto-exchange-proof-v1";
const PROOF_BYTES: u64 = PROOF_DOMAIN.count + hash.BLAKE2B_BYTES_MAX;

/// This side's proof that it means this one session with `other`: a signature over the purpose, both names, both public
/// keys and both random values, its own first, so it is good for no other session, no other peer and not in the other
/// direction. `identity` signs nothing that begins with this module's domain but this.
pub const Party.sign := fn(
    own: *Party,
    other: *Party,
    purpose: String,
    identity: *signature.KeyPair,
) -> signature.Signature {
    let message := proof_message(own, other, purpose);
    return identity.sign(message[..]);
};

pub const SignedError := union {
    /// Another name, identity, session or peer, or a changed message; which one cannot be told.
    refused;
    weak_key;
    own_key;
    unsupported;
    out_of_memory;
};

/// `channel` with the side called `other_name`, which proved that it is. A side of any other name is `refused`, however
/// honestly it signed. `other_identity` is the key this program knows for `other_name`, from its own store and never
/// from the message, `other_proof` what the other's `Party.sign` gave, and `own_name` the name this side sent. What is
/// `refused` spends no `opening`.
pub const KeyPair.channel_signed := fn(
    pair: *KeyPair,
    memory: *mut arena.Arena,
    own_name: String,
    other: *Party,
    other_name: String,
    other_identity: *signature.PublicKey,
    other_proof: *signature.Signature,
    opening: Opening,
    purpose: String,
    site: meta.Location = meta.caller(),
) -> Result(aead.Channel, SignedError) {
    if other.name != other_name {
        log.count("crypto.exchange.refused", 1);
        log.warn("another side answered a key exchange", .{ name = other.name, expected = other_name });
        return .error(.refused);
    }
    return pair.channel_signed_by_anybody_known(
        memory,
        own_name,
        other,
        other_identity,
        other_proof,
        opening,
        purpose,
        site,
    )!;
};

/// `channel_signed` for a side that takes whoever calls, as a server does: `other_identity` is the key this program
/// knows for `other.name`. The channel is then with that name, whoever it is, so what it may do is still to be decided.
pub const KeyPair.channel_signed_by_anybody_known := fn(
    pair: *KeyPair,
    memory: *mut arena.Arena,
    own_name: String,
    other: *Party,
    other_identity: *signature.PublicKey,
    other_proof: *signature.Signature,
    opening: Opening,
    purpose: String,
    site: meta.Location = meta.caller(),
) -> Result(aead.Channel, SignedError) {
    let own := pair.party(own_name, opening);
    let message := proof_message(other, &own, purpose);
    if other_identity.verify(message[..], other_proof) is .error(_) {
        log.count("crypto.exchange.refused", 1);
        log.warn("a key exchange was not signed by the other side", .{ name = other.name });
        return .error(.refused);
    }
    return pair.channel(memory, &other.public, &other.fresh, opening, purpose, site)!;
};

/// The domain, then BLAKE2b over the purpose and both sides. Every text stands behind its length, so none runs on into
/// what follows.
const proof_message := fn(signer: *Party, other: *Party, purpose: String) -> u8[PROOF_BYTES] {
    let mut message: u8[PROOF_BYTES] = .{};
    let domain := PROOF_DOMAIN.bytes();
    for index in 0 .. domain.count {
        message[index] = domain[index];
    }
    let mut running := meta.zero(monocypher.crypto_blake2b_ctx);
    monocypher.crypto_blake2b_init(&mut running, hash.BLAKE2B_BYTES_MAX);
    text_absorb(&mut running, purpose);
    party_absorb(&mut running, signer);
    party_absorb(&mut running, other);
    monocypher.crypto_blake2b_final(&mut running, &mut message[domain.count]);
    return message;
};

const party_absorb := fn(running: *mut monocypher.crypto_blake2b_ctx, party: *Party) {
    text_absorb(running, party.name);
    monocypher.crypto_blake2b_update(running, &party.public.bytes[0], KEY_BYTES);
    monocypher.crypto_blake2b_update(running, &party.fresh.bytes[0], FRESH_BYTES);
};

const text_absorb := fn(running: *mut monocypher.crypto_blake2b_ctx, text: String) {
    let count := text.count;
    monocypher.crypto_blake2b_update(running, meta.bytes(&count).start, 8);
    monocypher.crypto_blake2b_update(running, text.start, text.count);
};

/// The key both sides reach, each with its own pair, the other's public key and one `purpose`. Two pairs give the same
/// key every time, so it is for `aead.seal`, which draws its nonces, and never for an `aead.Channel`. With
/// either secret key every box of the two opens, those of the past too.
pub const KeyPair.agree := fn(
    pair: *KeyPair,
    other: *PublicKey,
    purpose: String,
    key: *mut aead.Key,
    site: meta.Location = meta.caller(),
) -> Result(void, WeakKey) {
    let mut derived: secrets.Scratch(aead.KEY_BYTES) = .{};
    defer secrets.wipe(derived.bytes[..]);
    pair.derive(other, purpose, .{}, &mut derived)!;
    key.set(derived.bytes[..], site);
};

/// BLAKE2b of the purpose, both public keys and `added` under the shared secret, which by itself is not evenly random
/// and never leaves here.
const KeyPair.derive := fn(
    pair: *KeyPair,
    other: *PublicKey,
    purpose: String,
    added: Slice(*Fresh),
    into: *mut secrets.Scratch(aead.KEY_BYTES),
) -> Result(void, WeakKey) {
    let mut shared: secrets.Scratch(KEY_BYTES) = .{};
    defer secrets.wipe(shared.bytes[..]);
    pair.agree_raw(other, &mut shared)!;

    // The purpose's length stands first, so no purpose runs on into the keys. Both sides order the keys alike.
    let is_first := is_before(&pair.public, other);
    let (first, second) := if is_first { (&pair.public, other) } else { (other, &pair.public) };
    let mut running := meta.zero(monocypher.crypto_blake2b_ctx);
    defer secrets.wipe_value(&mut running);
    monocypher.crypto_blake2b_keyed_init(&mut running, aead.KEY_BYTES, &shared.bytes[0], KEY_BYTES);
    text_absorb(&mut running, purpose);
    monocypher.crypto_blake2b_update(&mut running, &first.bytes[0], KEY_BYTES);
    monocypher.crypto_blake2b_update(&mut running, &second.bytes[0], KEY_BYTES);
    for fresh in added {
        monocypher.crypto_blake2b_update(&mut running, &fresh.bytes[0], FRESH_BYTES);
    }
    monocypher.crypto_blake2b_final(&mut running, &mut into.bytes[0]);
};

/// X25519's own output, for a protocol that states how it is hashed. Anything else wants `channel` or `agree`. The
/// caller wipes `shared`, which is left zero when the key is refused.
pub const KeyPair.agree_raw := fn(
    pair: *KeyPair,
    other: *PublicKey,
    shared: *mut secrets.Scratch(KEY_BYTES),
) -> Result(void, WeakKey) {
    monocypher.crypto_x25519(&mut shared.bytes[0], pair.secret.view().bytes.start, &other.bytes[0]);
    if secrets.is_zero(shared.bytes[..]) {
        log.count("crypto.exchange.refused", 1);
        log.warn("x25519 refused a public key of low order");
        return .error(.weak_key);
    }
    log.count("crypto.exchange.agree", 1);
};

const is_before := fn(left: *PublicKey, right: *PublicKey) -> b8 {
    for index in 0 .. KEY_BYTES {
        if left.bytes[index] != right.bytes[index] {
            return left.bytes[index] < right.bytes[index];
        }
    }
    return false;
};
