//! What a stranger sends as a credential, taken apart. It works on bytes: a `String` cut inside a character stops the
//! program, R-107, and whoever sends the text chooses its characters.
//!
//! ```nya
//! let .some(parts) := credential.halves(received, 16, 60) else { return refused; };
//! let .some(token) := credential.after(header, "Bearer ") else { return refused; };
//! ```
scope credential;

const text := scope "std/text";

pub const Halves := struct {
    first: String;
    second: String;
};

/// A text of `count` characters of base64url divided after `first_count`, `.none` for any other text.
pub const halves := fn(received: String, first_count: u64, count: u64) -> ?Halves
requires first_count < count
{
    let bytes := received.bytes();
    if bytes.count != count {
        return .none;
    }
    for byte in bytes {
        if not (text.is_letter_or_digit(*byte) or *byte == '-' or *byte == '_') {
            return .none;
        }
    }
    let .value(first) := text.from_utf8(bytes[0 .. first_count]) else {
        return .none;
    };
    let .value(second) := text.from_utf8(bytes[first_count..]) else {
        return .none;
    };
    return .some(.{ first, second });
};

/// What stands behind `scheme`, whatever its case, `.none` where another text begins or nothing follows. What it gives
/// is visible ASCII, as every credential is.
pub const after := fn(header: String, scheme: String) -> ?String {
    let bytes := header.bytes();
    if bytes.count <= scheme.count or not text.equal_ignore_ascii_case(bytes[0 .. scheme.count], scheme.bytes()) {
        return .none;
    }
    let rest := bytes[scheme.count..];
    for byte in rest {
        if *byte <= ' ' or *byte >= 0x7F {
            return .none;
        }
    }
    let .value(found) := text.from_utf8(rest) else {
        return .none;
    };
    return .some(found);
};
