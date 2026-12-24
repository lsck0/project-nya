//! `flags(E)`: a set over the closed enum `E` of at most 64 values, a bit for each in the order they are declared, held
//! in the smallest word that has them all. One enum names a single choice and its set alike, R-204.
//!
//! ```nya
//! const Permission := enum { read; write; execute; };
//! const Permissions := flags(Permission);
//!
//! let given: Permissions = .{ .read, .write };
//! if .execute in given { ... }
//! io.println(f"{given | .{ .execute }}");
//! ```
scope flags;

const bits := scope "std/bits";
const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const keyed := scope "std/keyed";
const meta := scope "std/meta";
const queries := scope "std/sql";
const text := scope "std/text";

/// The word is stated where the layout is an ABI's or a file's: `flags(Permission, u32)`.
pub const flags := fn(E: type, Word: type = word_of(E)) -> type {
    return Flags(E, Word);
};

@opaque
pub const Flags := struct(E: type, Word: type) {
    word: Word = 0;
} requires E: Enumeration and Word: Unsigned and Word.bits <= 64 and meta.values(E).count <= Word.bits;

const word_of := fn(E: type) -> type {
    let count := meta.values(E).count;
    return if count <= 8 { u8 } else if count <= 16 { u16 } else if count <= 32 { u32 } else { u64 };
};

/// `.{ .read, .write }`
pub const Flags.(.{ _ }) := fn(T: type, literal: meta.Literal) -> meta.Code {
    if not literal.is_list {
        return meta.storage_literal(T, literal);
    }
    let mut built := quote { $T.none };
    for element in literal.elements {
        built = quote { $built.with($element) };
    }
    return built;
};

pub const Flags.none: Self = meta.zero(Self);

pub const Flags.all: Self = Self.of(meta.values(Self.E));

/// The set of a list known only at run time.
pub const Flags.of := fn(values: Slice(*$E)) -> Flags(E, $Word) {
    let mut set: Flags(E, Word) = .none;
    for value in values {
        set.word |= bit_of(Word, value);
    }
    return set;
};

pub const Flags.(_ | _) := fn(left: Flags($E, $Word), right: Flags(E, Word)) -> Flags(E, Word) {
    return .{ word = left.word | right.word };
};

pub const Flags.(_ & _) := fn(left: Flags($E, $Word), right: Flags(E, Word)) -> Flags(E, Word) {
    return .{ word = left.word & right.word };
};

pub const Flags.(_ ^ _) := fn(left: Flags($E, $Word), right: Flags(E, Word)) -> Flags(E, Word) {
    return .{ word = left.word ^ right.word };
};

/// The values not in `set`, so no set holds a bit that names no value.
pub const Flags.(~_) := fn(set: Flags($E, $Word)) -> Flags(E, Word) {
    return Flags(E, Word).all ^ set;
};

/// Whether `right` has all of `left`. Two sets may each lack something of the other, so neither is `<=`.
pub const Flags.(_ <= _) := fn(left: Flags($E, $Word), right: Flags(E, Word)) -> b8 {
    return (left.word & ~right.word) == 0;
};

pub const Flags.(_ in _) := fn(value: $E, set: Flags(E, $Word)) -> b8 {
    return (set.word & bit_of(Word, value)) != 0;
};

pub const Flags.with := fn(set: Flags($E, $Word), value: E) -> Flags(E, Word) {
    return .{ word = set.word | bit_of(Word, value) };
};

pub const Flags.without := fn(set: Flags($E, $Word), value: E) -> Flags(E, Word) {
    return .{ word = set.word & ~bit_of(Word, value) };
};

/// The set without every value of `taken`.
pub const Flags.without := fn(set: Flags($E, $Word), taken: Flags(E, Word)) -> Flags(E, Word) {
    return .{ word = set.word & ~taken.word };
};

pub const Flags.is_empty := fn(set: Flags($E, $Word)) -> b8 {
    return set.word == 0;
};

pub const Flags.count := fn(set: Flags($E, $Word)) -> u64 {
    return convert.exact(u64, bits.count_ones(set.word));
};

/// In the order `E` declares them. The walk has its own copy, so the set may change under it.
pub const Flags.walk := fn(set: Flags($E, $Word)) -> Walk(E, Word) {
    return .{ rest = set.word };
};

pub const Walk := struct(E: type, Word: type) {
    rest: Word;
};

pub const Walk.Item := E;

pub const Walk.next := fn(walk: *mut Walk($E, $Word)) -> ?E {
    if walk.rest == 0 {
        return .none;
    }
    let position := convert.exact(u64, bits.trailing_zeros(walk.rest));
    walk.rest &= walk.rest - 1;
    return .some(meta.values(E)[position]);
};

pub const Walk.walk := fn(walk: Walk($E, $Word)) -> Walk(E, Word) {
    return walk;
};

const bit_of := fn(Word: type, value: $E) -> Word {
    return Word.(1) << keyed.position_of(value);
};

// As text, which a file keeps, so one written before a value was added still reads.

/// `.{ .read, .write }`, and `.{}` for the empty set.
pub const Flags.format := fn(
    set: *Flags($E, $Word),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    if set.is_empty() {
        out.write(".{}")!;
        return;
    }
    let mut separator := ".{ ";
    for value in *set {
        out.write(f"{separator}.{keyed.name_of(value)}")!;
        separator = ", ";
    }
    out.write(" }")!;
};

pub const ParseError := union {
    /// Not `.{ ... }`, or a value in it without its dot.
    malformed;
    /// A name `E` does not have, or no longer has. It is never left out: a set of what is forbidden would forbid less.
    unknown: String;
};

/// Reads what `format` writes.
pub const Flags.parse := fn(words: String) -> Result(Flags($E, $Word), ParseError) {
    let opened := text.strip_prefix(text.trim(words), ".{").or_error(.malformed)!;
    let within := text.trim(text.strip_suffix(opened, "}").or_error(.malformed)!);
    let mut set: Flags(E, Word) = .none;
    if within.count == 0 {
        return .value(set);
    }
    for part in text.split(within, ',') {
        let name := text.strip_prefix(text.trim(part), ".").or_error(.malformed)!;
        set = set.with(keyed.key_named(E, name).or_error(.unknown(name))!);
    }
    return .value(set);
};

/// A column holds the text, so a query matches a whole set and no single value of one.
pub const Flags.to_sql := fn(set: *Flags($E, $Word)) -> queries.Value {
    return .text(f"{set}");
};

pub const Flags.from_sql := fn(value: queries.Value) -> Result(Flags($E, $Word), queries.Mismatch) {
    let words := String.from_sql(value)!;
    return Flags(E, Word).parse(words).or_error(.mismatch);
};
