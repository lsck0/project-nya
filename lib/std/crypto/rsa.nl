//! RSA with PKCS#1 v1.5 padding and SHA-256, the `RS256` of a JWT. It verifies only; a nya program signs with
//! `std/crypto/signature`. Who issued a token, for whom and until when is still the caller's to check.
scope rsa;

const big_numbers := scope "std/crypto/big_numbers";
const convert := scope "std/convert";
const hash := scope "std/crypto/hash";
const log := scope "std/log";
const meta := scope "std/meta";
const tomcrypt := scope "tomcrypt";

/// A shorter key can be broken, so a signature under one proves nothing.
pub const BITS_MIN: u64 = 2048;
pub const BITS_MAX: u64 = 4096;
const BYTES_MAX: u64 = BITS_MAX / 8;

/// What stands before the digest inside a signature: the DER of "SHA-256, no parameters, 32 bytes follow", RFC 8017,
/// section 9.2.
const DIGEST_HEAD: u8[19] = .{
    0x30,
    0x31,
    0x30,
    0x0D,
    0x06,
    0x09,
    0x60,
    0x86,
    0x48,
    0x01,
    0x65,
    0x03,
    0x04,
    0x02,
    0x01,
    0x05,
    0x00,
    0x04,
    0x20,
};

@opaque
pub const PublicKey := struct {
    modulus: u8[BYTES_MAX];
    modulus_count: u64;
    exponent: u8[8];
    exponent_count: u64;
};

/// From the two numbers a JWKS carries as `n` and `e`, highest byte first, zeroes before them ignored. Refuses a
/// modulus outside `BITS_MIN` to `BITS_MAX` or even, and an exponent that is even, 1 or longer than 8 bytes.
pub const PublicKey.from_numbers := fn(
    modulus: Slice(*u8),
    exponent: Slice(*u8),
) -> Result(PublicKey, union { refused; }) {
    let n := zeroes_skip(modulus);
    let e := zeroes_skip(exponent);
    if n.count == 0 or n.count > BYTES_MAX or e.count == 0 or e.count > 8 {
        return key_refused(n.count);
    }
    let mut bits := n.count * 8;
    let mut mark: u8 = 0x80;
    while (n[0] & mark) == 0 limit iterations 8 {
        bits -= 1;
        mark = mark >> 1;
    }
    let is_one := e.count == 1 and e[0] == 1;
    if bits < BITS_MIN or n[n.count - 1] % 2 == 0 or e[e.count - 1] % 2 == 0 or is_one {
        return key_refused(n.count);
    }
    let mut key := PublicKey.{ modulus = .{}, modulus_count = n.count, exponent = .{}, exponent_count = e.count };
    for index in 0 .. n.count {
        key.modulus[index] = n[index];
    }
    for index in 0 .. e.count {
        key.exponent[index] = e[index];
    }
    return key;
};

const key_refused := fn(count: u64) -> Result(noreturn, union { refused; }) {
    log.debug("RSA refused a public key", .{ modulus_bytes = count });
    return .error(.refused);
};

const zeroes_skip := fn(number: Slice(*u8)) -> Slice(*u8) {
    let mut start: u64 = 0;
    while start < number.count and number[start] == 0 limit none {
        start += 1;
    }
    return number[start..];
};

/// A key loaded once, for a program that checks many signatures under the same few keys: a server that verifies a token
/// of each request against a key set. Loading reads both numbers into big numbers on C's heap, which one check of a
/// signature does not take longer than.
pub const LoadedKey := struct {
    key: tomcrypt.rsa_key;
    /// The bytes of the modulus, which a signature has as well.
    count: u64;
};

pub const LoadedKey.create := fn(key: *PublicKey) -> Result(LoadedKey, union { refused; out_of_memory; }) {
    let mut loaded := LoadedKey.{ key = meta.zero(tomcrypt.rsa_key), count = key.modulus_count };
    big_numbers.accepted(
        tomcrypt.rsa_set_key(
            &key.modulus[0],
            convert.exact(c_ulong, key.modulus_count),
            &key.exponent[0],
            convert.exact(c_ulong, key.exponent_count),
            .none,
            0,
            &mut loaded.key,
        ),
    )!;
    return loaded;
};

/// Gives the key back to C's heap, which `create` took it from.
pub const LoadedKey.destroy := fn(loaded: *mut LoadedKey) {
    tomcrypt.rsa_free(&mut loaded.key);
};

/// Whether the key's holder signed `message`, with the key loaded for each call. The padded digest is worked out here and
/// compared whole, never read out of the signature: reading it is where forgeries got in.
pub const PublicKey.verify := fn(
    key: *PublicKey,
    message: Slice(*u8),
    signed: Slice(*u8),
) -> Result(void, union { refused; out_of_memory; }) {
    // A signature of another length is refused before the key is loaded for it.
    if signed.count != key.modulus_count {
        return signature_refused(message.count, signed.count);
    }
    let mut loaded := LoadedKey.create(key)!;
    defer loaded.destroy();
    return loaded.verify(message, signed);
};

/// As `PublicKey.verify`, under a key that was loaded before.
pub const LoadedKey.verify := fn(
    loaded: *LoadedKey,
    message: Slice(*u8),
    signed: Slice(*u8),
) -> Result(void, union { refused; out_of_memory; }) {
    let count := loaded.count;
    if signed.count != count {
        return signature_refused(message.count, signed.count);
    }
    let mut opened: u8[BYTES_MAX] = .{};
    let mut opened_count := convert.exact(c_ulong, count);
    let answer := big_numbers.accepted(
        tomcrypt.rsa_exptmod(
            signed.start,
            convert.exact(c_ulong, count),
            &mut opened[0],
            &mut opened_count,
            tomcrypt.PK_PUBLIC,
            &loaded.key,
        ),
    );
    if answer is .error(.out_of_memory) {
        return .error(.out_of_memory);
    }
    if answer is .error(_) or opened_count != convert.exact(c_ulong, count) {
        return signature_refused(message.count, signed.count);
    }

    // 0, 1, as many 0xFF as fill the key's length, 0, the head, the digest.
    let digest := hash.sha256(message);
    let digest_start := count - digest.bytes.count;
    let head_start := digest_start - DIGEST_HEAD.count;
    let mut differs: u8 = opened[0] | (opened[1] ^ 1) | opened[head_start - 1];
    for index in 2 .. head_start - 1 {
        differs |= opened[index] ^ 0xFF;
    }
    for index in 0 .. DIGEST_HEAD.count {
        differs |= opened[head_start + index] ^ DIGEST_HEAD[index];
    }
    for index in 0 .. digest.bytes.count {
        differs |= opened[digest_start + index] ^ digest.bytes[index];
    }
    if differs != 0 {
        return signature_refused(message.count, signed.count);
    }
    log.count("crypto.rsa.verify", 1);
};

const signature_refused := fn(
    message_bytes: u64,
    signature_bytes: u64,
) -> Result(noreturn, union { refused; out_of_memory; }) {
    log.count("crypto.rsa.refused", 1);
    log.debug("RS256 refused a signature", .{ message_bytes, signature_bytes });
    return .error(.refused);
};
