//! Letter case in every script, Unicode 16.0: capitals, small letters and the folded form that compares texts without
//! regard to case, with the full mappings, so `ß` has the capitals `SS`. What a protocol calls case-insensitive is
//! ASCII only and keeps to `text.to_ascii_lower`, `text.equal_ignore_ascii_case` and their siblings.
//!
//! No language is guessed from a text or taken from the machine, so one text gives one answer everywhere: a program
//! that shows Turkish or Azeri says so with `.turkic`. Lithuanian's rules for a dot kept under an accent are not here.
//!
//! No call traps on a `String` whose bytes are not UTF-8, as one from C may be: such a byte is kept as it is, has no
//! case and equals only itself.
scope casing;

const arena := scope "std/arena";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";
const .{ CASED, CASE_IGNORABLE, FOLD, FOLD_LONG, LOWER, MARKS_NOT_ABOVE, UPPER, UPPER_LONG } :=
    scope "std/text/casing_table";

const DOT_ABOVE: u32 = 0x307;
const SIGMA_CAPITAL: u32 = 0x3A3;
const SIGMA_FINAL: u32 = 0x3C2;
const I_CAPITAL_DOTTED: u32 = 0x130;
const I_SMALL_DOTLESS: u32 = 0x131;
/// Below it no character is in `MARKS_NOT_ABOVE`.
const MARKS_FIRST: u32 = 0x300;

/// Past every character, where `character_at` puts a byte that is part of none.
const BYTE_FIRST: u32 = 0x110000;

pub const CaseRules := enum {
    /// Unicode's own, for every language but those below.
    standard;
    /// Turkish and Azeri, in which `i` and `İ` are one letter and `ı` and `I` another.
    turkic;
};

/// `count` characters from `first` on, `step` apart, each `offset` away from what it maps to.
pub const CaseRange := struct {
    first: u32;
    count: u16;
    step: u16;
    offset: s32;
};

/// A character that maps to two or three, a zero after the last of two.
pub const LongCase := struct {
    character: u16;
    mapped: u16[3];
};

pub const CharacterRange := struct {
    first: u32;
    last: u32;
};

/// `value` in capitals: `über` is `ÜBER` and `Straße` is `STRASSE`. It may take up to three times the bytes.
pub const to_upper := fn(
    memory: *mut arena.Arena,
    value: String,
    rules: CaseRules = .standard,
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory) {
    return converted(memory, value, .upper, rules, site);
};

/// `value` in small letters. A capital sigma that ends a word becomes `ς`, and every other one `σ`.
pub const to_lower := fn(
    memory: *mut arena.Arena,
    value: String,
    rules: CaseRules = .standard,
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory) {
    return converted(memory, value, .lower, rules, site);
};

/// The form in which two texts that differ only in case are the same bytes, for a key or an index. It is not for
/// showing: `ß` is `ss` in it and `ς` is `σ`. An `é` of one character and one of a letter and its accent stay two
/// texts.
pub const to_folded := fn(
    memory: *mut arena.Arena,
    value: String,
    rules: CaseRules = .standard,
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory) {
    return converted(memory, value, .folded, rules, site);
};

/// Whether both have one folded form. It takes no memory.
pub const equal_ignore_case := fn(left: String, right: String, rules: CaseRules = .standard) -> b8 {
    if left == right {
        return true;
    }
    let mut left_folded := folded(left, rules);
    let mut right_folded := folded(right, rules);
    // A run of ASCII that differs in case at most folds the same under the standard rules, and is skipped.
    if rules == .standard {
        let left_bytes := left.bytes();
        let right_bytes := right.bytes();
        let common := math.min(left_bytes.count, right_bytes.count);
        let mut same: u64 = 0;
        while same < common limit iterations common {
            let byte := left_bytes[same];
            if byte >= 0x80 or text.to_ascii_lower(byte) != text.to_ascii_lower(right_bytes[same]) {
                break;
            }
            same += 1;
        }
        left_folded.at = same;
        right_folded.at = same;
    }
    loop limit none {
        let .some(character) := left_folded.next() else {
            return right_folded.next() is .none;
        };
        let .some(other) := right_folded.next() else {
            return false;
        };
        if character != other {
            return false;
        }
    }
};

/// The first match of `needle` in folded form at or after `from`, which stands between two characters. It is the range
/// of the whole characters it touches: `stras` in `Straße` is `Straß`, though it ends within the folded `ß`, and
/// `equal_ignore_case(haystack[found], needle)` tells such a match from an exact one. An empty needle is found at
/// `from`. It takes no memory, and its time is the product of both sizes at worst.
pub const find_ignore_case := fn(
    haystack: String,
    needle: String,
    from: u64 = 0,
    rules: CaseRules = .standard,
) -> ?Range(u64) {
    if from > haystack.count {
        return .none;
    }
    let mut needle_rest := folded(needle, rules);
    let .some(first) := needle_rest.next() else {
        return .{ start = from, end = from };
    };
    let mut characters := folded(haystack, rules);
    characters.at = from;
    // Where the character begins whose folded ones are being given.
    let mut start := from;
    loop limit none {
        if characters.given == characters.mapped.count {
            start = characters.at;
        }
        if characters.next()? != first {
            continue;
        }
        if let .some(end) := match_end(characters, needle_rest) {
            return .{ start, end };
        }
    }
};

/// Where the last character of `haystack` ends that `needle` takes, `.none` where they differ.
const match_end := fn(haystack: Folded, needle: Folded) -> ?u64 {
    let mut characters := haystack;
    let mut wanted := needle;
    while let .some(character) := wanted.next() limit none {
        if characters.next()? != character {
            return .none;
        }
    }
    return characters.at;
};

const Conversion := enum {
    upper;
    lower;
    folded;
};

/// What one character maps to.
const Mapped := struct {
    characters: u32[3] = .{};
    count: u64 = 0;
};

const mapped_to := fn(character: u32) -> Mapped {
    return .{ characters = .{ character, 0, 0 }, count = 1 };
};

const converted := fn(
    memory: *mut arena.Arena,
    value: String,
    conversion: Conversion,
    rules: CaseRules,
    site: meta.Location,
) -> Result(String, arena.OutOfMemory) {
    let bytes := value.bytes();
    let mut buffer := text.Buffer.create(memory, site);
    buffer.reserve(bytes.count, site)!;
    let mut before: Before = .{};
    // Everything before `written` is in the buffer. What does not change is copied in runs.
    let mut written: u64 = 0;
    let mut at: u64 = 0;
    while at < bytes.count limit iterations bytes.count {
        let read := character_at(bytes, at);
        let after := at + read.count;
        let found := switch conversion {
            case .upper: { upper_of(read.value, rules) };
            case .lower: { lower_in(read.value, rules, before, bytes[after..]) };
            case .folded: { folded_of(read.value, rules) };
        };
        if let .some(mapped) := found {
            buffer.write(string_of(bytes[written .. at]), site)!;
            for index in 0 .. mapped.count {
                let .some(character) := char.from(mapped.characters[index]) else {
                    unreachable("the tables hold characters");
                };
                buffer.write(character, site)!;
            }
            written = after;
        }
        if conversion == .lower {
            before.step(read.value, rules);
        }
        at = after;
    }
    buffer.write(string_of(bytes[written..]), site)!;
    return buffer.view();
};

/// Whole characters of a `String`, or its own bytes that are none.
const string_of := fn(bytes: Slice(*u8)) -> String {
    return .{ start = bytes.start, count = bytes.count };
};

const CharacterRead := struct {
    value: u32;
    count: u64;
};

const character_at := fn(bytes: Slice(*u8), at: u64) -> CharacterRead
requires at < bytes.count
{
    if bytes[at] < 0x80 {
        return .{ value = bytes[at], count = 1 };
    }
    return switch text.decode(bytes[at..]) {
        case .character(read): { .{ value = read.value.value(), count = read.count } };
        case _: { .{ value = BYTE_FIRST + bytes[at], count = 1 } };
    };
};

// One character. `.none` is one that maps to itself.

const upper_of := fn(character: u32, rules: CaseRules) -> ?Mapped {
    if character < 0x80 {
        if not text.is_lower(character) {
            return .none;
        }
        let is_dotted := character == 'i' and rules == .turkic;
        return mapped_to(if is_dotted { I_CAPITAL_DOTTED } else { character - 0x20 });
    }
    if let .some(mapped) := long_of(UPPER_LONG[..], character) {
        return mapped;
    }
    return mapped_to(range_of(UPPER[..], character)?);
};

const lower_of := fn(character: u32) -> ?Mapped {
    if character < 0x80 {
        return if text.is_upper(character) { .some(mapped_to(character + 0x20)) } else { .none };
    }
    if character == I_CAPITAL_DOTTED {
        return mapped_of_dotted();
    }
    return mapped_to(range_of(LOWER[..], character)?);
};

/// `İ` keeps its dot where `i` would not say that it had one.
const mapped_of_dotted := fn() -> Mapped {
    return .{ characters = .{ 'i', DOT_ABOVE, 0 }, count = 2 };
};

const folded_of := fn(character: u32, rules: CaseRules) -> ?Mapped {
    if rules == .turkic {
        switch character {
            case 'I': { return mapped_to(I_SMALL_DOTLESS); };
            case I_CAPITAL_DOTTED: { return mapped_to('i'); };
            case _: {};
        }
    }
    if character >= 0x80 {
        if let .some(mapped) := long_of(FOLD_LONG[..], character) {
            return mapped;
        }
        if let .some(letter) := range_of(FOLD[..], character) {
            return if letter == character { .none } else { .some(mapped_to(letter)) };
        }
    }
    return lower_of(character);
};

/// What the characters before one say of its small letter.
const Before := struct {
    /// Nothing but Case_Ignorable stands between here and a cased letter.
    is_in_word: b8 = false;
    /// No mark above stands between here and an `I`.
    is_after_i: b8 = false;
};

/// Only the Turkic rules read `is_after_i`, so it is kept for them alone, and no mark stands below U+0300.
const Before.step := fn(before: *mut Before, character: u32, rules: CaseRules) {
    if not is_ignorable(character) {
        before.is_in_word = is_cased(character);
    }
    if rules != .turkic {
        return;
    }
    if character == 'I' {
        before.is_after_i = true;
    } else if character < MARKS_FIRST or not is_in(MARKS_NOT_ABOVE[..], character) {
        before.is_after_i = false;
    }
};

/// The small letter of `character` between `before` and the bytes `after` it, by the conditions of SpecialCasing.txt.
const lower_in := fn(character: u32, rules: CaseRules, before: Before, after: Slice(*u8)) -> ?Mapped {
    if character == SIGMA_CAPITAL and before.is_in_word and not is_word_ahead(after) {
        return mapped_to(SIGMA_FINAL);
    }
    if rules == .turkic {
        switch character {
            case 'I': {
                // An `I` and a dot of its own are the letter `i`.
                return mapped_to(if is_dot_ahead(after) { u32.('i') } else { I_SMALL_DOTLESS });
            };
            case I_CAPITAL_DOTTED: { return mapped_to('i'); };
            case DOT_ABOVE: {
                // Dropped after an `I`, which became `i` for it.
                return if before.is_after_i { .some(.{}) } else { .none };
            };
            case _: {};
        }
    }
    return lower_of(character);
};

const is_word_ahead := fn(after: Slice(*u8)) -> b8 {
    let mut at: u64 = 0;
    while at < after.count limit iterations after.count {
        let read := character_at(after, at);
        if not is_ignorable(read.value) {
            return is_cased(read.value);
        }
        at += read.count;
    }
    return false;
};

const is_dot_ahead := fn(after: Slice(*u8)) -> b8 {
    let mut at: u64 = 0;
    while at < after.count limit iterations after.count {
        let read := character_at(after, at);
        if not is_in(MARKS_NOT_ABOVE[..], read.value) {
            return read.value == DOT_ABOVE;
        }
        at += read.count;
    }
    return false;
};

const is_ignorable := fn(character: u32) -> b8 {
    return switch character {
        case '\'', '.', ':', '^', '`': { true };
        case _: { character >= 0x80 and is_in(CASE_IGNORABLE[..], character) };
    };
};

const is_cased := fn(character: u32) -> b8 {
    return if character < 0x80 { text.is_letter(character) } else { is_in(CASED[..], character) };
};

/// The walk of `folded`.
@opaque
pub const Folded := struct {
    bytes: Slice(*u8);
    rules: CaseRules;
    at: u64 = 0;
    mapped: Mapped = .{};
    given: u64 = 0;
};

pub const Folded.Item := u32;

/// The characters of the folded form one after the other, what `to_folded` writes, without memory. A byte that is part
/// of no character is given as 0x110000 and the byte, past every character.
pub const folded := fn(value: String, rules: CaseRules = .standard) -> Folded {
    return .{ bytes = value.bytes(), rules };
};

pub const Folded.walk := fn(walk: Folded) -> Folded {
    return walk;
};

pub const Folded.next := fn(walk: *mut Folded) -> ?u32 {
    if walk.given == walk.mapped.count {
        if walk.at == walk.bytes.count {
            return .none;
        }
        let byte := walk.bytes[walk.at];
        // ASCII folds to its small letter, but for the dotless `ı` of an `I` under the Turkic rules.
        if byte < 0x80 and not (walk.rules == .turkic and byte == 'I') {
            walk.at += 1;
            return u32.(text.to_ascii_lower(byte));
        }
        let read := character_at(walk.bytes, walk.at);
        walk.at += read.count;
        walk.mapped = folded_of(read.value, walk.rules).or(mapped_to(read.value));
        walk.given = 0;
    }
    let character := walk.mapped.characters[walk.given];
    walk.given += 1;
    return character;
};

// The tables, each sorted by character and none overlapping, so the last entry that starts at or before a character is
// the only one that can hold it.

/// How many of `entries` start at or before `character`.
const started_count := fn(entries: Slice(*$Entry), character: u32, $start: fn(entry: *Entry) -> u32) -> u64 {
    let mut low: u64 = 0;
    let mut high := entries.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        if start(&entries[middle]) <= character {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    return low;
};

const range_of := fn(ranges: Slice(*CaseRange), character: u32) -> ?u32 {
    let started := started_count(ranges, character, fn(range) range.first);
    if started == 0 {
        return .none;
    }
    let range := &ranges[started - 1];
    let distance := character - range.first;
    if distance % range.step != 0 or distance / range.step >= range.count {
        return .none;
    }
    return convert.truncate(u32, s64.(character) + range.offset);
};

const long_of := fn(rows: Slice(*LongCase), character: u32) -> ?Mapped {
    let started := started_count(rows, character, fn(row) row.character);
    if started == 0 or rows[started - 1].character != character {
        return .none;
    }
    let to := &rows[started - 1].mapped;
    return Mapped.{ characters = .{ to[0], to[1], to[2] }, count = if to[2] == 0 { 2 } else { 3 } };
};

const is_in := fn(ranges: Slice(*CharacterRange), character: u32) -> b8 {
    let started := started_count(ranges, character, fn(range) range.first);
    return started > 0 and character <= ranges[started - 1].last;
};
