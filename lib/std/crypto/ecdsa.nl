//! ECDSA over P-256 with SHA-256, the `ES256` of a JWT, an `id_token` or a passkey. It verifies only: one bad random
//! number in an ECDSA signature gives the key away, so a nya program signs with `std/crypto/signature`. Who issued a
//! token, for whom and until when is still the caller's to check.
scope ecdsa;

const big_numbers := scope "std/crypto/big_numbers";
const convert := scope "std/convert";
const hash := scope "std/crypto/hash";
const library := scope "std/crypto/library";
const log := scope "std/log";
const meta := scope "std/meta";
const tomcrypt := scope "tomcrypt";

pub const COORDINATE_BYTES: u64 = 32;
pub const SIGNATURE_BYTES: u64 = 2 * COORDINATE_BYTES;

/// A point known to lie on the curve, its coordinates highest byte first, as a JWKS carries `x` and `y`.
@opaque
pub const PublicKey := struct {
    /// 4, then both coordinates, the uncompressed form of X9.62.
    point: u8[1 + 2 * COORDINATE_BYTES];
};

/// `r` then `s`, each filled up to 32 bytes, the form of a JWS. Another signature with the same meaning is easily made
/// of one, so never tell two uses apart by a signature's bytes.
pub const Signature := struct {
    bytes: u8[SIGNATURE_BYTES];
};

/// Refuses a point off the curve, a coordinate past the field and infinity, without which a key is not one.
pub const PublicKey.from_coordinates := fn(
    x: Slice(*u8),
    y: Slice(*u8),
) -> Result(PublicKey, union { refused; out_of_memory; }) {
    if x.count != COORDINATE_BYTES or y.count != COORDINATE_BYTES {
        return .error(.refused);
    }
    let mut key := PublicKey.{ point = .{} };
    key.point[0] = 4;
    for index in 0 .. COORDINATE_BYTES {
        key.point[1 + index] = x[index];
        key.point[1 + COORDINATE_BYTES + index] = y[index];
    }
    let mut loaded := meta.zero(tomcrypt.ecc_key);
    key.load(&mut loaded)!;
    tomcrypt.ecc_free(&mut loaded);
    return key;
};

/// The key as LibTomCrypt holds it, on C's heap, so that `PublicKey` owns nothing: `PublicKey.verify` loads it for the one
/// use, and a `LoadedKey` keeps it for many. On a failure there is nothing to free.
const PublicKey.load := fn(
    key: *PublicKey,
    loaded: *mut tomcrypt.ecc_key,
) -> Result(void, union { refused; out_of_memory; }) {
    let mut curve: ?*tomcrypt.ltc_ecc_curve = .none;
    library.done(tomcrypt.ecc_find_curve("SECP256R1", &mut curve));
    let .some(found) := curve else {
        unreachable("a curve that was found is set");
    };
    big_numbers.accepted(tomcrypt.ecc_set_curve(found, loaded))!;
    // This frees the key itself when it refuses the point.
    big_numbers.accepted(
        tomcrypt.ecc_set_key(&key.point[0], convert.exact(c_ulong, key.point.count), tomcrypt.PK_PUBLIC, loaded),
    )!;
};

/// A key loaded once, for a program that checks many signatures under the same few keys: a server that verifies a token
/// of each request against a key set. Loading parses the point into big numbers on C's heap and checks that it is on the
/// curve, which a check of one signature does not take longer than.
pub const LoadedKey := struct {
    key: tomcrypt.ecc_key;
};

pub const LoadedKey.create := fn(key: *PublicKey) -> Result(LoadedKey, union { refused; out_of_memory; }) {
    let mut loaded := LoadedKey.{ key = meta.zero(tomcrypt.ecc_key) };
    key.load(&mut loaded.key)!;
    return loaded;
};

/// Gives the key back to C's heap, which `create` took it from.
pub const LoadedKey.destroy := fn(loaded: *mut LoadedKey) {
    tomcrypt.ecc_free(&mut loaded.key);
};

/// Whether the key's holder signed `message`, with the key loaded for each call.
pub const PublicKey.verify := fn(
    key: *PublicKey,
    message: Slice(*u8),
    signed: *Signature,
) -> Result(void, union { refused; out_of_memory; }) {
    let mut loaded := LoadedKey.create(key)!;
    defer loaded.destroy();
    return loaded.verify(message, signed);
};

/// Whether the key's holder signed `message`.
pub const LoadedKey.verify := fn(
    loaded: *LoadedKey,
    message: Slice(*u8),
    signed: *Signature,
) -> Result(void, union { refused; out_of_memory; }) {
    let digest := hash.sha256(message);
    let mut options := meta.zero(tomcrypt.ltc_ecc_sig_opts);
    options.type = tomcrypt.LTC_ECCSIG_RFC7518;
    let mut is_valid: c_int = 0;
    let answer := big_numbers.accepted(
        tomcrypt.ecc_verify_hash_v2(
            &signed.bytes[0],
            convert.exact(c_ulong, SIGNATURE_BYTES),
            &digest.bytes[0],
            convert.exact(c_ulong, digest.bytes.count),
            &mut options,
            &mut is_valid,
            &loaded.key,
        ),
    );
    if answer is .error(.out_of_memory) {
        return .error(.out_of_memory);
    }
    if answer is .error(_) or is_valid != 1 {
        log.count("crypto.ecdsa.refused", 1);
        log.debug("ES256 refused a signature", .{ message_bytes = message.count });
        return .error(.refused);
    }
    log.count("crypto.ecdsa.verify", 1);
};

/// Unwraps the DER form X.509 and passkeys carry. Strict: a number that is negative, padded or too wide, a wrong length
/// and a byte left over are refused, so one signature has one DER spelling.
pub const Signature.from_der := fn(der: Slice(*u8)) -> Result(Signature, union { malformed; }) {
    // A sequence head and two numbers of up to 33 bytes, each with its head, never need DER's long lengths.
    if der.count < 8 or der.count > 72 or der[0] != 0x30 or u64.(der[1]) != der.count - 2 {
        return .error(.malformed);
    }
    let mut signed := Signature.{ bytes = .{} };
    let rest := number_read(der[2..], signed.bytes[0 .. COORDINATE_BYTES])!;
    let end := number_read(rest, signed.bytes[COORDINATE_BYTES..])!;
    if end.count != 0 {
        return .error(.malformed);
    }
    return signed;
};

/// Writes the DER integer `source` opens with to the right end of `into`, and gives what follows it.
const number_read := fn(source: Slice(*u8), into: Slice(*mut u8)) -> Result(Slice(*u8), union { malformed; }) {
    if source.count < 3 or source[0] != 0x02 {
        return .error(.malformed);
    }
    let count := u64.(source[1]);
    if count == 0 or count > COORDINATE_BYTES + 1 or count > source.count - 2 {
        return .error(.malformed);
    }
    let digits := source[2 .. 2 + count];
    let is_negative := digits[0] >= 0x80;
    let is_padded := count > 1 and digits[0] == 0 and digits[1] < 0x80;
    if is_negative or is_padded {
        return .error(.malformed);
    }
    let value := if count > 1 and digits[0] == 0 { digits[1..] } else { digits };
    if value.count > COORDINATE_BYTES {
        return .error(.malformed);
    }
    for index in 0 .. value.count {
        into[COORDINATE_BYTES - value.count + index] = value[index];
    }
    return source[2 + count..];
};
