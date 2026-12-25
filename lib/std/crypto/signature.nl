//! Ed25519, RFC 8032: whoever holds the public key can tell that the secret one's holder wrote a message.
scope signature;

const log := scope "std/log";
const meta := scope "std/meta";
const monocypher := scope "monocypher";
const secrets := scope "std/crypto/secret";

pub const SEED_BYTES: u64 = 32;
pub const PUBLIC_KEY_BYTES: u64 = 32;
pub const SIGNATURE_BYTES: u64 = 64;
const SECRET_BYTES: u64 = 64;

pub const PublicKey := struct {
    bytes: u8[PUBLIC_KEY_BYTES];
};

pub const Signature := struct {
    bytes: u8[SIGNATURE_BYTES];
};

/// None until `draw` or `set` fills it where it stands.
pub const KeyPair := struct {
    /// The seed and the public key, as Monocypher signs with them.
    secret: secrets.Secret(SECRET_BYTES) = .{};
    public: PublicKey = .{ bytes = .{} };
};

pub const Refused := union {
    /// Another key, another message or another signature; which one cannot be told.
    refused;
    /// A public key under which a signature of nothing verifies for any message.
    weak_key;
};

pub const KeyPair.draw := fn(
    pair: *mut KeyPair,
    site: meta.Location = meta.caller(),
) -> Result(void, secrets.Unavailable) {
    let mut seed: secrets.Scratch(SEED_BYTES) = .{};
    defer secrets.wipe(seed.bytes[..]);
    secrets.entropy_fill(seed.bytes[..])!;
    pair.set(seed.bytes[..], site);
};

/// The seed is the whole secret: the same one always gives the same pair, so it is what a program stores.
pub const KeyPair.set := fn(pair: *mut KeyPair, seed: secrets.Sensitive, site: meta.Location = meta.caller()) {
    if seed.bytes.count != SEED_BYTES {
        meta.trap(.bounds, f"an ed25519 seed has {SEED_BYTES} bytes, not {seed.bytes.count}");
    }
    // Monocypher wipes the seed it is given, and the caller's is still the caller's.
    let mut copy: secrets.Scratch(SEED_BYTES) = .{};
    defer secrets.wipe(copy.bytes[..]);
    for index in 0 .. SEED_BYTES {
        copy.bytes[index] = seed.bytes[index];
    }
    let mut both: secrets.Scratch(SECRET_BYTES) = .{};
    defer secrets.wipe(both.bytes[..]);
    monocypher.crypto_ed25519_key_pair(&mut both.bytes[0], &mut pair.public.bytes[0], &mut copy.bytes[0]);
    pair.secret.set("ed25519 key", both.bytes[..], site);
    log.count("crypto.signature.pair", 1);
};

pub const KeyPair.seed := fn(pair: *KeyPair) -> secrets.Sensitive {
    return pair.secret.view().bytes[0 .. SEED_BYTES];
};

#resource.Release
pub const KeyPair.destroy := fn(pair: *mut KeyPair, site: meta.Location = meta.caller()) {
    pair.secret.destroy(site);
};

pub const KeyPair.sign := fn(pair: *KeyPair, message: Slice(*u8)) -> Signature {
    let mut made := Signature.{ bytes = .{} };
    monocypher.crypto_ed25519_sign(&mut made.bytes[0], pair.secret.view().bytes.start, message.start, message.count);
    log.count("crypto.signature.sign", 1);
    return made;
};

pub const PublicKey.verify := fn(key: *PublicKey, message: Slice(*u8), signed: *Signature) -> Result(void, Refused) {
    if key.is_small_order() {
        log.count("crypto.signature.refused", 1);
        log.warn("ed25519 refused a public key of small order");
        return .error(.weak_key);
    }
    let answer := monocypher.crypto_ed25519_check(&signed.bytes[0], &key.bytes[0], message.start, message.count);
    if answer != 0 {
        log.count("crypto.signature.refused", 1);
        log.debug("ed25519 refused a signature", .{ message_bytes = message.count });
        return .error(.refused);
    }
    log.count("crypto.signature.verify", 1);
};

/// The words of each encoding of a point of small order, as the lowest byte first reads, with the sign bit left out. The
/// eight points are y = 0 (two of them, of order 4), 1 (order 1), -1 (order 2) and two values of y that each belong to
/// two points of order 8; a y is also written as p and p + 1 for 0 and 1, which a decoder takes in as they are.
const SMALL_ORDER_WORDS: u64[28] = .{
    0xB027B2C28F95E826,
    0xF098EFF289F4C345,
    0x3933C6D305ACDFD5,
    0x05FC536D880238B1,
    0x4FD84D3D706A17C7,
    0x0F67100D760B3CBA,
    0xC6CC392CFA53202A,
    0x7A03AC9277FDC74E,
    0x0000000000000000,
    0x0000000000000000,
    0x0000000000000000,
    0x0000000000000000,
    0x0000000000000001,
    0x0000000000000000,
    0x0000000000000000,
    0x0000000000000000,
    0xFFFFFFFFFFFFFFEC,
    0xFFFFFFFFFFFFFFFF,
    0xFFFFFFFFFFFFFFFF,
    0x7FFFFFFFFFFFFFFF,
    0xFFFFFFFFFFFFFFED,
    0xFFFFFFFFFFFFFFFF,
    0xFFFFFFFFFFFFFFFF,
    0x7FFFFFFFFFFFFFFF,
    0xFFFFFFFFFFFFFFEE,
    0xFFFFFFFFFFFFFFFF,
    0xFFFFFFFFFFFFFFFF,
    0x7FFFFFFFFFFFFFFF,
};

const SMALL_ORDER_COUNT: u64 = 7;
const WORD_BYTES: u64 = 8;
const WORDS_PER_KEY: u64 = PUBLIC_KEY_BYTES / WORD_BYTES;

/// A key is public, so it is looked up in the table of the encodings of small order, and no secret depends on how long
/// that takes. A key that is no point at all is not told apart here, since the check of the signature refuses it.
const PublicKey.is_small_order := fn(key: *PublicKey) -> b8 {
    let mut words := u64[WORDS_PER_KEY].{};
    for word in 0 .. WORDS_PER_KEY {
        for index in 0 .. WORD_BYTES {
            words[word] |= u64.(key.bytes[word * WORD_BYTES + index]) << (8 * index);
        }
    }
    // The highest bit of the last byte says which of two points of one y is meant, and the small ones come in pairs.
    words[WORDS_PER_KEY - 1] &= 0x7FFFFFFFFFFFFFFF;
    for entry in 0 .. SMALL_ORDER_COUNT {
        let start := entry * WORDS_PER_KEY;
        let mut differs: u64 = 0;
        for word in 0 .. WORDS_PER_KEY {
            differs |= SMALL_ORDER_WORDS[start + word] ^ words[word];
        }
        if differs == 0 {
            return true;
        }
    }
    return false;
};
