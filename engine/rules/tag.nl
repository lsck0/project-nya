//! Tags that nest: an enum of the program's whose values may stand under one another. A set that holds `burning` also
//! has `status` when `burning` stands under it, so an immunity to every status names one tag.
//!
//! ```nya
//! const Tag := enum { status; burning; frozen; undead; };
//! const Tag.parent := fn(tag: *Tag) -> ?Tag {
//!     return if *tag == .burning or *tag == .frozen { .some(.status) } else { .none };
//! };
//! let mut tags: tag.Set(Tag) = .{};
//! tags.add(.burning);
//! assert tags.has(.status);
//! ```
scope tag;

const .{ bits, io, list, meta, text } := scope "std";
const error := scope "std/error";
const keyed := scope "std/keyed";

pub const TAGS_MAX: u64 = 256;
const WORDS: u64 = TAGS_MAX / 64;

/// An enum whose values may stand under one another. An enum that attaches no `parent` is a flat one.
pub const Nested := struct {} requires Self: Enumeration;

pub const Nested.parent := fn(value: *Self) -> ?Self {
    _ = value;
    return .none;
};

pub const Set := struct(Tag: type) {
    words: u64[WORDS] = .{};
} requires Tag: Nested and meta.values(Tag).count <= TAGS_MAX;

// A document holds the names, `.{ burning, undead }`, so a tag added or moved in the enum changes no save, where the
// words would name a tag by its place. A name the enum has no longer is treated as in any list: `std/serde` leaves it
// out where the reader asks for what it skipped, and refuses the document otherwise.
const Names := fn(Tag: type) -> type {
    return list.Fixed(Tag, meta.values(Tag).count);
};

pub const Set.written_as := fn() -> type {
    return Names(Self.Tag);
};

pub const Set.written := fn(set: *Set($Tag)) -> Names(Tag) {
    let mut names: Names(Tag) = .{};
    for value in *set {
        if names.push(value) is .error(_) {
            meta.trap(.unreachable, "a set holds each tag once");
        }
    }
    return names;
};

pub const Set.from_written := fn(names: list.Fixed($Tag, $count)) -> ?Set(Tag) {
    return .some(.of(names.view()));
};

/// For every tag itself and all that stand under it.
const under := fn(Tag: type) -> keyed.Keyed(Tag, u64[WORDS]) {
    let mut masks: keyed.Keyed(Tag, u64[WORDS]) = .{};
    for value in meta.values(Tag) {
        let position := keyed.position_of(*value);
        let mut above: ?Tag = .some(*value);
        // A chain longer than there are tags is a loop, and traps, so a constant over one does not compile.
        while let .some(ancestor) := above limit iterations TAGS_MAX {
            masks[ancestor][position / 64] |= u64.(1) << (position % 64);
            above = ancestor.parent();
        }
    }
    return masks;
};

pub const Set.of := fn(tags: Slice(*$Tag)) -> Set(Tag) {
    let mut set: Set(Tag) = .{};
    for value in tags {
        set.add(*value);
    }
    return set;
};

pub const Set.add := fn(set: *mut Set($Tag), value: Tag) {
    let position := keyed.position_of(value);
    set.words[position / 64] |= u64.(1) << (position % 64);
};

/// Takes `value` itself out; the ones under it stay.
pub const Set.remove := fn(set: *mut Set($Tag), value: Tag) {
    let position := keyed.position_of(value);
    set.words[position / 64] &= ~(u64.(1) << (position % 64));
};

/// Whether `value` or one under it is in the set.
pub const Set.has := fn(set: *Set($Tag), value: Tag) -> b8 {
    const MASKS := under(Tag);
    let mask := &MASKS[value];
    let mut found: u64 = 0;
    for word in 0 .. WORDS {
        found |= set.words[word] & (*mask)[word];
    }
    return found != 0;
};

/// Whether `value` itself is in the set.
pub const Set.has_exactly := fn(set: *Set($Tag), value: Tag) -> b8 {
    let position := keyed.position_of(value);
    return ((set.words[position / 64] >> (position % 64)) & 1) == 1;
};

pub const Set.is_empty := fn(set: *Set($Tag)) -> b8 {
    return *set == Set(Tag).{};
};

/// Whether the set has every tag of `wanted`, by itself or by one under it. It costs a few words for each tag wanted,
/// however many tags there are.
pub const Set.has_all := fn(set: *Set($Tag), wanted: Set(Tag)) -> b8 {
    for value in wanted {
        if not set.has(value) {
            return false;
        }
    }
    return true;
};

pub const Set.has_any := fn(set: *Set($Tag), wanted: Set(Tag)) -> b8 {
    for value in wanted {
        if set.has(value) {
            return true;
        }
    }
    return false;
};

pub const Set.(_ | _) := fn(left: Set($Tag), right: Set(Tag)) -> Set(Tag) {
    let mut joined := left;
    for word in 0 .. WORDS {
        joined.words[word] |= right.words[word];
    }
    return joined;
};

/// The tags of `set` that are not in `removed`.
pub const Set.without := fn(set: Set($Tag), removed: Set(Tag)) -> Set(Tag) {
    let mut left := set;
    for word in 0 .. WORDS {
        left.words[word] &= ~removed.words[word];
    }
    return left;
};

pub const Walk := struct(Tag: type) {
    /// The tags still to come, and the word they are looked for in.
    rest: u64[WORDS];
    word: u64 = 0;
};

pub const Walk.Item := Tag;

pub const Set.walk := fn(set: *Set($Tag)) -> Walk(Tag) {
    return .{ rest = set.words };
};

pub const Walk.next := fn(walk: *mut Walk($Tag)) -> ?Tag {
    while walk.word < WORDS limit iterations WORDS + 1 {
        let left := walk.rest[walk.word];
        if left != 0 {
            walk.rest[walk.word] = left & (left - 1);
            return .some(meta.values(Tag)[walk.word * 64 + bits.trailing_zeros(left)]);
        }
        walk.word += 1;
    }
    return .none;
};

pub const Walk.walk := fn(walk: Walk($Tag)) -> Walk(Tag) {
    return walk;
};

/// What a set must have, must have one of and must not have. An empty `any` asks nothing.
pub const Query := struct(Tag: type) {
    all: Set(Tag) = .{};
    any: Set(Tag) = .{};
    none: Set(Tag) = .{};
};

pub const Query.matches := fn(query: *Query($Tag), set: *Set(Tag)) -> b8 {
    return set.has_all(query.all) and (query.any.is_empty() or set.has_any(query.any)) and not set.has_any(query.none);
};

/// `.{ burning, undead }`
pub const Set.format := fn(set: *Set($Tag), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(".{")!;
    let mut separator := " ";
    for value in *set {
        out.write(f"{separator}{keyed.name_of(value)}")!;
        separator = ", ";
    }
    out.write(" }")!;
};
