//! Bytes as printable text and back: base64 as RFC 4648 section 4 has it, and hexadecimal.
scope encoding;

const arena := scope "std/arena";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";

const BASE64_DIGITS := "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const HEX_DIGITS := "0123456789abcdef";

const GROUP_BYTES := 3;
const GROUP_DIGITS := 4;

pub const DecodeError := union {
    /// Its offset is the text's length where the text ends in the middle of a byte.
    malformed: text.Unexpected;
    out_of_memory;
};

/// Every byte in `ascii` was taken from a digit table, so it is valid UTF-8.
const string_of := fn(ascii: Slice(*u8)) -> String {
    return .{ start = ascii.start, count = ascii.count };
};

/// Always padded to whole groups of four.
pub const base64_encode := fn(
    memory: *mut arena.Arena,
    bytes: Slice(*u8),
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory) {
    let group_count := math.div_ceil(bytes.count, GROUP_BYTES);
    let encoded := memory.push_uninitialized(u8, group_count * GROUP_DIGITS, site)!;
    base64_encode_into(encoded, bytes);
    return string_of(encoded);
};

/// The padded digits of `bytes` written over `out`, which holds exactly `div_ceil(bytes.count, 3) * 4` of them, for a
/// caller that has room of its own, such as a buffer's storage. The two runs do not overlap.
pub const base64_encode_into := fn(out: Slice(*mut u8), bytes: Slice(*u8)) {
    let digits := BASE64_DIGITS.bytes();
    let group_count := math.div_ceil(bytes.count, GROUP_BYTES);
    assert out.count == group_count * GROUP_DIGITS;
    for group in 0 .. group_count {
        let source := bytes[group * GROUP_BYTES .. math.min(bytes.count, (group + 1) * GROUP_BYTES)];
        let mut packed: u32 = 0;
        for index in 0 .. source.count {
            packed |= u32.(source[index]) << (16 - 8 * index);
        }
        for index in 0 .. u64.(GROUP_DIGITS) {
            // A group of n bytes fills n + 1 digits.
            let digit: u8 = if index <= source.count { digits[(packed >> (18 - 6 * index)) & 0x3F] } else { '=' };
            out[group * GROUP_DIGITS + index] = digit;
        }
    }
};

const base64_digit_value := fn(digit: u8) -> ?u8 {
    return switch digit {
        case 'A' ..= 'Z': { digit - 'A' };
        case 'a' ..= 'z': { digit - 'a' + 26 };
        case '0' ..= '9': { digit - '0' + 52 };
        case '+': { 62 };
        case '/': { 63 };
        case _: { .none };
    };
};

/// Padding may be left out, but where it stands it closes a whole group. The bits a short last group leaves unused have
/// to be zero, so every value has one spelling with padding and one without.
pub const base64_decode := fn(
    memory: *mut arena.Arena,
    encoded: String,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*u8), DecodeError) {
    let source := encoded.bytes();
    let mut digit_count := source.count;
    while digit_count > 0 and source[digit_count - 1] == '=' limit iterations source.count {
        digit_count -= 1;
    }
    let padding := source.count - digit_count;
    if padding > 2 or (padding > 0 and source.count % GROUP_DIGITS != 0) {
        return .error(.malformed(.{ offset = digit_count, expected = "padding only to close a group of four" }));
    }
    for index in 0 .. digit_count {
        if base64_digit_value(source[index]) is .none {
            return .error(.malformed(.{ offset = index, expected = "a base64 digit, A to Z, a to z, 0 to 9, + or /" }));
        }
    }
    let digits_last := digit_count % GROUP_DIGITS;
    if digits_last == 1 {
        return .error(.malformed(.{ offset = digit_count, expected = "a second digit in the last group" }));
    }

    let decoded := memory.push_uninitialized(u8, digit_count * GROUP_BYTES / GROUP_DIGITS, site)!;
    let mut pending: u32 = 0;
    let mut pending_bits: u32 = 0;
    let mut written: u64 = 0;
    for index in 0 .. digit_count {
        pending = (pending << 6) | base64_digit_value(source[index]).or(0);
        pending_bits += 6;
        if pending_bits >= 8 {
            pending_bits -= 8;
            decoded[written] = convert.truncate(u8, pending >> pending_bits);
            pending &= (u32.(1) << pending_bits) - 1;
            written += 1;
        }
    }
    if pending != 0 {
        return .error(.malformed(.{ offset = digit_count - 1, expected = "a last digit whose unused bits are zero" }));
    }
    return decoded[..];
};

/// Two lowercase digits a byte.
pub const hex_encode := fn(
    memory: *mut arena.Arena,
    bytes: Slice(*u8),
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory) {
    let digits := HEX_DIGITS.bytes();
    let encoded := memory.push_uninitialized(u8, bytes.count * 2, site)!;
    for index in 0 .. bytes.count {
        encoded[index * 2] = digits[bytes[index] >> 4];
        encoded[index * 2 + 1] = digits[bytes[index] & 0x0F];
    }
    return string_of(encoded);
};

/// Digits of either case, two a byte.
pub const hex_decode := fn(
    memory: *mut arena.Arena,
    encoded: String,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*u8), DecodeError) {
    let source := encoded.bytes();
    for index in 0 .. source.count {
        if text.hex_digit_value(source[index]) is .none {
            return .error(.malformed(.{ offset = index, expected = "a hexadecimal digit" }));
        }
    }
    if source.count % 2 != 0 {
        return .error(.malformed(.{ offset = source.count, expected = "a second digit for the last byte" }));
    }
    let decoded := memory.push_uninitialized(u8, source.count / 2, site)!;
    for index in 0 .. decoded.count {
        let high := text.hex_digit_value(source[index * 2]).or(0);
        let low := text.hex_digit_value(source[index * 2 + 1]).or(0);
        decoded[index] = (high << 4) | low;
    }
    return decoded[..];
};
