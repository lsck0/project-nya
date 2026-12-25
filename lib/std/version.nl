//! A version of three numbers, and whether one serves where another was asked for.
//!
//! ```nya
//! let wanted := version.parse("1.4.0")!;
//! if not version.parse(found)!.serves(wanted) {
//!     return .error(.too_old);
//! }
//! ```
scope version;

const error := scope "std/error";
const io := scope "std/io";
const text := scope "std/text";

/// The most digits one number has.
const DIGITS_MAX: u64 = 9;

pub const Version := struct {
    major: u32 = 0;
    minor: u32 = 0;
    patch: u32 = 0;
};

pub const ParseError := union {
    /// Not three numbers joined by dots, a sign or a suffix included.
    malformed;
    /// A number of more than nine digits.
    too_long;
};

pub const parse := fn(source: String) -> Result(Version, ParseError) {
    let numbers := numbers_parse(source, 3)!;
    return .{ major = numbers[0], minor = numbers[1], patch = numbers[2] };
};

/// Exactly `count` numbers joined by dots: two for an interface that counts no patches.
pub const numbers_parse := fn(source: String, count: u64) -> Result(u32[3], ParseError)
requires count >= 1 and count <= 3
{
    let mut numbers: u32[3] = .{};
    let mut at: u64 = 0;
    for part in text.split(source, '.') {
        if at == count or part.count == 0 {
            return .error(.malformed);
        }
        for digit in part.bytes() {
            if *digit < '0' or *digit > '9' {
                return .error(.malformed);
            }
        }
        if part.count > DIGITS_MAX {
            return .error(.too_long);
        }
        for digit in part.bytes() {
            numbers[at] = numbers[at] * 10 + u32.(*digit - '0');
        }
        at += 1;
    }
    return if at == count { .value(numbers) } else { .error(.malformed) };
};

/// Whether this one may stand where `wanted` was asked for: no older, and of the same major version, before 1.0 of the
/// same minor one too, since there a minor version may break.
pub const Version.serves := fn(version: Version, wanted: Version) -> b8 {
    if version.major != wanted.major or (wanted.major == 0 and version.minor != wanted.minor) {
        return false;
    }
    return not version.is_before(wanted);
};

pub const Version.is_before := fn(version: Version, other: Version) -> b8 {
    if version.major != other.major {
        return version.major < other.major;
    }
    if version.minor != other.minor {
        return version.minor < other.minor;
    }
    return version.patch < other.patch;
};

pub const Version.format := fn(
    version: *Version,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    version.major.format(out, .{})!;
    out.write(".")!;
    version.minor.format(out, .{})!;
    out.write(".")!;
    version.patch.format(out, .{})!;
};
