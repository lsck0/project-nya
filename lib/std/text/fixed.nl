//! Text of a bounded size that lies where it is declared, for a setting, a row of a form or a name in a message. What
//! `list.Fixed` is to a list, and `std/text` names it: `text.Fixed(64)`.
scope fixed;

const error := scope "std/error";
const hash := scope "std/hash";
const io := scope "std/io";
const memory := scope "std/memory";
const meta := scope "std/meta";
const raw := scope "std/os/raw";
const text := scope "std/text";

/// At most `capacity` bytes, without an allocator. Copying one copies its text. It is written by whole characters, so it
/// always holds valid UTF-8.
pub const Fixed := struct(capacity: u64) {
    bytes: u8[capacity] = .{};
    count: u64 = 0;
} requires count <= capacity;

pub const Fixed.capacity := fn(_: *Fixed($bytes_max)) -> u64 {
    return bytes_max;
};

/// A view that holds until the text is written again.
pub const Fixed.view := fn(value: *Fixed($capacity)) -> String {
    return .{ start = value.bytes[..].start, count = value.count };
};

/// Cuts what does not fit at a whole character. `parse` refuses it instead. `words` may be a view of `value` itself, as
/// in `name.set(text.trim(name.view()))`.
pub const Fixed.set := fn(value: *mut Fixed($capacity), words: String) {
    let kept := text.truncate(words, capacity);
    let target := value.bytes[..];
    // A view of `value` that starts where its bytes do is already in place, and `raw.move` takes two addresses only.
    if meta.address(kept.start) != meta.address(target.start) {
        raw.move(target.start, kept.start, kept.count);
    }
    value.count = kept.count;
};

/// All of `words` or, when they do not fit, none of them.
pub const Fixed.append := fn(value: *mut Fixed($capacity), words: String) -> Result(void, union { full; }) {
    if words.count > capacity - value.count {
        return .error(.full);
    }
    memory.copy(value.bytes[value.count .. value.count + words.count], words.bytes());
    value.count += words.count;
};

pub const Fixed.clear := fn(value: *mut Fixed($capacity)) {
    value.count = 0;
};

// By the held text alone, never by what an earlier one left behind it.

pub const Fixed.(_ == _) := fn(left: *Fixed($capacity), right: *Fixed(capacity)) -> b8 {
    return left.view() == right.view();
};

pub const Fixed.compare := fn(left: *Fixed($capacity), right: *Fixed(capacity)) -> Order {
    return left.view().compare(&right.view());
};

pub const Fixed.hash := fn(value: *Fixed($capacity), hasher: *mut hash.Hasher) {
    value.view().hash(hasher);
};

pub const Fixed.format := fn(
    value: *Fixed($capacity),
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    return value.view().format(out, options);
};

pub const ParseError := union {
    /// How many bytes the text has.
    too_long: u64;
};

/// With `format` this makes it a string in every document of `std/serde`. A text that is too long is an error there, for
/// a cut one would be written back over the whole.
pub const Fixed.parse := fn(source: String) -> Result(Fixed($capacity), ParseError) {
    if source.count > capacity {
        return .error(.too_long(source.count));
    }
    let mut value: Fixed(capacity) = .{};
    value.set(source);
    return .value(value);
};
