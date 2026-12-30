//! How two endpoints of `std/net/transport` agree on a key over datagrams anyone can forge. The client sends CONNECT
//! and gets a CHALLENGE, whose cookie it can only hold if it receives at the address it claims. Its RESPONSE proves the
//! keys, and the ACCEPT proves the host's. The first packet under the session's key proves that the client is there and
//! holds its identity now; until then the host keeps the seat but tells nobody of a peer. The host keeps nothing about
//! a stranger before a RESPONSE that holds.
//!
//! `c` and `C` are the client's identity, secret and public, `s` and `S` the host's, `e` and `E` the client's one-time
//! pair, `h` and `H` the host's. `x·Y` is X25519, `hash(k, m)` BLAKE2b of `m` under the key `k`, `|` puts bytes in a
//! row. Every packet starts with the protocol and its kind, 5 bytes.
//!
//! | packet | after its start | bytes |
//! |---|---|---|
//! | CONNECT | number, zeroes | 64 |
//! | CHALLENGE | number, cookie, S | 53 |
//! | RESPONSE | number, cookie, E, C, proof | 101 |
//! | ACCEPT | H, proof | 53 |
//! | REFUSED | number, reason | 14 |
//! | the client's first | a sealed packet of `std/net/session`, which may be empty | 28 |
//!
//! ```
//! cookie   = siphash(address | port | epoch) under a key of the host's own
//! master   = hash("nya net premaster 1", e·S | c·S | S | E | C)
//! RESPONSE proof = hash(hash(master, "response"), the packet before it)
//! key | accept key = hash(master, e·h | c·h | H)
//! ACCEPT proof = hash(accept key, the packet before it)
//! ```
//!
//! Both sides give `key` to an `aead.Channel`, which makes one key for each direction of it.
//!
//! A client without an identity sends zeroes for C, and 32 zeroes stand for `c·S` and `c·h`. A public key that is not
//! in its canonical form is refused, so one identity has one spelling.
//!
//! | attack | what stops it |
//! |---|---|
//! | a forged source address | the cookie: SipHash of the address under a key nobody else has |
//! | amplification | a CONNECT is padded to 64 bytes, and its longest answer has 53 |
//! | exhaustion of memory | no state before a RESPONSE that holds, and few seats for one address or network |
//! | exhaustion of time | the cookie is checked first, then an allowance for each network, then a limit on curve work |
//! | a flood of CONNECT | a network has its own share of a poll; made-up addresses still slow joining |
//! | a replayed RESPONSE that ends a session | a seat changes hands only once its holder fell silent |
//! | locking others out of the allowance | only a sender with a true cookie spends any, and none shares another's |
//! | a replayed RESPONSE | a seat nobody hears of, which ends soon and gives way to anyone; the cookie ages out |
//! | a forged CHALLENGE or REFUSED | both carry the number the client drew for this attempt |
//! | a host that is not the one meant | a pinned key, without which no ACCEPT can hold |
//! | a client that is not on the list | its identity's secret is part of the key, so naming a key proves nothing |
//! | the host's identity stolen, to pose as its clients | `c·h`, which takes the client's secret or this one-time one |
//! | a client's identity stolen, to pose as the host to it | `e·S`, which takes the host's secret |
//! | one key written in two ways, to pass a ban | only the canonical form is taken |
//! | keys of low order | X25519 refuses them |
//! | keys stolen later | the session's key also needs both one-time secrets, wiped when it stands |
//!
//! It does not hide who talks: S and C travel in clear. A client that pins no key believes the first host that answers.
//! Whoever steals the host's identity can pose as the host, until its clients pin another. An attacker on the way can
//! end an attempt with a REFUSED of its own, and never a session.
scope handshake;

const container := scope "std/container";
const convert := scope "std/convert";
const crypto := scope "std/crypto";
const exchange := scope "std/crypto/exchange";
const hash := scope "std/hash";
const crypto_hash := scope "std/crypto/hash";
const identity := scope "std/net/identity";
const meta := scope "std/meta";
const net := scope "std/net";
const rate := scope "std/time/rate";
const secret := scope "std/crypto/secret";
const time := scope "std/time";
const wire := scope "std/wire";

/// `nya` and a version. Endpoints of two versions tell each other so instead of timing out.
pub const PROTOCOL: u32 = 0x6E796109;
const PROTOCOL_FAMILY: u32 = 0xFFFFFF00;

pub const Kind := enum u8 {
    data;
    connect;
    accept;
    disconnect;
    challenge;
    response;
    refused;
};

pub const PREFIX_BYTES: u64 = 5;
pub const PROOF_BYTES: u64 = 16;
/// Longer than any answer to it, so a forged address gains an attacker nothing.
pub const CONNECT_BYTES: u64 = 64;
pub const CHALLENGE_BYTES: u64 = PREFIX_BYTES + 8 + 8 + exchange.KEY_BYTES;
pub const RESPONSE_BYTES: u64 = PREFIX_BYTES + 8 + 8 + 2 * exchange.KEY_BYTES + PROOF_BYTES;
pub const ACCEPT_BYTES: u64 = PREFIX_BYTES + exchange.KEY_BYTES + PROOF_BYTES;
pub const REFUSED_BYTES: u64 = PREFIX_BYTES + 8 + 1;

/// The longest packet of a handshake.
pub const PACKET_BYTES_MAX: u64 = RESPONSE_BYTES;

/// How long one cookie epoch lasts. The one before still counts, so a cookie lives for one to two of them.
pub const COOKIE_EPOCH: time.Duration = time.seconds(20);

/// Responses one network may send whose cookie holds: this many at once, then so many a second.
pub const ALLOWANCE_BURST: f64 = 16.0;
pub const ALLOWANCE_PER_SECOND: f64 = 8.0;
/// A network looks for its allowance in one row of places.
const ALLOWANCE_ROWS: u64 = 256;
const ALLOWANCE_PLACES: u64 = 4;
/// A v6 network is counted by what a provider gives one customer at the most, 48 bits.
const ALLOWANCE_V6_BYTES: u64 = 6;

/// One-time keys remembered, so that a RESPONSE sent again after its session ended takes no seat.
const SPENT_MAX: u64 = 1024;
/// The places of the table that finds them: twice as many, so that it is half full at the most, and a power of two.
const SPENT_PLACES: u64 = 2 * SPENT_MAX;

const PREMASTER_LABEL := "nya net premaster 1";
const RESPONSE_LABEL := "response";
const KEY_BYTES := exchange.KEY_BYTES;

/// Starts a packet of `kind`.
pub const prefix_write := fn(writer: *mut wire.Writer, kind: Kind, protocol: u32 = PROTOCOL) {
    writer.fixed(protocol);
    writer.byte(meta.enum_value(kind));
};

/// The kind of a handshake packet, `.none` when it is not one of this version.
pub const prefix_read := fn(reader: *mut wire.Reader) -> ?Kind {
    let protocol := reader.fixed(u32);
    let kind := reader.byte();
    if reader.is_broken or protocol != PROTOCOL {
        return .none;
    }
    for known in meta.values(Kind) {
        if meta.enum_value(*known) == kind {
            return .some(*known);
        }
    }
    return .none;
};

/// The protocol of a CONNECT from another version of this transport, which is answered in its own terms.
pub const foreign_connect := fn(packet: Slice(*u8)) -> ?u32 {
    let mut reader: wire.Reader = .{ bytes = packet };
    let protocol := reader.fixed(u32);
    let is_connect := reader.byte() == meta.enum_value(Kind.connect);
    let is_family := protocol != PROTOCOL and (protocol & PROTOCOL_FAMILY) == (PROTOCOL & PROTOCOL_FAMILY);
    return if is_connect and is_family and packet.count >= CONNECT_BYTES { .some(protocol) } else { .none };
};

/// What a host knows about strangers, all of it a fixed size: its secrets for cookies and allowances, the allowances,
/// and the one-time keys that made a session.
pub const Guard := struct {
    cookie_key: HashKey = .{};
    allowance_key: HashKey = .{};
    allowances: Allowance[ALLOWANCE_ROWS * ALLOWANCE_PLACES] = .{};
    spent: container.Ring(Spent, SPENT_MAX) = .{};
    /// The keyed hash of each key of `spent`, in places found by linear probing, 0 for one nobody has. A RESPONSE whose
    /// key is new, as every one of a flood is, is told by one look, and `spent` is read only where a hash matches.
    spent_hashes: u64[SPENT_PLACES] = .{};
};

const Allowance := struct {
    /// The network's hash, 0 for a place nobody has.
    network: u64 = 0;
    used_last: time.Duration = .{};
    bucket: rate.TokenBucket = .{ tokens = ALLOWANCE_BURST, refilled = .{} };
};

const Spent := struct {
    one_time: u8[KEY_BYTES] = .{};
};

const HashKey := secret.Scratch(16);

/// Draws the keys where they stand. Before it every cookie could be foretold.
pub const Guard.draw := fn(guard: *mut Guard) -> Result(void, crypto.Unavailable) {
    secret.entropy_fill(guard.cookie_key.bytes[..])!;
    secret.entropy_fill(guard.allowance_key.bytes[..])!;
};

/// Wipes the keys. The guard holds nothing else to give back.
pub const Guard.wipe := fn(guard: *mut Guard) {
    crypto.wipe(guard.cookie_key.bytes[..]);
    crypto.wipe(guard.allowance_key.bytes[..]);
};

const hashed_under := fn(key: *HashKey, bytes: Slice(*u8)) -> u64 {
    let mut reader: wire.Reader = .{ bytes = key.bytes[..] };
    return hash.siphash(bytes, (reader.fixed(u64), reader.fixed(u64)));
};

/// The sender's network under a key nobody else has, never 0: a v4 address, or what one v6 customer gets.
pub const Guard.network_of := fn(guard: *Guard, from: *net.Address) -> u64 {
    let mut bytes: u8[ADDRESS_BYTES] = .{};
    let mut writer: wire.Writer = .{ bytes = bytes[..] };
    switch from.host {
        case .v4(host): { writer.append(host[..]); };
        case .v6(host): { writer.append(host.bytes[0 .. ALLOWANCE_V6_BYTES]); };
    }
    let hashed := hashed_under(&guard.allowance_key, bytes[0 .. writer.count]);
    return if hashed == 0 { 1 } else { hashed };
};

/// Takes one packet off the allowance of the sender's network. Only for a sender whose cookie holds: it receives there,
/// so nobody spends another's. A network without a place takes the one longest unused in its row, with a full
/// allowance. Many networks at once so get more than their share, but never keep an honest one out.
pub const Guard.allows := fn(guard: *mut Guard, from: *net.Address, now: time.Duration) -> b8 {
    let network := guard.network_of(from);
    let row := network % ALLOWANCE_ROWS * ALLOWANCE_PLACES;
    let mut chosen := row;
    for place in row .. row + ALLOWANCE_PLACES {
        if guard.allowances[place].network == network {
            chosen = place;
            break;
        }
        if guard.allowances[place].used_last < guard.allowances[chosen].used_last {
            chosen = place;
        }
    }
    let allowance := &mut guard.allowances[chosen];
    if allowance.network != network {
        *allowance = .{ network, bucket = .create(ALLOWANCE_BURST, now) };
    }
    allowance.used_last = now;
    return allowance.bucket.take(now, ALLOWANCE_PER_SECOND, ALLOWANCE_BURST);
};

const ADDRESS_BYTES: u64 = 32;

/// How many bytes two addresses have in common from the start, 4 for the same v4 address, 8 for one v6 network of 64
/// bits. None for one of each family.
pub const shared_bytes := fn(left: *net.Host, right: *net.Host) -> u64 {
    return switch (*left, *right) {
        case (.v4(one), .v4(other)): { shared_count(one[..], other[..]) };
        case (.v6(one), .v6(other)): { shared_count(one.bytes[..], other.bytes[..]) };
        case _: { 0 };
    };
};

const shared_count := fn(left: Slice(*u8), right: Slice(*u8)) -> u64 {
    for index in 0 .. left.count {
        if left[index] != right[index] {
            return index;
        }
    }
    return left.count;
};

const Guard.cookie_of := fn(guard: *Guard, from: *net.Address, epoch: u64) -> u64 {
    let mut bytes: u8[ADDRESS_BYTES] = .{};
    let mut writer: wire.Writer = .{ bytes = bytes[..] };
    switch from.host {
        case .v4(host): { writer.append(host[..]); };
        case .v6(host): {
            writer.append(host.bytes[..]);
            writer.fixed(host.zone);
        };
    }
    writer.fixed(from.port);
    writer.fixed(epoch);
    return hashed_under(&guard.cookie_key, bytes[0 .. writer.count]);
};

const epoch_of := fn(now: time.Duration) -> u64 {
    return convert.exact(u64, now.nanoseconds()) / convert.exact(u64, COOKIE_EPOCH.nanoseconds());
};

pub const Guard.cookie := fn(guard: *Guard, from: *net.Address, now: time.Duration) -> u64 {
    return guard.cookie_of(from, epoch_of(now));
};

/// Whether this guard gave `cookie` to that address a short while ago.
pub const Guard.is_cookie := fn(guard: *Guard, from: *net.Address, cookie: u64, now: time.Duration) -> b8 {
    let epoch := epoch_of(now);
    return cookie == guard.cookie_of(from, epoch) or (epoch > 0 and cookie == guard.cookie_of(from, epoch - 1));
};

pub const Guard.is_spent := fn(guard: *Guard, one_time: *identity.PublicKey) -> b8 {
    let hashed := guard.spent_hash(&one_time.bytes);
    let mut place := hashed % SPENT_PLACES;
    while guard.spent_hashes[place] != 0 limit iterations SPENT_PLACES {
        if guard.spent_hashes[place] == hashed {
            return guard.spent_holds(one_time);
        }
        place = (place + 1) % SPENT_PLACES;
    }
    return false;
};

/// Whether `spent` holds the key itself, which a matching hash does not yet say.
const Guard.spent_holds := fn(guard: *Guard, one_time: *identity.PublicKey) -> b8 {
    for spent in guard.spent {
        if spent.one_time == one_time.bytes {
            return true;
        }
    }
    return false;
};

pub const Guard.spend := fn(guard: *mut Guard, one_time: identity.PublicKey) {
    let dropped := guard.spent.push_overwriting(.{ one_time = one_time.bytes });
    if let .some(forgotten) := dropped {
        guard.spent_hash_remove(guard.spent_hash(&forgotten.one_time));
    }
    guard.spent_hash_insert(guard.spent_hash(&one_time.bytes));
};

/// Under the key of the allowances, which nobody else has, so that nobody can make keys that crowd one place.
const Guard.spent_hash := fn(guard: *Guard, one_time: *u8[KEY_BYTES]) -> u64 {
    let hashed := hashed_under(&guard.allowance_key, one_time[..]);
    return if hashed == 0 { 1 } else { hashed };
};

const Guard.spent_hash_insert := fn(guard: *mut Guard, hashed: u64) {
    let mut place := hashed % SPENT_PLACES;
    while guard.spent_hashes[place] != 0 limit iterations SPENT_PLACES {
        place = (place + 1) % SPENT_PLACES;
    }
    guard.spent_hashes[place] = hashed;
};

/// Takes one place of `hashed` out, and moves back the ones behind it that the hole would hide from a look.
const Guard.spent_hash_remove := fn(guard: *mut Guard, hashed: u64) {
    let mut hole := hashed % SPENT_PLACES;
    while guard.spent_hashes[hole] != hashed limit iterations SPENT_PLACES {
        if guard.spent_hashes[hole] == 0 {
            return;
        }
        hole = (hole + 1) % SPENT_PLACES;
    }
    let mut place := (hole + 1) % SPENT_PLACES;
    while guard.spent_hashes[place] != 0 limit iterations SPENT_PLACES {
        let home := guard.spent_hashes[place] % SPENT_PLACES;
        // It stays where its home lies after the hole and up to it, which a look from home reaches without the hole.
        let is_reached := if hole <= place { hole < home and home <= place } else { hole < home or home <= place };
        if not is_reached {
            guard.spent_hashes[hole] = guard.spent_hashes[place];
            hole = place;
        }
        place = (place + 1) % SPENT_PLACES;
    }
    guard.spent_hashes[hole] = 0;
};

/// The public keys both sides see, in the order they are hashed.
pub const Parties := struct {
    host: identity.PublicKey;
    client_one_time: identity.PublicKey;
    /// `identity.NOBODY` for a client that names no identity.
    client: identity.PublicKey = identity.NOBODY;
};

/// Everything a RESPONSE rests on. `hosted` comes of the client's one-time key and the host's identity, `named` of the
/// client's identity and the host's, all zero without one. Only the real host and the real client reach it.
pub const premaster := fn(
    hosted: crypto.Sensitive,
    named: crypto.Sensitive,
    parties: *Parties,
    into: *mut secret.Scratch(KEY_BYTES),
) {
    let mut hashed: secret.Scratch(5 * KEY_BYTES) = .{};
    defer crypto.wipe(hashed.bytes[..]);
    let mut writer: wire.Writer = .{ bytes = hashed.bytes[..] };
    writer.append(hosted.bytes);
    writer.append(named.bytes);
    writer.append(parties.host.bytes[..]);
    writer.append(parties.client_one_time.bytes[..]);
    writer.append(parties.client.bytes[..]);
    crypto_hash.blake2b_fill(into.bytes[..], PREMASTER_LABEL, hashed.bytes[..]);
};

/// The proof a RESPONSE ends in, over all of it before.
pub const response_proof := fn(
    master: *secret.Scratch(KEY_BYTES),
    packet: Slice(*u8),
) -> crypto_hash.Code(PROOF_BYTES) {
    let mut key: secret.Scratch(KEY_BYTES) = .{};
    defer crypto.wipe(key.bytes[..]);
    crypto_hash.blake2b_fill(key.bytes[..], master.bytes[..], RESPONSE_LABEL.bytes());
    return crypto_hash.blake2b_code(PROOF_BYTES, key.bytes[..], packet);
};

/// What the host's one-time key adds: the key of the session, and behind it one for the ACCEPT's proof alone. No two
/// sessions share them, since both one-time keys go into them.
pub const Session := struct {
    keys: secret.Scratch(2 * KEY_BYTES) = .{};
};

pub const Session.key := fn(session: *Session) -> crypto.Sensitive {
    return session.keys.bytes[0 .. KEY_BYTES];
};

/// `one_time` comes of both one-time keys, `named` of the client's identity and the host's one-time key, all zero
/// without an identity. The second is what a thief of the host's identity cannot reach.
pub const Session.derive := fn(
    session: *mut Session,
    master: *secret.Scratch(KEY_BYTES),
    one_time: crypto.Sensitive,
    named: crypto.Sensitive,
    host_one_time: *identity.PublicKey,
) {
    let mut hashed: secret.Scratch(3 * KEY_BYTES) = .{};
    defer crypto.wipe(hashed.bytes[..]);
    let mut writer: wire.Writer = .{ bytes = hashed.bytes[..] };
    writer.append(one_time.bytes);
    writer.append(named.bytes);
    writer.append(host_one_time.bytes[..]);
    crypto_hash.blake2b_fill(session.keys.bytes[..], master.bytes[..], hashed.bytes[..]);
};

pub const Session.wipe := fn(session: *mut Session) {
    crypto.wipe(session.keys.bytes[..]);
};

pub const Session.accept_proof := fn(session: *Session, packet: Slice(*u8)) -> crypto_hash.Code(PROOF_BYTES) {
    return crypto_hash.blake2b_code(PROOF_BYTES, session.keys.bytes[KEY_BYTES..], packet);
};
