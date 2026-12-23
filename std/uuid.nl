//! Names for things that no two makers give twice as long as their generators have different seeds, RFC 9562.
//!
//! ```nya
//! let id := uuid.create_v7(&mut context.random);
//! log.info("order placed", .{ id }); // id=019b4c1e-7a00-7d3c-8f21-5b6a0c9e4d17
//! ```
//!
//! Both kinds draw from a generator, so a run repeats its ids with its seed, and two runs given one seed, `-seed`, give
//! the same ids of version 4. The seed stands in every crash report, so an id is no secret either: a token that must
//! not be guessed comes from `context.entropy`.
scope uuid;

const .{ convert, io, random, text, time } := scope "std";
const error := scope "std/error";

const DIGITS := "0123456789abcdef";

const UNEXPECTED_LENGTH := "32 hexadecimal digits, or 36 characters with hyphens at 8, 13, 18 and 23";

/// Its bytes in the order they are written, so ids in order of `compare` are in order of their text, and those of
/// `create_v7` in order of their time.
pub const Uuid := struct {
    bytes: u8[16] = .{};
};

/// All zeros, which neither kind ever gives.
pub const NIL: Uuid = .{};

pub const Uuid.compare := Ordered.lexicographic(Uuid);

/// 122 random bits.
pub const create_v4 := fn(generator: *mut random.Generator) -> Uuid {
    let mut id: Uuid = .{};
    generator.fill(id.bytes[..]);
    return id.marked(4);
};

/// The millisecond, then 74 random bits: the one for a database key, since new rows land together at an index's end.
/// Two of one millisecond stand in any order. Traps before 1970 and from the year 10889 on.
pub const create_v7 := fn(generator: *mut random.Generator, created: time.Instant = context.clock.now()) -> Uuid
requires created.count >= 0
{
    let milliseconds := convert.exact(u64, (created - time.EPOCH).nanoseconds()) / 1_000_000;
    let mut id: Uuid = .{};
    for index in u64.(0) .. 6 {
        id.bytes[index] = convert.truncate(u8, milliseconds >> (40 - 8 * index));
    }
    generator.fill(id.bytes[6..]);
    return id.marked(7);
};

/// The version and the variant, which every id of the RFC carries at these places.
const Uuid.marked := fn(id: Uuid, version: u8) -> Uuid {
    let mut result := id;
    result.bytes[6] = (version << 4) | (id.bytes[6] & 0x0F);
    result.bytes[8] = 0x80 | (id.bytes[8] & 0x3F);
    return result;
};

/// 4 or 7 for an id made here, another digit for another maker's.
pub const Uuid.version := fn(id: Uuid) -> u8 {
    return id.bytes[6] >> 4;
};

/// When a version 7 id was made, to the millisecond, `.none` for a time past what an `Instant` holds, the year 2262:
/// whoever wrote the id chose its 48 bits, which reach the year 10889.
pub const Uuid.created := fn(id: Uuid) -> ?time.Instant {
    if id.version() != 7 {
        return .none;
    }
    let mut milliseconds: s64 = 0;
    for index in u64.(0) .. 6 {
        milliseconds = milliseconds * 256 + id.bytes[index];
    }
    if milliseconds > s64.maximum / 1_000_000 {
        return .none;
    }
    return time.EPOCH.add_checked(time.milliseconds(milliseconds));
};

/// Reads the form `format` writes, in either case, and the same digits without hyphens. Any version is taken.
pub const Uuid.parse := fn(source: String) -> Result(Uuid, text.Unexpected) {
    let characters := source.bytes();
    if characters.count != 32 and characters.count != 36 {
        return .error(.{ offset = characters.count, expected = UNEXPECTED_LENGTH });
    }
    let mut id: Uuid = .{};
    let mut digits: u64 = 0;
    for offset in 0 .. characters.count {
        let is_hyphen_place := offset == 8 or offset == 13 or offset == 18 or offset == 23;
        if characters.count == 36 and is_hyphen_place {
            if characters[offset] != '-' {
                return .error(.{ offset, expected = "a hyphen" });
            }
            continue;
        }
        let .some(value) := text.hex_digit_value(characters[offset]) else {
            return .error(.{ offset, expected = "a hexadecimal digit" });
        };
        id.bytes[digits / 2] = (id.bytes[digits / 2] << 4) | value;
        digits += 1;
    }
    return .value(id);
};

/// `550e8400-e29b-41d4-a716-446655440000`.
pub const Uuid.format := fn(id: *Uuid, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    for index in u64.(0) .. 16 {
        if index == 4 or index == 6 or index == 8 or index == 10 {
            out.write("-")!;
        }
        let byte: u64 = id.bytes[index];
        out.write(DIGITS[byte >> 4 .. (byte >> 4) + 1])!;
        out.write(DIGITS[(byte & 0x0F) .. (byte & 0x0F) + 1])!;
    }
};
