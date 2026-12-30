//! As much of CBOR, RFC 8949, as an authenticator sends: integers, byte strings, text, and maps and arrays that state
//! their length. A reader never leaves its bytes, copies nothing, and refuses the forms WebAuthn forbids.
scope cbor;

const convert := scope "std/convert";
const text := scope "std/text";

/// Bytes are not what a reader of them allows. What it was asked for is in the caller's hands.
pub const Malformed := union {
    malformed;
};

/// How deep `skip` follows arrays and maps. An authenticator's answer goes three deep.
const DEPTH_MAX: u64 = 16;

const Major := enum u8 {
    unsigned = 0;
    negative = 1;
    bytes = 2;
    text = 3;
    array = 4;
    map = 5;
    tag = 6;
    simple = 7;
};

const Head := struct {
    major: Major;
    argument: u64;
};

pub const Reader := struct {
    rest: Slice(*u8);
};

pub const Reader.is_done := fn(reader: *Reader) -> b8 {
    return reader.rest.count == 0;
};

const Reader.take := fn(reader: *mut Reader, count: u64) -> Result(Slice(*u8), Malformed) {
    if count > reader.rest.count {
        return .error(.malformed);
    }
    let taken := reader.rest[0 .. count];
    reader.rest = reader.rest[count..];
    return taken;
};

/// The kind of the next value and its number. Lengths left open and the reserved forms are refused, and so is a number
/// written longer than it has to be, since two spellings of one key are two readings of one map.
const Reader.head := fn(reader: *mut Reader) -> Result(Head, Malformed) {
    let first := (reader.take(1)!)[0];
    let .some(major) := Major.from_value(first >> 5) else {
        return .error(.malformed);
    };
    let short := first & 0x1F;
    if short < 24 {
        return Head.{ major, argument = short };
    }
    if short > 27 {
        return .error(.malformed);
    }
    let count := u64.(1) << (short - 24);
    let mut argument: u64 = 0;
    for byte in reader.take(count)! {
        argument = (argument << 8) | *byte;
    }
    let least: u64 = switch short {
        case 24: { 24 };
        case 25: { 256 };
        case 26: { 65536 };
        case _: { 4294967296 };
    };
    // A float's bits stand where a number would, and any of them are its shortest form.
    if major != .simple and argument < least {
        return .error(.malformed);
    }
    return Head.{ major, argument };
};

const Reader.sized := fn(reader: *mut Reader, major: Major) -> Result(u64, Malformed) {
    let head := reader.head()!;
    return if head.major == major { head.argument } else { .error(.malformed) };
};

/// An integer of either sign that fits in an `s64`.
pub const Reader.integer := fn(reader: *mut Reader) -> Result(s64, Malformed) {
    let head := reader.head()!;
    let magnitude := convert.checked(s64, head.argument).or_error(.malformed)!;
    return switch head.major {
        case .unsigned: { magnitude };
        case .negative: { -1 - magnitude };
        case _: { .error(.malformed) };
    };
};

/// A view into the reader's bytes.
pub const Reader.bytes := fn(reader: *mut Reader) -> Result(Slice(*u8), Malformed) {
    return reader.take(reader.sized(.bytes)!)!;
};

pub const Reader.string := fn(reader: *mut Reader) -> Result(String, Malformed) {
    let taken := reader.take(reader.sized(.text)!)!;
    let .value(string) := text.from_utf8(taken) else {
        return .error(.malformed);
    };
    return string;
};

/// How many keys, each followed by its value, come next. It cannot exceed what the bytes left have room for.
pub const Reader.map := fn(reader: *mut Reader) -> Result(u64, Malformed) {
    let count := reader.sized(.map)!;
    return if count <= reader.rest.count / 2 { count } else { .error(.malformed) };
};

/// Steps over one value with everything in it.
pub const Reader.skip := fn(reader: *mut Reader) -> Result(void, Malformed) {
    // Values still to come at each depth. A loop, so hostile nesting meets a bound and not the end of the stack.
    let mut left: u64[DEPTH_MAX] = .{};
    left[0] = 1;
    let mut depth: u64 = 0;
    loop {
        if left[depth] == 0 {
            if depth == 0 {
                return;
            }
            depth -= 1;
            continue;
        }
        left[depth] -= 1;
        let head := reader.head()!;
        let inner: u64 = switch head.major {
            case .unsigned, .negative, .simple: { 0 };
            case .bytes, .text: {
                _ = reader.take(head.argument)!;
                0
            };
            case .tag: { 1 };
            case .array: { reader.fits(head.argument, 1)! };
            case .map: { 2 * reader.fits(head.argument, 2)! };
        };
        if inner > 0 {
            if depth + 1 == DEPTH_MAX {
                return .error(.malformed);
            }
            depth += 1;
            left[depth] = inner;
        }
    }
};

/// Every value takes a byte at least, so a count past the bytes left is a lie, refused before anything loops over it.
const Reader.fits := fn(reader: *Reader, count: u64, bytes_each: u64) -> Result(u64, Malformed) {
    return if count <= reader.rest.count / bytes_each { count } else { .error(.malformed) };
};
