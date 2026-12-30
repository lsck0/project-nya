//! Text as free functions over `String`, R-107. Searching, splitting and validating allocate nothing: every part is a
//! view into the source. What builds new text takes an arena. Character classes are ASCII only, and so is what has
//! `ascii` in its name.
scope text;

const arena := scope "std/arena";
const build := scope "std/build";
const convert := scope "std/convert";
const error := scope "std/error";
const hole_literals := scope "std/text/hole";
const io := scope "std/io";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";

/// The most bytes UTF-8 spends on one character.
pub const CHARACTER_BYTES_MAX := 4;

/// The longest text `edit_distance` compares. Past it nothing is a misspelling of a name.
pub const EDIT_DISTANCE_BYTES_MAX := 64;

const REPLACEMENT: char = '\u{FFFD}';
const BUFFER_CAPACITY_MIN: u64 = 64;

/// The builds that hand an allocation its call site, R-134, R-259.
const MEASURES: b8 = build.mode == .debug or build.mode == .dev or build.mode == .test or build.mode == .profile;

/// Where a text stopped being what it was read as, and what had to stand there. It names no byte of the text, so it can
/// be logged when the text was a key or a token.
pub const Unexpected := struct {
    /// A byte offset, the text's length where it ended too soon.
    offset: u64;
    expected: String;
};

pub const Unexpected.format := fn(found: *Unexpected, out: *mut io.Writer, _: Options) -> Result(void, error.Error) {
    out.write("expected ")!;
    out.write(found.expected)!;
    out.write(f" at byte {found.offset}")!;
};

// Character classes over a code value, so a byte widens into one and a `char` gives its `value()`. A value past 0x7F is
// in no class.

/// Space, tab, newline, vertical tab, form feed or carriage return.
pub const is_space := fn(character: u32) -> b8 {
    return character == ' ' or (0x09 <= character and character <= 0x0D);
};

pub const is_digit := fn(character: u32) -> b8 {
    return '0' <= character and character <= '9';
};

pub const is_lower := fn(character: u32) -> b8 {
    return 'a' <= character and character <= 'z';
};

pub const is_upper := fn(character: u32) -> b8 {
    return 'A' <= character and character <= 'Z';
};

pub const is_letter := fn(character: u32) -> b8 {
    return is_lower(character) or is_upper(character);
};

pub const is_letter_or_digit := fn(character: u32) -> b8 {
    return is_letter(character) or is_digit(character);
};

/// A byte below space, or DEL.
pub const is_control := fn(character: u32) -> b8 {
    return character < 0x20 or character == 0x7F;
};

/// What prints as nothing of its own, yet a terminal obeys it or it turns the line around it: the controls, C1's among
/// them, the marks and isolates of direction, and the two separators. The one class that looks past 0x7F.
pub const is_unprintable := fn(character: u32) -> b8 {
    return switch character {
        case 0x80 ..= 0x9F, 0x061C, 0x200E, 0x200F, 0x2028 ..= 0x202E, 0x2066 ..= 0x2069: { true };
        case _: { is_control(character) };
    };
};

/// Whether a line with `value` in it could end early, steer a terminal or read otherwise than it is.
pub const has_unprintable := fn(value: String) -> b8 {
    for character in value {
        if is_unprintable(character.value()) {
            return true;
        }
    }
    return false;
};

/// Writes a text from outside with what is hidden spelled as in a literal, and the quotes of one with `is_quoted`. With
/// `has_lines` its line feeds and tabs stay.
pub const plain_write := fn(
    out: *mut io.Writer,
    words: String,
    is_quoted: b8,
    has_lines: b8 = false,
) -> Result(void, error.Error) {
    out.write(if is_quoted { "\"" } else { "" })!;
    // What needs no spelling is written as one run, from `run_start` to the character that does.
    let mut run_start: u64 = 0;
    let mut at: u64 = 0;
    for character in words {
        let scalar := character.value();
        let size := encoded_count(scalar);
        let is_quote_mark := is_quoted and (character == '"' or character == '\\');
        if not is_unprintable(scalar) and not is_quote_mark {
            at += size;
            continue;
        }
        if at > run_start {
            out.write(words[run_start .. at])!;
        }
        switch character {
            case '\n': { out.write(if has_lines { "\n" } else { "\\n" })!; };
            case '\t': { out.write(if has_lines { "\t" } else { "\\t" })!; };
            case '\r': { out.write("\\r")!; };
            case '"', '\\' if is_quoted: {
                out.write("\\")!;
                out.write(character)!;
            };
            case _: { message_write(out, f"\\u{{{scalar:x}}}")!; };
        }
        at += size;
        run_start = at;
    }
    if at > run_start {
        out.write(words[run_start .. at])!;
    }
    out.write(if is_quoted { "\"" } else { "" })!;
};

/// `plain_write` with the lines kept, for a hole of an f-string.
pub const Plain := struct {
    words: String;
};

pub const Plain.format := fn(plain: *Plain, out: *mut io.Writer, options: Options) -> Result(void, error.Error) {
    _ = options;
    plain_write(out, plain.words, false, true)!;
};

pub const is_punctuation := fn(character: u32) -> b8 {
    return 0x21 <= character and character <= 0x7E and not is_letter_or_digit(character);
};

/// The value of a hexadecimal digit of either case, `.none` for anything else.
pub const hex_digit_value := fn(character: u32) -> ?u8 {
    if is_digit(character) {
        return convert.truncate(u8, character - '0');
    }
    let lower := character | 0x20;
    if 'a' <= lower and lower <= 'f' {
        return convert.truncate(u8, lower - 'a' + 10);
    }
    return .none;
};

pub const to_ascii_lower := fn(byte: u8) -> u8 {
    return if is_upper(byte) { byte + 0x20 } else { byte };
};

pub const to_ascii_upper := fn(byte: u8) -> u8 {
    return if is_lower(byte) { byte - 0x20 } else { byte };
};

pub const to_ascii_lower := fn(
    memory: *mut arena.Arena,
    value: String,
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory) {
    let bytes := value.bytes();
    let changed := memory.push_uninitialized(u8, bytes.count, site)!;
    for index in 0 .. bytes.count {
        changed[index] = to_ascii_lower(bytes[index]);
    }
    return string_of(changed);
};

pub const to_ascii_upper := fn(
    memory: *mut arena.Arena,
    value: String,
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory) {
    let bytes := value.bytes();
    let changed := memory.push_uninitialized(u8, bytes.count, site)!;
    for index in 0 .. bytes.count {
        changed[index] = to_ascii_upper(bytes[index]);
    }
    return string_of(changed);
};

// UTF-8

/// The caller has checked that `bytes` is valid UTF-8.
const string_of := fn(bytes: Slice(*u8)) -> String {
    return .{ start = bytes.start, count = bytes.count };
};

/// One character as UTF-8.
pub const Encoded := struct {
    bytes: u8[CHARACTER_BYTES_MAX] = .{};
    count: u64 = 0;
};

/// How many bytes UTF-8 spends on the character `scalar`.
pub const encoded_count := fn(scalar: u32) -> u64 {
    return if scalar < 0x80 { 1 } else if scalar < 0x800 { 2 } else if scalar < 0x10000 { 3 } else { 4 };
};

pub const encode := fn(character: char) -> Encoded {
    let scalar := character.value();
    let mut encoded: Encoded = .{};
    if scalar < 0x80 {
        encoded.bytes[0] = convert.truncate(u8, scalar);
        encoded.count = 1;
        return encoded;
    }
    encoded.count = encoded_count(scalar);
    // The lead byte opens with one set bit for each byte of the sequence, and every later byte holds six bits.
    let last := encoded.count - 1;
    let lead_mark: u32 = (u32.(0xF00) >> encoded.count) & 0xFF;
    encoded.bytes[0] = convert.truncate(u8, lead_mark | (scalar >> (6 * last)));
    for index in 1 .. encoded.count {
        encoded.bytes[index] = convert.truncate(u8, 0x80 | ((scalar >> (6 * (last - index))) & 0x3F));
    }
    return encoded;
};

const SequenceState := enum {
    valid;
    malformed;
    incomplete;
};

const Sequence := struct {
    count: u64;
    state: SequenceState;
    /// What had to stand where the sequence broke, empty for a valid one.
    expected: String = "";
};

const begins_character := fn(byte: u8) -> b8 {
    return byte < 0x80 or (0xC2 <= byte and byte <= 0xF4);
};

const LATER_EXPECTED := "a character's next byte, 0x80 to 0xBF";

const second_expected := fn(lead: u8) -> String {
    return switch lead {
        case 0xE0: { "a character's second byte, 0xA0 to 0xBF after 0xE0" };
        case 0xED: { "a character's second byte, 0x80 to 0x9F after 0xED" };
        case 0xF0: { "a character's second byte, 0x90 to 0xBF after 0xF0" };
        case 0xF4: { "a character's second byte, 0x80 to 0x8F after 0xF4" };
        case _: { LATER_EXPECTED };
    };
};

/// The sequence `bytes` opens with. A malformed one counts the bytes that began a valid sequence and at least one, the
/// maximal subpart the Unicode standard replaces by one U+FFFD.
const sequence_read := fn(bytes: Slice(*u8)) -> Sequence
requires bytes.count > 0
{
    let lead := bytes[0];
    if lead < 0x80 {
        return .{ count = 1, state = .valid };
    }
    // Only the second byte's range depends on the lead: it shuts out overlong forms, surrogates and values past
    // U+10FFFF.
    if not begins_character(lead) {
        return .{
            count = 1,
            state = .malformed,
            expected = "the first byte of a character, 0x00 to 0x7F or 0xC2 to 0xF4",
        };
    }
    let count: u64 = if lead < 0xE0 { 2 } else if lead < 0xF0 { 3 } else { 4 };
    let second_min: u8 = if lead == 0xE0 { 0xA0 } else if lead == 0xF0 { 0x90 } else { 0x80 };
    let second_max: u8 = if lead == 0xED { 0x9F } else if lead == 0xF4 { 0x8F } else { 0xBF };
    for index in 1 .. count {
        let expected := if index == 1 { second_expected(lead) } else { LATER_EXPECTED };
        if index == bytes.count {
            return .{ count = index, state = .incomplete, expected };
        }
        let byte := bytes[index];
        let low := if index == 1 { second_min } else { 0x80 };
        let high := if index == 1 { second_max } else { 0xBF };
        if byte < low or byte > high {
            return .{ count = index, state = .malformed, expected };
        }
    }
    return .{ count, state = .valid };
};

const LOW_BITS: u64 = 0x0101010101010101;
const HIGH_BITS: u64 = 0x8080808080808080;

/// The eight bytes from `at` as one word, `at + 8 <= bytes.count`.
const word_read := fn(bytes: Slice(*u8), at: u64) -> u64 {
    let mut word: u64 = 0;
    storage.copy(meta.bytes_mut(&mut word)[..], bytes[at .. at + 8]);
    return word;
};

/// How many leading bytes are valid UTF-8, all of them or the offset of the first bad one.
const valid_count := fn(bytes: Slice(*u8)) -> u64 {
    let mut at: u64 = 0;
    while at < bytes.count limit iterations bytes.count {
        // ASCII is most of the text there is: eight bytes at a step while all their high bits are clear, then one.
        if bytes.count - at >= 8 and (word_read(bytes, at) & HIGH_BITS) == 0 {
            at += 8;
            continue;
        }
        if bytes[at] < 0x80 {
            at += 1;
            continue;
        }
        let sequence := sequence_read(bytes[at..]);
        if not (sequence.state is .valid) {
            return at;
        }
        at += sequence.count;
    }
    return at;
};

/// Why `bytes` are no UTF-8, `.none` when they are. `invalid_utf8` gives where the bad sequence begins; this gives the
/// byte in it that broke it, and what had to stand there.
pub const utf8_unexpected := fn(bytes: Slice(*u8)) -> ?Unexpected {
    let valid := valid_count(bytes);
    if valid == bytes.count {
        return .none;
    }
    let sequence := sequence_read(bytes[valid..]);
    // A byte that begins no character broke the sequence itself; any other broke it after the bytes counted.
    let is_lead := sequence.state is .malformed and not begins_character(bytes[valid]);
    return Unexpected.{ offset = if is_lead { valid } else { valid + sequence.count }, expected = sequence.expected };
};

pub const from_utf8 := fn(bytes: Slice(*u8)) -> Result(String, union { invalid_utf8: u64; }) {
    let valid := valid_count(bytes);
    if valid < bytes.count {
        return .error(.invalid_utf8(valid));
    }
    return string_of(bytes);
};

pub const from_utf8_lossy := fn(
    memory: *mut arena.Arena,
    bytes: Slice(*u8),
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory) {
    let mut buffer := Buffer.create(memory, site);
    buffer.reserve(bytes.count, site)!;
    let mut rest := bytes;
    while rest.count > 0 limit iterations bytes.count {
        let valid := valid_count(rest);
        buffer.append(rest[..valid], site)!;
        rest = rest[valid..];
        if rest.count > 0 {
            buffer.write(REPLACEMENT, site)!;
            rest = rest[sequence_read(rest).count..];
        }
    }
    return buffer.view();
};

/// What the front of a byte stream holds.
pub const Decoded := union {
    character: struct { value: char; count: u64; };
    /// How many bytes to skip, one U+FFFD standing for them.
    malformed: u64;
    /// A character's first bytes, or none at all: the reader waits for more.
    incomplete;
};

/// The character `bytes` opens with, for a stream whose reads end anywhere.
pub const decode := fn(bytes: Slice(*u8)) -> Decoded {
    if bytes.count == 0 {
        return .incomplete;
    }
    let sequence := sequence_read(bytes);
    return switch sequence.state {
        case .malformed: { .malformed(sequence.count) };
        case .incomplete: { .incomplete };
        case .valid: {
            let .some(value) := string_of(bytes[..sequence.count]).first() else {
                unreachable("a valid sequence holds a character");
            };
            .character(.{ value, count = sequence.count })
        };
    };
};

/// A copy with a zero byte after it, for C, which reads up to the first zero byte.
pub const c_string := fn(
    memory: *mut arena.Arena,
    value: String,
    site: meta.Location = meta.caller(),
) -> Result(*u8, arena.OutOfMemory) {
    let bytes := value.bytes();
    let copied := memory.push_uninitialized(u8, bytes.count + 1, site)!;
    storage.copy(copied[0 .. bytes.count], bytes);
    copied[bytes.count] = 0;
    let start: *u8 = copied.start;
    return start;
};

/// A view of the bytes before the zero byte.
pub const from_c := fn(pointer: *u8) -> Result(String, union { invalid_utf8: u64; }) {
    let mut count: u64 = 0;
    while *meta.element(pointer, count) != 0 limit none {
        count += 1;
    }
    return from_utf8(Slice(*u8).{ start = pointer, count });
};

// Searching compares bytes, so an offset it gives between two `String`s is always a character boundary.

pub const FindOptions := struct {
    ignore_ascii_case: b8 = false;
    /// The byte offset the search starts at.
    from: u64 = 0;
};

const bytes_equal := fn(left: Slice(*u8), right: Slice(*u8), ignore_ascii_case: b8) -> b8 {
    if left.count != right.count {
        return false;
    }
    for index in 0 .. left.count {
        let a := left[index];
        let b := right[index];
        if a != b and not (ignore_ascii_case and to_ascii_lower(a) == to_ascii_lower(b)) {
            return false;
        }
    }
    return true;
};

/// The offset of the first `byte` at or after `from`, `from <= haystack.count`: eight bytes at a step while a word holds
/// none of it, then the byte itself.
const byte_find := fn(haystack: Slice(*u8), byte: u8, from: u64) -> ?u64
requires from <= haystack.count
{
    let pattern := u64.(byte) * LOW_BITS;
    let mut at := from;
    while haystack.count - at >= 8 limit iterations haystack.count / 8 + 1 {
        // A byte of `differences` is zero where the word holds `byte`, and only then does its high bit rise here.
        let differences := word_read(haystack, at) ^ pattern;
        if ((differences -% LOW_BITS) & ~differences & HIGH_BITS) != 0 {
            break;
        }
        at += 8;
    }
    while at < haystack.count limit iterations haystack.count + 1 {
        if haystack[at] == byte {
            return at;
        }
        at += 1;
    }
    return .none;
};

/// The offset in `haystack` of the first `needle` at or after `from`. An empty needle is found where the search starts.
/// It looks for the needle's first byte and compares only there, so a one byte needle is one scan; the time is the
/// product of both sizes at worst, so a needle from outside gets a limit.
pub const find_with := fn(haystack: Slice(*u8), needle: Slice(*u8), options: FindOptions) -> ?u64 {
    if options.from > haystack.count or needle.count > haystack.count - options.from {
        return .none;
    }
    if needle.count == 0 {
        return options.from;
    }
    let last := haystack.count - needle.count;
    if options.ignore_ascii_case {
        for at in options.from ..= last {
            if bytes_equal(haystack[at .. at + needle.count], needle, true) {
                return at;
            }
        }
        return .none;
    }
    // Only offsets up to `last` can hold the needle whole.
    let starts := haystack[0 .. last + 1];
    let mut at := options.from;
    while at <= last limit iterations haystack.count + 1 {
        let found := byte_find(starts, needle[0], at)?;
        if bytes_equal(haystack[found .. found + needle.count], needle, false) {
            return found;
        }
        at = found + 1;
    }
    return .none;
};

pub const find_with := fn(haystack: String, needle: String, options: FindOptions) -> ?u64 {
    return find_with(haystack.bytes(), needle.bytes(), options);
};

pub const find := fn(haystack: Slice(*u8), needle: Slice(*u8)) -> ?u64 {
    return find_with(haystack, needle, .{});
};

pub const find := fn(haystack: String, needle: String) -> ?u64 {
    return find_with(haystack.bytes(), needle.bytes(), .{});
};

/// The offset of the last `needle`. An empty needle is found at the end.
pub const find_last := fn(haystack: Slice(*u8), needle: Slice(*u8)) -> ?u64 {
    if needle.count > haystack.count {
        return .none;
    }
    let last := haystack.count - needle.count;
    if needle.count == 0 {
        return last;
    }
    let first := needle[0];
    for back in 0 ..= last {
        let at := last - back;
        if haystack[at] == first and bytes_equal(haystack[at .. at + needle.count], needle, false) {
            return at;
        }
    }
    return .none;
};

pub const find_last := fn(haystack: String, needle: String) -> ?u64 {
    return find_last(haystack.bytes(), needle.bytes());
};

pub const contains := fn(haystack: Slice(*u8), needle: Slice(*u8)) -> b8 {
    return find(haystack, needle) is .some;
};

pub const contains := fn(haystack: String, needle: String) -> b8 {
    return find(haystack, needle) is .some;
};

/// How often `needle` occurs, no two overlapping. An empty needle counts as none.
pub const count_of := fn(haystack: String, needle: String) -> u64 {
    if needle.count == 0 {
        return 0;
    }
    let mut found: u64 = 0;
    let mut from: u64 = 0;
    loop limit iterations haystack.count + 1 {
        let .some(at) := find_with(haystack, needle, .{ from }) else {
            break;
        };
        found += 1;
        from = at + needle.count;
    }
    return found;
};

pub const equal_ignore_ascii_case := fn(left: Slice(*u8), right: Slice(*u8)) -> b8 {
    return bytes_equal(left, right, true);
};

pub const equal_ignore_ascii_case := fn(left: String, right: String) -> b8 {
    return bytes_equal(left.bytes(), right.bytes(), true);
};

pub const starts_with := fn(value: Slice(*u8), prefix: Slice(*u8)) -> b8 {
    return strip_prefix(value, prefix) is .some;
};

pub const starts_with := fn(value: String, prefix: String) -> b8 {
    return strip_prefix(value, prefix) is .some;
};

pub const ends_with := fn(value: Slice(*u8), suffix: Slice(*u8)) -> b8 {
    return strip_suffix(value, suffix) is .some;
};

pub const ends_with := fn(value: String, suffix: String) -> b8 {
    return strip_suffix(value, suffix) is .some;
};

pub const strip_prefix := fn(value: Slice(*u8), prefix: Slice(*u8)) -> ?Slice(*u8) {
    if prefix.count > value.count or not bytes_equal(value[..prefix.count], prefix, false) {
        return .none;
    }
    return value[prefix.count..];
};

pub const strip_prefix := fn(value: String, prefix: String) -> ?String {
    return string_of(strip_prefix(value.bytes(), prefix.bytes())?);
};

/// `strip_prefix` that may take `A` and `a` as one, for what a protocol calls case-insensitive.
pub const strip_prefix_with := fn(
    value: String,
    prefix: String,
    options: struct { ignore_ascii_case: b8; },
) -> ?String {
    let bytes := value.bytes();
    if prefix.count > bytes.count or not bytes_equal(bytes[..prefix.count], prefix.bytes(), options.ignore_ascii_case) {
        return .none;
    }
    return string_of(bytes[prefix.count..]);
};

pub const strip_suffix := fn(value: Slice(*u8), suffix: Slice(*u8)) -> ?Slice(*u8) {
    if suffix.count > value.count {
        return .none;
    }
    let kept := value.count - suffix.count;
    if not bytes_equal(value[kept..], suffix, false) {
        return .none;
    }
    return value[..kept];
};

pub const strip_suffix := fn(value: String, suffix: String) -> ?String {
    return string_of(strip_suffix(value.bytes(), suffix.bytes())?);
};

/// On a type or a field: a password, a key or a token, which prints as `<redacted>` wherever it is shown, in a hole, a
/// log record, a trace, a crash report, and which code that reads a type's parts neither compares nor hashes, R-208.
///
/// ```nya
/// const .{ secret } := scope "std/text";
///
/// #secret
/// const Token := struct { text: String; };
/// ```
pub const secret := struct {};

// Views and walks

/// The bytes `range` of `value`, `.none` where they reach past the end or cut a character. `value[range]` traps there,
/// in every build, R-107, so a position that comes from outside the program is read with this.
pub const get := fn(value: String, range: Range(u64)) -> ?String {
    if range.start > range.end or range.end > value.count {
        return .none;
    }
    if not value.is_boundary(range.start) or not value.is_boundary(range.end) {
        return .none;
    }
    return .some(value[range]);
};

/// The first byte at or after `from` that is a space or, with `space` false, that is none, and the count without one.
const space_find := fn(bytes: Slice(*u8), from: u64, space: b8) -> u64 {
    for at in from .. bytes.count {
        if is_space(bytes[at]) == space {
            return at;
        }
    }
    return bytes.count;
};

/// `value` without the ASCII whitespace at either end.
pub const trim := fn(value: String) -> String {
    let bytes := value.bytes();
    let start := space_find(bytes, 0, false);
    let mut end := bytes.count;
    while end > start and is_space(bytes[end - 1]) limit iterations bytes.count {
        end -= 1;
    }
    return value[start .. end];
};

/// The longest prefix of at most `bytes_max` bytes that ends no character in the middle.
pub const truncate := fn(value: String, bytes_max: u64) -> String {
    let mut end := math.min(value.count, bytes_max);
    while not value.is_boundary(end) limit iterations CHARACTER_BYTES_MAX {
        end -= 1;
    }
    return value[..end];
};

const Separator := union {
    character: char;
    text: String;
};

const separator_find := fn(source: String, separator: Separator, from: u64) -> ?Range(u64) {
    switch separator {
        case .character(character): {
            let encoded := encode(character);
            let start := find_with(source.bytes(), encoded.bytes[..encoded.count], .{ from })?;
            return .{ start, end = start + encoded.count };
        };
        case .text(needle): {
            let start := find_with(source, needle, .{ from })?;
            return .{ start, end = start + needle.count };
        };
    }
};

const cut_at := fn(value: String, separator: Separator) -> ?(String, String) {
    let found := separator_find(value, separator, 0)?;
    return (value[..found.start], value[found.end..]);
};

/// What stands before and after the first `separator`, `.none` without one.
pub const cut := fn(value: String, separator: char) -> ?(String, String) {
    return cut_at(value, .character(separator));
};

pub const cut := fn(value: String, separator: String) -> ?(String, String)
requires separator.count > 0
{
    return cut_at(value, .text(separator));
};

/// What stands before and after the last `separator`, `.none` without one.
pub const cut_last := fn(value: String, separator: char) -> ?(String, String) {
    return cut_last_at(value, .character(separator));
};

pub const cut_last := fn(value: String, separator: String) -> ?(String, String)
requires separator.count > 0
{
    return cut_last_at(value, .text(separator));
};

const cut_last_at := fn(value: String, separator: Separator) -> ?(String, String) {
    switch separator {
        case .character(character): {
            let encoded := encode(character);
            let start := find_last(value.bytes(), encoded.bytes[..encoded.count])?;
            return (value[..start], value[start + encoded.count..]);
        };
        case .text(needle): {
            let mut last := separator_find(value, separator, 0)?;
            while let .some(found) := separator_find(value, separator, last.end) limit none {
                last = found;
            }
            return (value[..last.start], value[last.end..]);
        };
    }
};

/// The walk of `split`.
@opaque
pub const Split := struct {
    source: String;
    separator: Separator;
    /// Where the next part starts, `.none` once the last was given.
    position: ?u64 = 0;
};

pub const Split.Item := String;

/// The part between every two separators, empty ones included, so a text without one is one part.
pub const split := fn(source: String, separator: char) -> Split {
    return .{ source, separator = .character(separator) };
};

pub const split := fn(source: String, separator: String) -> Split
requires separator.count > 0
{
    return .{ source, separator = .text(separator) };
};

pub const Split.walk := fn(parts: Split) -> Split {
    return parts;
};

pub const Split.next := fn(parts: *mut Split) -> ?String {
    let start := parts.position?;
    let .some(found) := separator_find(parts.source, parts.separator, start) else {
        parts.position = .none;
        return parts.source[start..];
    };
    parts.position = found.end;
    return parts.source[start .. found.start];
};

/// The walk of `fields`.
@opaque
pub const Fields := struct {
    source: String;
    position: u64 = 0;
};

pub const Fields.Item := String;

/// The parts between runs of ASCII whitespace, never an empty one.
pub const fields := fn(source: String) -> Fields {
    return .{ source };
};

pub const Fields.walk := fn(words: Fields) -> Fields {
    return words;
};

pub const Fields.next := fn(words: *mut Fields) -> ?String {
    let bytes := words.source.bytes();
    let start := space_find(bytes, words.position, false);
    if start == bytes.count {
        words.position = start;
        return .none;
    }
    words.position = space_find(bytes, start, true);
    return words.source[start .. words.position];
};

/// The walk of `lines`.
@opaque
pub const Lines := struct {
    source: String;
    position: u64 = 0;
};

pub const Lines.Item := String;

/// Every line without its newline. A newline ends a line, so none follows the last one, as `io.Reader.line` reads.
pub const lines := fn(source: String) -> Lines {
    return .{ source };
};

pub const Lines.walk := fn(rows: Lines) -> Lines {
    return rows;
};

pub const Lines.next := fn(rows: *mut Lines) -> ?String {
    let start := rows.position;
    if start == rows.source.count {
        return .none;
    }
    let .some(end) := find_with(rows.source, "\n", .{ from = start }) else {
        rows.position = rows.source.count;
        return rows.source[start..];
    };
    rows.position = end + 1;
    return rows.source[start .. end];
};

// Building

/// Text that grows in an arena. It takes whole characters, so what it holds is always valid UTF-8, R-107.
@opaque
pub const Buffer := struct {
    allocator: *mut arena.Arena;
    storage: Slice(*mut u8) = .{};
    count: u64 = 0;
    growths: u64 = 0;
    bytes_max: ?u64 = .none;
    refused: ?u64 = .none;
    created_at: ?meta.Location = .none;
};

pub const BufferStatistics := struct {
    size_bytes: u64;
    capacity_bytes: u64;
    /// How often the text grew. A growth leaves the old storage in the arena until it is reset, unless the storage was
    /// the arena's last push, which `Arena.grow` extends where it stands.
    growths: u64;
    /// The call of `create`, `.none` in the builds that do not measure, R-259.
    created_at: ?meta.Location;
};

pub const Buffer.create := fn(memory: *mut arena.Arena, site: meta.Location = meta.caller()) -> Buffer {
    return .{ allocator = memory, created_at = if MEASURES { .some(site) } else { .none } };
};

/// A buffer that never holds more than `bytes_max` bytes, for what a stranger decides the size of. A write past them
/// writes nothing and fails as a full arena does, and `refused_bytes` tells the two apart. After it every write fails
/// until `reset`, a small one too, so a text that lost its middle never looks whole.
pub const Buffer.create_capped := fn(
    memory: *mut arena.Arena,
    bytes_max: u64,
    site: meta.Location = meta.caller(),
) -> Buffer {
    let mut buffer := Buffer.create(memory, site);
    buffer.bytes_max = .some(bytes_max);
    return buffer;
};

/// The size the first write past the cap would have led to, `.none` while the cap refused nothing.
pub const Buffer.refused_bytes := fn(buffer: *Buffer) -> ?u64 {
    return buffer.refused;
};

/// How many more bytes the buffer takes before its cap refuses, for a writer that gathers its text elsewhere first.
pub const Buffer.bytes_left := fn(buffer: *Buffer) -> u64 {
    if buffer.refused is .some(_) {
        return 0;
    }
    return buffer.bytes_max.or(u64.maximum) - buffer.count;
};

pub const Buffer.statistics := fn(buffer: *Buffer) -> BufferStatistics {
    return .{
        size_bytes = buffer.count,
        capacity_bytes = buffer.storage.count,
        growths = buffer.growths,
        created_at = buffer.created_at,
    };
};

/// The numbers and never the text, which may be a secret: `view` is the way to print that.
pub const Buffer.format := fn(buffer: *Buffer, out: *mut io.Writer, _: Options) -> Result(void, error.Error) {
    let statistics := buffer.statistics();
    out.write(f"text.Buffer of {statistics.size_bytes} of {statistics.capacity_bytes} bytes")!;
    out.write(f", grown {statistics.growths} times")!;
    if let .some(site) := statistics.created_at {
        out.write(f", created at {site.file}:{site.line}:{site.column}")!;
    }
};

/// Makes room for `bytes_more` bytes, so writing them does not grow the buffer.
pub const Buffer.reserve := fn(
    buffer: *mut Buffer,
    bytes_more: u64,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    let needed := math.add_saturate(buffer.count, bytes_more);
    let bytes_max := buffer.bytes_max.or(u64.maximum);
    if needed > bytes_max or buffer.refused is .some(_) {
        buffer.refused = .some(buffer.refused.or(needed));
        return .error(.out_of_memory);
    }
    if needed <= buffer.storage.count {
        return .{};
    }
    let doubled := math.max(math.multiply_saturate(buffer.storage.count, 2), BUFFER_CAPACITY_MIN);
    let capacity := math.max(needed, math.min(doubled, bytes_max));
    let grown := buffer.allocator.grow(buffer.storage, buffer.count, capacity, site)!;
    // The first storage is no growth: nothing moved.
    buffer.growths += if buffer.storage.count > 0 { 1 } else { 0 };
    buffer.storage = grown;
};

/// The caller has checked that `bytes` is valid UTF-8.
const Buffer.append := fn(
    buffer: *mut Buffer,
    bytes: Slice(*u8),
    site: meta.Location,
) -> Result(void, arena.OutOfMemory) {
    buffer.reserve(bytes.count, site)!;
    storage.copy(buffer.storage[buffer.count .. buffer.count + bytes.count], bytes);
    buffer.count += bytes.count;
};

pub const Buffer.write := fn(
    buffer: *mut Buffer,
    part: String,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    return buffer.append(part.bytes(), site);
};

pub const Buffer.write := fn(
    buffer: *mut Buffer,
    part: char,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    let encoded := encode(part);
    return buffer.append(encoded.bytes[..encoded.count], site);
};

/// The text so far, valid until the buffer grows or is reset.
pub const Buffer.view := fn(buffer: *Buffer) -> String {
    return string_of(buffer.storage[..buffer.count]);
};

/// Takes back everything from `count` on, a mark read from `view().count` before, so it stands between two characters.
pub const Buffer.truncate := fn(buffer: *mut Buffer, count: u64)
requires count <= buffer.count
{
    buffer.count = count;
};

/// Replaces the bytes of `range` by `added`, which may be longer or shorter: the text after `range` moves once. `range`
/// stands between two characters of the view, or it traps with kind `assert`. Where the text grows, the room is made
/// first, and a failure leaves the buffer as it was.
pub const Buffer.splice := fn(
    buffer: *mut Buffer,
    range: Range(u64),
    added: String,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    assert range.start <= range.end and range.end <= buffer.count;
    let held := buffer.view();
    assert held.is_boundary(range.start) and held.is_boundary(range.end);
    let removed_count := range.end - range.start;
    if added.count > removed_count {
        buffer.reserve(added.count - removed_count, site)!;
    }
    storage.move(buffer.storage, range.end .. buffer.count, range.start + added.count);
    storage.copy(buffer.storage[range.start .. range.start + added.count], added.bytes());
    buffer.count = buffer.count - removed_count + added.count;
};

/// Writes `bytes` over the bytes from `at`, as many as `bytes` has: for a text whose head holds what is only known once
/// the rest is written, a checksum of it. Both ends stand between two characters of the view and `bytes` is valid
/// UTF-8, or it traps with kind `assert`, so what the buffer holds stays valid.
pub const Buffer.overwrite := fn(buffer: *mut Buffer, at: u64, bytes: Slice(*u8)) {
    assert at <= buffer.count and bytes.count <= buffer.count - at;
    let held := buffer.view();
    assert held.is_boundary(at) and held.is_boundary(at + bytes.count);
    assert valid_count(bytes) == bytes.count;
    storage.copy(buffer.storage[at .. at + bytes.count], bytes);
};

/// Empties the buffer and keeps its storage and its cap.
pub const Buffer.reset := fn(buffer: *mut Buffer) {
    buffer.count = 0;
    buffer.refused = .none;
};

/// The parts in order, `separator` between every two.
pub const join := fn(
    memory: *mut arena.Arena,
    parts: Slice(*String),
    separator: String = "",
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory) {
    let mut bytes_total: u64 = 0;
    for part in parts {
        bytes_total += part.count + separator.count;
    }
    let mut buffer := Buffer.create(memory, site);
    buffer.reserve(bytes_total, site)!;
    for index in 0 .. parts.count {
        if index > 0 {
            buffer.write(separator, site)!;
        }
        buffer.write(parts[index], site)!;
    }
    return buffer.view();
};

/// `join` of parts that a program has one by one, `text.join_array(memory, .{ head, payload }, ".")`.
pub const join_array := fn(
    memory: *mut arena.Arena,
    parts: String[$count],
    separator: String = "",
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory) {
    return join(memory, parts[..], separator, site);
};

/// `source` with every `old` replaced by `new`, left to right, what was put in never searched again.
pub const replace := fn(
    memory: *mut arena.Arena,
    source: String,
    old: String,
    new: String,
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory)
requires old.count > 0
{
    let mut buffer := Buffer.create(memory, site);
    buffer.reserve(source.count, site)!;
    let mut from: u64 = 0;
    loop limit iterations source.count + 1 {
        let .some(at) := find_with(source, old, .{ from }) else {
            break;
        };
        buffer.write(source[from .. at], site)!;
        buffer.write(new, site)!;
        from = at + old.count;
    }
    buffer.write(source[from..], site)!;
    return buffer.view();
};

// Names and numbers

/// The insertions, deletions and replacements of bytes that turn `typed` into `known`, `.none` past `distance_max` or
/// for a text longer than `EDIT_DISTANCE_BYTES_MAX`. What a "did you mean" ranks by.
pub const edit_distance := fn(typed: String, known: String, distance_max: u64) -> ?u64 {
    if typed.count > EDIT_DISTANCE_BYTES_MAX or known.count > EDIT_DISTANCE_BYTES_MAX {
        return .none;
    }
    let typed_bytes := typed.bytes();
    let known_bytes := known.bytes();

    // One row of the table at a time. A row whose least is past the bound ends the search.
    let mut previous: u64[EDIT_DISTANCE_BYTES_MAX + 1] = .{};
    for column in 0 ..= known.count {
        previous[column] = column;
    }
    for row in 1 ..= typed.count {
        let mut current: u64[EDIT_DISTANCE_BYTES_MAX + 1] = .{};
        current[0] = row;
        let mut least := row;
        for column in 1 ..= known.count {
            let changed: u64 = if typed_bytes[row - 1] == known_bytes[column - 1] { 0 } else { 1 };
            let replaced := previous[column - 1] + changed;
            let moved := math.min(previous[column], current[column - 1]) + 1;
            current[column] = math.min(replaced, moved);
            least = math.min(least, current[column]);
        }
        if least > distance_max {
            return .none;
        }
        previous = current;
    }
    let distance := previous[known.count];
    if distance > distance_max {
        return .none;
    }
    return distance;
};

const BYTE_UNITS: String[4] = .{ "KiB", "MiB", "GiB", "TiB" };

/// A size for a person, `1023 B` or `1.5 MiB`, in the largest unit up to TiB that leaves at least one. The text is an
/// f-string's, in `context.temporary`.
pub const byte_size := fn(bytes: u64) -> String {
    if bytes < 1024 {
        return f"{bytes} B";
    }
    let mut scaled := convert.round_nearest(f64, bytes) / 1024.0;
    let mut unit: u64 = 0;
    // From 1023.95 on one decimal would round up to `1024.0`, which the next unit writes as `1.0`.
    while scaled >= 1023.95 and unit + 1 < BYTE_UNITS.count limit iterations BYTE_UNITS.count {
        scaled /= 1024.0;
        unit += 1;
    }
    return f"{scaled:.1} {BYTE_UNITS[unit]}";
};

// Formatting

pub const Alignment := enum {
    left;
    right;
    center;
};

pub const Form := enum {
    plain;
    hexadecimal;
    debug;
};

/// A hole's options, `[[fill]align][width][.precision][type]`, R-209.
pub const Options := struct {
    fill: char = ' ';
    /// `.none` aligns a number right and everything else left.
    alignment: ?Alignment = .none;
    width: u64 = 0;
    precision: ?u64 = .none;
    form: Form = .plain;
};

pub const .{ Fixed } := scope "std/text/fixed";
pub const .{ CaseRules, Folded, equal_ignore_case, find_ignore_case, folded, to_folded, to_lower, to_upper } :=
    scope "std/text/casing";

// The holes of a prefixed literal, for a macro that reads its own, R-195.
pub const Hole := hole_literals.Hole;
pub const holes := hole_literals.holes;
pub const unescaped := hole_literals.unescaped;
pub const escaped_offset := hole_literals.escaped_offset;
pub const message_write := hole_literals.message_write;
