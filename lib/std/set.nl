//! `Set(K)`: members in the order they were inserted, each once. For a set over an enum `std/flags` has one word.
scope set;

const arena := scope "std/arena";
const error := scope "std/error";
const io := scope "std/io";
const list := scope "std/list";
const map := scope "std/map";
const meta := scope "std/meta";
const text := scope "std/text";

pub const Set := struct(K: type) {
    entries: map.Map(K, void);
} requires K: Hashable + Equatable;

/// `map.MapOptions` say how the members are hashed; `hashing = .fast` is unsafe for members that a stranger can choose.
pub const Set.create := fn(options: map.MapOptions, site: meta.Location = meta.caller()) -> Set($K) {
    return .{ entries = .create(options, site) };
};

pub const Set.create := fn(memory: *mut arena.Arena, site: meta.Location = meta.caller()) -> Set($K) {
    return .{ entries = .create(memory, site) };
};

/// Makes room for `capacity` members in all.
pub const Set.reserve := fn(
    members: *mut Set($K),
    capacity: u64,
    site: meta.Location = meta.caller(),
) -> Result(void, arena.OutOfMemory) {
    members.entries.reserve(capacity, site)!;
};

/// Whether `member` is new.
pub const Set.insert := fn(
    members: *mut Set($K),
    member: K,
    site: meta.Location = meta.caller(),
) -> Result(b8, arena.OutOfMemory) {
    let count_before := members.entries.count;
    members.entries.put(member, .{}, site)!;
    return members.entries.count > count_before;
};

pub const Set.contains := fn(members: *Set($K), member: K) -> b8 {
    return members.entries.contains(member);
};

/// Whether it was there.
pub const Set.remove := fn(members: *mut Set($K), member: K) -> b8 {
    return members.entries.remove(member) is .some(_);
};

pub const Set.retain := fn(members: *mut Set($K), $keep: fn(member: *K) -> b8) {
    members.entries.retain(fn(entry) keep(entry.0));
};

pub const Set.clear := fn(members: *mut Set($K)) {
    members.entries.clear();
};

pub const Set.count := fn(members: *Set($K)) -> u64 {
    return members.entries.count;
};

pub const Set.copy := fn(
    members: *Set($K),
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Set(K), arena.OutOfMemory) {
    return .value(.{ entries = members.entries.copy(memory, site)! });
};

pub const Set.numbers := fn(members: *Set($K)) -> map.Numbers {
    return members.entries.numbers();
};

pub const Set.growth := fn(members: *Set($K)) -> ?list.Growth {
    return members.entries.growth();
};

pub const Set.verify := fn(members: *Set($K)) -> Result(void, union { broken: list.Broken; }) {
    members.entries.verify()!;
};

/// `.{ 1, 2 }`
pub const Set.format := fn(members: *Set($K), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error)
requires K: Formattable
{
    let mut separator := ".{ ";
    for member in members {
        out.write(separator)!;
        list.item_write(out, member)!;
        separator = ", ";
    }
    out.write(if members.entries.count == 0 { ".{}" } else { " }" })!;
};

/// Inserting or removing during the walk traps, as in `std/map`.
pub const Set.walk := fn(members: *Set($K)) -> Walk(K) {
    return .{ entries = members.entries.walk() };
};

pub const Walk := struct(K: type) {
    entries: map.Walk(K, void);
};

pub const Walk.Item := *K;

pub const Walk.next := fn(walk: *mut Walk($K)) -> ?*K {
    let (member, _) := walk.entries.next()?;
    return .some(member);
};

pub const Walk.walk := fn(walk: Walk($K)) -> Walk(K) {
    return walk;
};
