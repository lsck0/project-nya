//! The two text forms secrets travel in: base32 for a person to type, base64url for a token. Every character is worked
//! out by arithmetic, so neither a branch nor a table's cache line tells which one it was; only lengths, and the place
//! of a character outside the alphabet, show in the time. Each value has one spelling, and `decode` refuses every
//! other. What the text holds is as secret as the bytes were. For public bytes, `std/encoding`.
scope encoding;

const arena := scope "std/arena";
const convert := scope "std/convert";
const secrets := scope "std/crypto/secret";

pub const DecodeError := union {
    /// Where the text stops being an encoding, in bytes from its start.
    malformed: u64;
    out_of_memory;
};

const BASE32_GROUP_BYTES: u64 = 5;
const BASE32_GROUP_CHARACTERS: u64 = 8;
const INVALID: u32 = 64;

/// 1 where `value` is below `bound`, both below 2^31.
const is_below := fn(value: u32, bound: u32) -> u32 {
    return (value -% bound) >> 31;
};

const is_from := fn(value: u32, bound: u32) -> u32 {
    return 1 - is_below(value, bound);
};

/// Every bit set where `code` is one of the `count` characters from `first`, none elsewhere.
const mask_of := fn(code: u32, first: u32, count: u32) -> u32 {
    return 0 -% (is_from(code, first) & is_below(code, first + count));
};

/// RFC 4648 section 6: `A` to `Z`, then `2` to `7`.
const base32_character := fn(value: u32) -> u8 {
    return convert.truncate(u8, 'A' + value - is_from(value, 26) * ('A' + 26 - '2'));
};

const base32_value := fn(character: u8) -> u32 {
    let code := u32.(character);
    let letters := mask_of(code, 'A', 26);
    let digits := mask_of(code, '2', 6);
    return (letters & (code -% 'A')) | (digits & (code -% '2' +% 26)) | (~(letters | digits) & INVALID);
};

/// RFC 4648 section 5: `A` to `Z`, `a` to `z`, `0` to `9`, `-`, `_`.
const base64url_character := fn(value: u32) -> u8 {
    let mut code: u32 = 'A' + value;
    code += is_from(value, 26) * ('a' - 'A' - 26);
    code -= is_from(value, 52) * ('a' + 26 - '0');
    code -= is_from(value, 62) * ('0' + 10 - '-');
    code += is_from(value, 63) * ('_' - '-' - 1);
    return convert.truncate(u8, code);
};

const base64url_value := fn(character: u8) -> u32 {
    let code := u32.(character);
    let upper := mask_of(code, 'A', 26);
    let lower := mask_of(code, 'a', 26);
    let digits := mask_of(code, '0', 10);
    let dash := mask_of(code, '-', 1);
    let underscore := mask_of(code, '_', 1);
    let known := upper | lower | digits | dash | underscore;
    return (upper & (code -% 'A')) | (lower & (code -% 'a' +% 26)) | (digits & (code -% '0' +% 52)) | (dash & 62) |
        (underscore & 63) | (~known & INVALID);
};

/// Padded with `=` to whole groups of eight.
pub const base32_encode := fn(
    source: secrets.Sensitive,
    memory: *mut arena.Arena,
) -> Result(String, arena.OutOfMemory) {
    let bytes := source.bytes;
    let groups := (bytes.count + BASE32_GROUP_BYTES - 1) / BASE32_GROUP_BYTES;
    let written := memory.push_uninitialized(u8, groups * BASE32_GROUP_CHARACTERS)!;
    for group in 0 .. groups {
        let start := group * BASE32_GROUP_BYTES;
        let left := bytes.count - start;
        let taken := if left < BASE32_GROUP_BYTES { left } else { BASE32_GROUP_BYTES };
        let mut bits: secrets.Scratch(8) = .{};
        defer secrets.wipe(bits.bytes[..]);
        // Five bits to each of eight places, a short group filled with zeroes on its right.
        for index in 0 .. BASE32_GROUP_CHARACTERS {
            let first := index * 5;
            let high := if first / 8 < taken { bytes[start + first / 8] } else { 0 };
            let low := if first / 8 + 1 < taken { bytes[start + first / 8 + 1] } else { 0 };
            let pair := (u32.(high) << 8) | u32.(low);
            bits.bytes[index] = convert.truncate(u8, (pair >> (11 - first % 8)) & 0x1F);
        }
        let characters := (taken * 8 + 4) / 5;
        for index in 0 .. BASE32_GROUP_CHARACTERS {
            written[group * BASE32_GROUP_CHARACTERS + index] =
                if index < characters { base32_character(bits.bytes[index]) } else { '=' };
        }
    }
    return String.{ start = written.start, count = written.count };
};

/// The bytes, which the caller wipes. Whole padded groups in capitals alone; a last character may not carry a bit that
/// belongs to no byte.
pub const base32_decode := fn(
    encoded: secrets.Sensitive,
    memory: *mut arena.Arena,
) -> Result(Slice(*mut u8), DecodeError) {
    let source := encoded.bytes;
    let mut count: u64 = 0;
    while count < source.count and source[count] != '=' limit none {
        count += 1;
    }
    for index in count .. source.count {
        if source[index] != '=' {
            return .error(.malformed(index));
        }
    }
    let last_count := count % BASE32_GROUP_CHARACTERS;
    let is_tail := last_count == 0 or last_count == 2 or last_count == 4 or last_count == 5 or last_count == 7;
    let is_whole := source.count % BASE32_GROUP_CHARACTERS == 0 and source.count - count < BASE32_GROUP_CHARACTERS;
    if not is_tail or not is_whole {
        return .error(.malformed(count));
    }
    return decode(source[0 .. count], 5, base32_value, memory);
};

/// Without padding, as a URL, a header and a cookie take it.
pub const base64url_encode := fn(
    source: secrets.Sensitive,
    memory: *mut arena.Arena,
) -> Result(String, arena.OutOfMemory) {
    let bytes := source.bytes;
    let count := (bytes.count * 8 + 5) / 6;
    let written := memory.push_uninitialized(u8, count)!;
    for index in 0 .. count {
        let first := index * 6;
        let high := bytes[first / 8];
        let low := if first / 8 + 1 < bytes.count { bytes[first / 8 + 1] } else { 0 };
        let pair := (u32.(high) << 8) | u32.(low);
        written[index] = base64url_character((pair >> (10 - first % 8)) & 0x3F);
    }
    return String.{ start = written.start, count };
};

/// The bytes, which the caller wipes. Padding is refused, as is a last character that carries a bit of no byte.
pub const base64url_decode := fn(
    encoded: secrets.Sensitive,
    memory: *mut arena.Arena,
) -> Result(Slice(*mut u8), DecodeError) {
    let source := encoded.bytes;
    if source.count % 4 == 1 {
        return .error(.malformed(source.count));
    }
    return decode(source, 6, base64url_value, memory);
};

/// Characters of `width` bits each into the whole bytes they hold. Everything is checked before a byte is written.
const decode := fn(
    source: Slice(*u8),
    width: u64,
    $value_of: fn(character: u8) -> u32,
    memory: *mut arena.Arena,
) -> Result(Slice(*mut u8), DecodeError) {
    for index in 0 .. source.count {
        // A branch, but only on a refusal, whose place the error names anyway.
        if value_of(source[index]) == INVALID {
            return .error(.malformed(index));
        }
    }
    let count := source.count * width / 8;
    if source.count > 0 {
        let spare := u32.(1) << convert.truncate(u32, source.count * width - count * 8);
        if (value_of(source[source.count - 1]) & (spare - 1)) != 0 {
            return .error(.malformed(source.count - 1));
        }
    }

    let decoded := memory.push_uninitialized(u8, count)!;
    let mut pending: secrets.Scratch(1) = .{};
    defer secrets.wipe(pending.bytes[..]);
    let mut pending_bits: u64 = 0;
    let mut written: u64 = 0;
    for index in 0 .. source.count {
        let value := value_of(source[index]);
        let bits := (u32.(pending.bytes[0]) << convert.truncate(u32, width)) | value;
        pending_bits += width;
        if pending_bits >= 8 {
            pending_bits -= 8;
            decoded[written] = convert.truncate(u8, bits >> convert.truncate(u32, pending_bits));
            written += 1;
        }
        // Never more than seven bits wait, so one byte holds them.
        pending.bytes[0] = convert.truncate(u8, bits & ((u32.(1) << convert.truncate(u32, pending_bits)) - 1));
    }
    return decoded;
};
