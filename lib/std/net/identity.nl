//! Who a machine is to its peers: an X25519 key pair in a file of its own, and the list of public keys a host lets in.
//! A public key is written as 64 hexadecimal digits, for a server list, an invitation or an allowlist.
//!
//! ```nya
//! let mut own: identity.KeyPair = .{};
//! identity.load_or_create("host.key", &mut own)!;
//! defer own.destroy();
//! log.info("clients pin this key", .{ key = identity.key_text(&own.public) });
//! ```
scope identity;

const crypto := scope "std/crypto";
const exchange := scope "std/crypto/exchange";
const file := scope "std/file";
const hash := scope "std/crypto/hash";
const list := scope "std/list";
const log := scope "std/log";
const meta := scope "std/meta";
const secret := scope "std/crypto/secret";
const text := scope "std/text";
const wire := scope "std/wire";

pub const PublicKey := exchange.PublicKey;
pub const KeyPair := exchange.KeyPair;

/// How many keys an allowlist holds.
pub const ALLOWED_MAX: u64 = 64;

/// The digits of a key in text.
pub const KEY_DIGITS: u64 = exchange.KEY_BYTES * 2;

/// What a peer that names no identity sends in its place.
pub const NOBODY: PublicKey = .{ bytes = .{} };

/// The bits of a key's last byte that count; X25519 ignores the highest.
const LAST_BITS: u8 = 0x7F;
/// The low byte of 2^255 - 19, of which every other byte is full.
const PRIME_LOW: u8 = 0xED;

const HEX_DIGITS := "0123456789abcdef";
const PERMISSIONS_PRIVATE: u16 = 0o600;
const PERMISSIONS_OTHERS: u16 = 0o077;
/// Longer than any key file, so a file with something behind the key shows.
const FILE_BYTES: u64 = 128;

pub const Error := union {
    not_found: file.NotFound;
    failed: file.Failure;
    entropy_unavailable;
};

/// Fills `pair` with the one kept in `path`, made there on the first run. A file that holds no key is replaced, with a
/// warning: its clients then see that the host is not the one they knew, and nobody has to repair it by hand.
pub const load_or_create := fn(
    path: String,
    pair: *mut KeyPair,
    site: meta.Location = meta.caller(),
) -> Result(void, Error) {
    if load(path, pair, site)! {
        return .value(.{});
    }
    pair.draw(site)!;
    defer(.error) pair.destroy(site);
    let mut digits: secret.Scratch(KEY_DIGITS) = .{};
    defer crypto.wipe(digits.bytes[..]);
    digits_write(pair.secret.view().bytes, digits.bytes[..]);
    file.write(path, digits.bytes[..], .{ is_private = true })!;
    log.info("made a new identity", .{ path, key = key_text(&pair.public) });
    return .value(.{});
};

/// Whether there is a file that holds a key, which is then in `pair`.
const load := fn(path: String, pair: *mut KeyPair, site: meta.Location) -> Result(b8, Error) {
    let mut opened := switch file.File.open(path) {
        case .value(stored): { stored };
        case .error(.not_found(_)): { return .value(false); };
        case .error(.failed(reason)): { return .error(.failed(reason)); };
    };
    defer opened.close();
    let mut stored: secret.Scratch(FILE_BYTES) = .{};
    defer crypto.wipe(stored.bytes[..]);
    let mut stored_count := opened.read(stored.bytes[..])!;
    while stored_count > 0 and text.is_space(stored.bytes[stored_count - 1]) limit iterations FILE_BYTES {
        stored_count -= 1;
    }
    let mut held: secret.Scratch(exchange.KEY_BYTES) = .{};
    defer crypto.wipe(held.bytes[..]);
    if not digits_read(stored.bytes[0 .. stored_count], held.bytes[..]) {
        log.warn("the key file holds no key and is replaced", .{ path });
        return .value(false);
    }
    // An older version or a copy may have left the file open to others. The key stays, since clients know it.
    if (opened.information()!.permissions & PERMISSIONS_OTHERS) != 0 {
        log.warn("other users could read the key file", .{ path });
        file.permissions_set(path, PERMISSIONS_PRIVATE)!;
    }
    // The public half is derived, never read, so a file cannot name one that is not its secret's.
    pair.set(held.bytes[..], site);
    return .value(true);
};

/// The key a store's account stands for, where the store's own network already proves who a peer is and no secret of
/// ours is needed: `store` names it, `steam`.
pub const account_key := fn(store: String, account: u64) -> PublicKey {
    let mut named: u8[128] = .{};
    let mut writer: wire.Writer = .{ bytes = named[..] };
    writer.text("nya account 1");
    writer.text(store);
    writer.fixed(account);
    let .some(message) := writer.written() else {
        unreachable(f"a store's name of {store.count} bytes");
    };
    return canonical(.{ bytes = hash.blake2b(exchange.KEY_BYTES, message).bytes });
};

/// The one form of a key among all those X25519 takes for the same: without the bit it ignores and below 2^255 - 19.
/// Keys are compared as bytes, so a list and a ban hold only keys of this form, and a handshake takes no other.
pub const canonical := fn(key: PublicKey) -> PublicKey {
    let mut reduced := key;
    let last := exchange.KEY_BYTES - 1;
    reduced.bytes[last] = reduced.bytes[last] & LAST_BITS;
    if reduced.bytes[last] != LAST_BITS or reduced.bytes[0] < PRIME_LOW {
        return reduced;
    }
    for index in 1 .. last {
        if reduced.bytes[index] != u8.maximum {
            return reduced;
        }
    }
    let low := reduced.bytes[0] - PRIME_LOW;
    reduced.bytes = .{};
    reduced.bytes[0] = low;
    return reduced;
};

pub const is_canonical := fn(key: *PublicKey) -> b8 {
    return canonical(*key).bytes == key.bytes;
};

/// In `context.temporary`.
pub const key_text := fn(key: *PublicKey) -> String {
    return f"{hash.Digest(exchange.KEY_BYTES).{ bytes = key.bytes }}";
};

/// A key from its 64 digits in either case, in its canonical form, and `.none` for anything else.
pub const key_parse := fn(source: String) -> ?PublicKey {
    let mut key := NOBODY;
    return if digits_read(source.bytes(), key.bytes[..]) { .some(canonical(key)) } else { .none };
};

const digits_read := fn(digits: Slice(*u8), into: Slice(*mut u8)) -> b8 {
    if digits.count != into.count * 2 {
        return false;
    }
    for index in 0 .. into.count {
        let .some(high) := text.hex_digit_value(digits[index * 2]) else {
            return false;
        };
        let .some(low) := text.hex_digit_value(digits[index * 2 + 1]) else {
            return false;
        };
        into[index] = (high << 4) | low;
    }
    return true;
};

const digits_write := fn(bytes: Slice(*u8), into: Slice(*mut u8)) {
    let digits := HEX_DIGITS.bytes();
    for index in 0 .. bytes.count {
        into[index * 2] = digits[bytes[index] >> 4];
        into[index * 2 + 1] = digits[bytes[index] & 0x0F];
    }
};

/// Who may join. An empty list lets everyone in until the first entry, or `close`; from then on only its keys, so a
/// list whose last key is removed, or whose only key did not read, lets nobody in rather than everybody.
pub const Allowlist := struct {
    keys: list.Fixed(PublicKey, ALLOWED_MAX) = .{};
    is_closed: b8 = false;
};

pub const Allowlist.close := fn(allowed: *mut Allowlist) {
    allowed.is_closed = true;
};

/// Closes the list even when it has no room for the key.
pub const Allowlist.add := fn(allowed: *mut Allowlist, key: PublicKey) -> Result(void, union { full; }) {
    allowed.close();
    if not allowed.holds(&key) {
        allowed.keys.push(canonical(key))!;
    }
};

/// Whether the key was on the list. A session it already has goes on; `Endpoint.disconnect` ends that.
pub const Allowlist.remove := fn(allowed: *mut Allowlist, key: *PublicKey) -> b8 {
    let sought := canonical(*key);
    for index in 0 .. allowed.keys.count {
        if allowed.keys[index].bytes == sought.bytes {
            _ = allowed.keys.remove_swap(index);
            return true;
        }
    }
    return false;
};

/// A closed list never lets in a peer without an identity.
pub const Allowlist.admits := fn(allowed: *Allowlist, key: *PublicKey) -> b8 {
    return not allowed.is_closed or (key.bytes != NOBODY.bytes and allowed.holds(key));
};

const Allowlist.holds := fn(allowed: *Allowlist, key: *PublicKey) -> b8 {
    let sought := canonical(*key);
    for held in allowed.keys.view() {
        if held.bytes == sought.bytes {
            return true;
        }
    }
    return false;
};
