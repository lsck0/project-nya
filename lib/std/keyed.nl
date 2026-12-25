//! `Keyed(Key, Value)`: one value for every value of an enum, so a lookup never fails. A key that is added later starts
//! at the value's default, or does not compile where `Keyed.from` fills the table with a `switch` that lacks it. The
//! catalogs, resistances and stats of the rules and the gameplay are all this one type.
//!
//! ```nya
//! const Stat := enum { strength; armor; };
//! let mut stats: Keyed(Stat, f32) = .{};
//! stats[.armor] = 4.0;
//! ```
//!
//! A document of `std/serde` holds one by the names of its keys, `{ strength = 0.0, armor = 4.0 }`, so the enum may be
//! reordered between two versions of a save and, for a reader that asks for `skipped`, shrink. In `.ns` it may grow
//! where `Value` has a default. JSON takes that default with `absent = .fill` alone, and to `.nc` a key left out is an
//! error.
scope keyed;

const convert := scope "std/convert";
const io := scope "std/io";
const iter := scope "std/iter";
const meta := scope "std/meta";
const text := scope "std/text";
const error := scope "std/error";

pub const Keyed := struct(Key: type, Value: type) {
    /// In the order the enum declares its values.
    values: Value[meta.values(Key).count] = .{};
} requires Key: Enumeration;

/// A table filled by one function, a constant where the call is one.
pub const Keyed.from := fn(Key: type, Value: type, $value_of: fn(key: Key) -> Value) -> Keyed(Key, Value) {
    let mut table: Keyed(Key, Value) = .{};
    for position in 0 .. table.values.count {
        table.values[position] = value_of(meta.values(Key)[position]);
    }
    return table;
};

pub const Keyed.(_[_]) := fn(table: *Keyed($Key, $Value), key: Key) -> *Value {
    return &table.values[position_of(key)];
};

pub const Keyed.(_[_]) := fn(table: *mut Keyed($Key, $Value), key: Key) -> *mut Value {
    return &mut table.values[position_of(key)];
};

pub const Walk := struct(Key: type, Pointer: type) {
    start: ?Pointer;
    count: u64;
    position: u64 = 0;
};

pub const Walk.Item := (Key, Pointer);

pub const Keyed.walk := fn(table: *Keyed($Key, $Value)) -> Walk(Key, *Value) {
    let count := table.values.count;
    return .{ start = if count == 0 { .none } else { .some(&table.values[0]) }, count };
};

pub const Keyed.walk := fn(table: *mut Keyed($Key, $Value)) -> Walk(Key, *mut Value) {
    let count := table.values.count;
    return .{ start = if count == 0 { .none } else { .some(&mut table.values[0]) }, count };
};

pub const Walk.next := fn(walk: *mut Walk($Key, $Pointer)) -> ?(Key, Pointer) {
    let .some(start) := walk.start else {
        return .none;
    };
    if walk.position == walk.count {
        return .none;
    }
    let position := walk.position;
    walk.position += 1;
    return .some((meta.values(Key)[position], meta.element(start, position)));
};

pub const Walk.walk := fn(walk: Walk($Key, $Pointer)) -> Walk(Key, Pointer) {
    return walk;
};

/// Where `key` stands among the values its enum declares. An enum whose integers are the positions needs no search; for
/// another the search is unrolled into one comparison for each value, which the code generator turns into a jump or a
/// lookup, so a lookup costs the same whichever the enum.
pub const position_of := fn(key: $Key) -> u64
requires Key: Enumeration
{
    const COUNTS_UP := counts_up(Key);
    if COUNTS_UP {
        return convert.exact(u64, meta.enum_value(key));
    }
    unroll for (position, value) in meta.values(Key) |> iter.enumerate() {
        if value == key {
            return position;
        }
    }
    meta.trap(.unreachable, "a closed enum holds a value it does not name");
};

/// Whether the enum's integers are the positions of its values, as they are where it states none.
const counts_up := fn(Key: type) -> b8 {
    let keys := meta.values(Key);
    for position in 0 .. keys.count {
        if convert.checked(u64, meta.enum_value(keys[position])).or(u64.maximum) != position {
            return false;
        }
    }
    return true;
};

pub const name_of := fn(key: $Key) -> String
requires Key: Enumeration
{
    unroll for variant in meta.variants(Key) {
        if variant.value == key {
            return variant.name;
        }
    }
    meta.trap(.unreachable, "a closed enum holds a value it does not name");
};

pub const key_named := fn(Key: type, name: String) -> ?Key
requires Key: Enumeration
{
    unroll for variant in meta.variants(Key) {
        if name == variant.name {
            return .some(variant.value);
        }
    }
    return .none;
};

/// `.{ strength = 12.0, armor = 4.0 }`
pub const Keyed.format := fn(
    table: *Keyed($Key, $Value),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error)
requires Value: Formattable
{
    out.write(".{")!;
    let mut separator := " ";
    for (key, value) in table {
        out.write(f"{separator}{name_of(key)} = {value}")!;
        separator = ", ";
    }
    out.write(" }")!;
};
