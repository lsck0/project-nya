//! The types a binary `.ns` file states, R-409: written from a type, read from a file and compared, which is how an old
//! file is read as a newer type and how `ns_difference` tells what became of each field.
//!
//! A program reaches `ns_difference` through `std/serde`; the rest is shared by the files of that directory.
scope ns_schema;

const .{ arena, convert, iter, list, math, meta, set, slice, text } := scope "std";
const .{ copy } := scope "std/memory";

const .{
    Error,
    Failure,
    Input,
    Names,
    Stopped,
    is_word,
    lost_key_help,
    output_restore,
    CALLS_MAX,
    FOUND_BYTES_MAX,
} := scope "std/serde/input";
const .{ binary_header_read } := scope "std/serde/ns";
const .{
    Serializable,
    Since,
    array_count,
    default_of,
    document_of,
    element_of,
    enum_names,
    has_keys,
    is_key,
    kept,
    name_find,
    part_secrecy,
    secrecy_of,
    shape_of,
    type_words,
    INTEGERS,
    SCALARS,
} := scope "std/serde/type";

/// In place of a type's number, a variant without a payload.
pub const PAYLOAD_NONE: u16 = 0xFFFF;

const TYPES_MAX: u64 = 65534;

const EntryKind := enum u8 {
    scalar;
    string;
    list;
    array;
    optional;
    structure;
    enumeration;
    alternatives;
    flags;
};

/// The bytes of a name at most, far past any that is written: a dump repeats a name wherever its type is met.
const NAME_BYTES_MAX: u16 = 255;

/// In the byte of an entry's kind: its values are `#secret`, as `secrecy_of` says.
const SECRET_BIT: u8 = 0x80;

/// A type of the schema.
pub const Entry := struct {
    kind: EntryKind;
    is_secret: b8 = false;
    /// Of a scalar, and of an enum's integer: its position in `SCALARS`.
    scalar: u64 = 0;
    /// Of an array.
    count: u32 = 0;
    /// The number of the element's type, of an option's payload, and of a set of flags' integer.
    element: u16 = 0;
    /// The enum of a set of flags.
    names: u16 = 0;
    /// The fields, values or variants.
    parts: Slice(*EntryPart) = .{};
    /// Of an enum: the positions of its parts by their values, for `part_of_value`.
    by_value: Slice(*u16) = .{};
};

pub const EntryPart := struct {
    name: String;
    number: u16 = PAYLOAD_NONE;
    is_secret: b8 = false;
    /// The bits of an enum's value, widened with zeros.
    value: u128 = 0;
};

/// A type as the schema tells it apart.
const Written := struct {
    type: type;
    is_secret: b8;
};

/// `is_part_secret` is for a payload whose variant is tagged, which the schema has no byte for.
const written_type := fn(T: type, is_part_secret: b8 = false) -> Written {
    let mut held := T;
    let is_secret := is_part_secret or secrecy_of(T) == .secret;
    loop limit iterations CALLS_MAX {
        switch shape_of(held) {
            case .pointer, .distinct_value, .written: {
                held = element_of(held);
            };
            case .text, .raw: {
                return .{ type = String, is_secret };
            };
            case .list, .set: {
                return .{ type = Slice(*element_of(held)), is_secret };
            };
            case .map: {
                return .{ type = Slice(*(meta.argument_types(held)[0], meta.argument_types(held)[1])), is_secret };
            };
            case _: {
                return .{ type = held, is_secret };
            };
        }
    }
};

/// Every type of the schema of `T`, in the order of their numbers.
const written_types := fn(T: type) -> Slice(*Written) {
    let mut found := list.DynamicArray(Written).create(meta.arena());
    written_reach(&mut found, T);
    if found.items.count > TYPES_MAX {
        meta.trap(.overflow, f"{type_words(T)} is built from more than {TYPES_MAX} types");
    }
    return found.items;
};

const written_reach := fn(found: *mut Written[], T: type, is_part_secret: b8 = false)
limit depth CALLS_MAX
{
    let written := written_type(T, is_part_secret);
    if found.items |> iter.any(fn[written](known) known.type == written.type and known.is_secret == written.is_secret) {
        return;
    }
    _ = kept(found.push(written));
    let Stored := written.type;
    switch shape_of(Stored) {
        case .list, .array, .optional: {
            written_reach(found, element_of(Stored));
        };
        case .structure, .tuple: {
            for field in meta.fields(Stored) {
                written_reach(found, field.type);
            }
        };
        case .alternatives: {
            for variant in meta.variants(Stored) {
                if variant.type != void {
                    written_reach(found, variant.type, part_secrecy(*variant) == .secret);
                }
            }
        };
        case .flags: {
            written_reach(found, flags_integer(Stored));
            written_reach(found, element_of(Stored));
        };
        case _: {};
    }
};

pub const enum_integer := fn(E: type) -> type {
    return meta.part_types(E)[0];
};

const flags_integer := fn(T: type) -> type {
    return switch meta.type_info(T).size {
        case 1: { u8 };
        case 2: { u16 };
        case 4: { u32 };
        case _: { u64 };
    };
};

const type_of := fn(_: $T) -> type {
    return T;
};

pub const number_push := fn(out: *mut u8[], value: $N) -> Result(void, arena.OutOfMemory) {
    out.append(meta.bytes(&value))!;
};

/// The schema's bytes, for a constant.
const schema_write := fn(T: type) -> Slice(*u8) {
    let written := written_types(T);
    let mut out := list.DynamicArray(u8).create(meta.arena());
    _ = kept(number_push(&mut out, convert.exact(u16, written.count)));
    for entry in written {
        let Stored := entry.type;
        let secret_bit := if entry.is_secret { SECRET_BIT } else { 0 };
        let kind: EntryKind = switch shape_of(Stored) {
            case .string: { .string };
            case .list: { .list };
            case .array: { .array };
            case .optional: { .optional };
            case .structure, .tuple: { .structure };
            case .enumeration: { .enumeration };
            case .alternatives: { .alternatives };
            case .flags: { .flags };
            case _: { .scalar };
        };
        _ = kept(out.push(meta.enum_value(kind) | secret_bit));
        switch kind {
            case .scalar: {
                name_push(&mut out, type_words(Stored));
            };
            case .string: {};
            case .list, .optional: {
                type_push(&mut out, written, element_of(Stored));
            };
            case .array: {
                _ = kept(number_push(&mut out, convert.exact(u32, array_count(Stored))));
                type_push(&mut out, written, element_of(Stored));
            };
            case .structure: {
                _ = kept(number_push(&mut out, convert.exact(u16, meta.fields(Stored).count)));
                for field in meta.fields(Stored) {
                    name_push(&mut out, field.name);
                    type_push(&mut out, written, field.type);
                    _ = kept(out.push(if part_secrecy(*field) == .secret { 1 } else { 0 }));
                }
            };
            case .enumeration: {
                // Its name and not its number, since the width of the values that follow depends on it.
                name_push(&mut out, type_words(enum_integer(Stored)));
                _ = kept(number_push(&mut out, convert.exact(u16, meta.values(Stored).count)));
                let names := enum_names(Stored);
                for (index, value) in meta.values(Stored) |> iter.enumerate() {
                    name_push(&mut out, names[index]);
                    _ = kept(number_push(&mut out, meta.enum_value(*value)));
                }
            };
            case .alternatives: {
                _ = kept(number_push(&mut out, convert.exact(u16, meta.variants(Stored).count)));
                for variant in meta.variants(Stored) {
                    name_push(&mut out, variant.name);
                    if variant.type == void {
                        _ = kept(number_push(&mut out, PAYLOAD_NONE));
                    } else {
                        type_push(&mut out, written, variant.type, part_secrecy(*variant) == .secret);
                    }
                }
            };
            case .flags: {
                type_push(&mut out, written, flags_integer(Stored));
                type_push(&mut out, written, element_of(Stored));
            };
        }
    }
    return out.items;
};

const name_push := fn(out: *mut u8[], name: String) {
    _ = kept(number_push(out, convert.exact(u16, name.count)));
    _ = kept(out.append(name.bytes()));
};

const type_push := fn(out: *mut u8[], known: Slice(*Written), T: type, is_part_secret: b8 = false) {
    let written := written_type(T, is_part_secret);
    for (number, entry) in known |> iter.enumerate() {
        if entry.type == written.type and entry.is_secret == written.is_secret {
            _ = kept(number_push(out, convert.exact(u16, number)));
        }
    }
};

/// What a reader knows of its own type, a constant.
const Own := struct {
    bytes: Slice(*u8);
    entries: Slice(*Entry);
    /// Per type: its name in nya, the names in its `removed`, and per field the version of its `Since`, 0 without one.
    words: Slice(*String);
    removed: Slice(*Slice(*String));
    since: Slice(*Slice(*u32));
    /// Per type: whether its fields are the keys of a `Keyed`.
    is_keyed: Slice(*b8);
};

/// In place of a version, a key that has a default, which a file of any version may lack.
const SINCE_ANY: u32 = u32.maximum;

const own_make := fn(T: type) -> Own {
    let bytes := schema_write(T);
    let mut input: Input = .{ memory = meta.arena(), bytes };
    let .value(entries) := schema_read(&mut input, bytes.count) else {
        // What is left after `Serializable` is the one rule on bytes: input bounds a count, so no part may be free.
        meta.trap(.unreachable, f"{type_words(T)}: {input.error(.stopped)}");
    };
    let mut words := list.DynamicArray(String).create(meta.arena());
    let mut removed := list.DynamicArray(Slice(*String)).create(meta.arena());
    let mut since := list.DynamicArray(Slice(*u32)).create(meta.arena());
    let mut is_keyed := list.DynamicArray(b8).create(meta.arena());
    for entry in written_types(T) {
        _ = kept(words.push(type_words(entry.type)));
        _ = kept(removed.push(document_of(entry.type).removed));
        let mut versions := list.DynamicArray(u32).create(meta.arena());
        if shape_of(entry.type) == .structure {
            unroll for field in meta.fields(entry.type) {
                let is_free := is_key(field) and default_of(field) is .some(_);
                let version := if let .some(since_tag) := meta.tag_find(field, Since) { since_tag.version } else { 0 };
                _ = kept(versions.push(if is_free { SINCE_ANY } else { version }));
            }
        }
        _ = kept(since.push(versions.items));
        _ = kept(is_keyed.push(shape_of(entry.type) == .structure and has_keys(entry.type)));
    }
    return .{
        bytes,
        entries,
        words = words.items,
        removed = removed.items,
        since = since.items,
        is_keyed = is_keyed.items,
    };
};

pub const own_of := fn(T: type) -> *Own {
    const OWN := own_make(T);
    return &OWN;
};

/// Reads the schema that ends at `end`, and refuses one that no type has: every number in range, every name a name and
/// once in its type, and nothing that takes no bytes, which a count could repeat for free.
pub const schema_read := fn(input: *mut Input, end: u64) -> Result(Slice(*Entry), Stopped) {
    let start := input.position;
    let count := input.number_take(u16)!;
    if count == 0 or count > input.bytes.count - input.position {
        input.position = start;
        return .error(input.stop_syntax("a count of types", f"{count}"));
    }
    let mut entries := list.DynamicArray(Entry).create(input.memory);
    entries.reserve(count)!;
    for _ in 0 .. count {
        _ = entries.push(entry_read(input, count)!)!;
    }
    if input.position != end {
        return .error(input.stop_syntax("the schema to end where the header says", "another end"));
    }
    for entry in entries.items {
        let is_whole := switch entry.kind {
            case .list, .array, .optional: { takes_bytes(&entries.items[entry.element]) };
            case .structure, .alternatives: {
                entry.parts
                    |> iter.all(
                        fn[entries](part) part.number == PAYLOAD_NONE or takes_bytes(&entries.items[part.number]),
                    )
            };
            case _: { true };
        };
        if not is_whole {
            let failure := input.failure_at(start, "parts that take bytes", "a type that takes none");
            return .error(input.stop(.corrupt(failure)));
        }
        let is_sound := switch entry.kind {
            case .scalar, .string, .optional, .list, .array, .structure, .alternatives: { true };
            case .enumeration: { entry.scalar < INTEGERS };
            case .flags: {
                let names := &entries.items[entry.names];
                let integer := &entries.items[entry.element];
                let is_integer := integer.kind == .scalar and integer.scalar < INTEGERS;
                is_integer and names.kind == .enumeration and names.parts.count <= SCALAR_BYTES[integer.scalar] * 8
            };
        };
        if not is_sound {
            return .error(input.stop_syntax("enums over integers, and flags within one", "a schema of no type"));
        }
    }
    return .value(entries.items);
};

const entry_read := fn(input: *mut Input, types_count: u16) -> Result(Entry, Stopped) {
    let start := input.position;
    let byte := input.number_take(u8)!;
    let .some(kind) := EntryKind.from_value(byte & ~SECRET_BIT) else {
        input.position = start;
        return .error(input.stop_syntax("a kind of type", f"{byte}"));
    };
    let mut entry: Entry = .{ kind, is_secret = (byte & SECRET_BIT) != 0 };
    switch kind {
        case .string: {};
        case .scalar: {
            entry.scalar = scalar_take(input)!;
        };
        case .list, .optional: {
            entry.element = type_take(input, types_count)!;
        };
        case .array: {
            entry.count = input.number_take(u32)!;
            entry.element = type_take(input, types_count)!;
        };
        case .flags: {
            entry.element = type_take(input, types_count)!;
            entry.names = type_take(input, types_count)!;
        };
        case .structure, .enumeration, .alternatives: {
            if kind == .enumeration {
                entry.scalar = scalar_take(input)!;
            }
            let parts_count := input.number_take(u16)!;
            let mut parts := list.DynamicArray(EntryPart).create(input.memory);
            let mut names: Names = .{};
            for _ in 0 .. parts_count {
                let place := input.position;
                let mut part: EntryPart = .{ name = name_take(input)! };
                if not names.add(part.name, input.scratch())! {
                    input.position = place;
                    return .error(input.stop_syntax("each name once", f"{part.name} again"));
                }
                if kind == .structure {
                    part.number = type_take(input, types_count)!;
                    part.is_secret = boolean_take(input)!;
                } else if kind == .enumeration {
                    part.value = bits_take(input, SCALAR_BYTES[entry.scalar])!;
                } else {
                    let number_at := input.position;
                    if input.number_take(u16)! != PAYLOAD_NONE {
                        input.position = number_at;
                        part.number = type_take(input, types_count)!;
                    }
                }
                _ = parts.push(part)!;
            }
            entry.parts = parts.items;
            if kind == .enumeration {
                entry.by_value = values_sort(input, parts.items)!;
            }
        };
    }
    return .value(entry);
};

const values_sort := fn(input: *mut Input, parts: Slice(*EntryPart)) -> Result(Slice(*u16), Stopped) {
    let order := input.memory.push_uninitialized(u16, parts.count)!;
    for index in 0 .. parts.count {
        order[index] = convert.exact(u16, index);
    }
    slice.sort_unstable_by(order, fn[parts](left, right) parts[*left].value < parts[*right].value);
    for index in 1 .. math.max(order.count, 1) {
        if parts[order[index]].value == parts[order[index - 1]].value {
            return .error(input.stop_syntax("each value of an enum once", f"that of {parts[order[index]].name} again"));
        }
    }
    return .value(order);
};

/// The position of the enum's value with these bits, found by halving, since a list may hold a value of a large enum
/// in every byte.
pub const part_of_value := fn(entry: *Entry, bits: u128) -> ?u64 {
    let mut first: u64 = 0;
    let mut end := entry.by_value.count;
    // Fewer than 2^16 values.
    while first < end limit iterations 17 {
        let middle := (first + end) / 2;
        let position := entry.by_value[middle];
        let value := entry.parts[position].value;
        if value == bits {
            return .some(position);
        }
        if value < bits {
            first = middle + 1;
        } else {
            end = middle;
        }
    }
    return .none;
};

/// The least bytes a value of `T` takes in the binary form, at least one, which bounds a count by the bytes left.
pub const encoded_bytes_min := fn(T: type) -> u64
limit depth CALLS_MAX
{
    return switch shape_of(T) {
        case .boolean, .optional: { 1 };
        case .integer, .float, .enumeration, .flags: { meta.type_info(T).size };
        case .character, .string, .text, .raw, .list, .set, .map: { 4 };
        case .pointer, .distinct_value, .written: { encoded_bytes_min(element_of(T)) };
        case .array: { math.max(array_count(T), 1) * encoded_bytes_min(element_of(T)) };
        case .structure, .tuple: {
            let mut bytes: u64 = 0;
            for field in meta.fields(T) {
                bytes += encoded_bytes_min(field.type);
            }
            math.max(bytes, 1)
        };
        case _: { 2 };
    };
};

/// Per type of `SCALARS`.
pub const SCALAR_NAMES: String[_] = scalar_names();

pub const SCALAR_BYTES: u64[_] = scalar_bytes();

const scalar_names := fn() -> String[SCALARS.count] {
    let mut names: String[SCALARS.count] = .{};
    for (index, S) in SCALARS[..] |> iter.enumerate() {
        names[index] = type_words(*S);
    }
    return names;
};

const scalar_bytes := fn() -> u64[SCALARS.count] {
    let mut sizes: u64[SCALARS.count] = .{};
    for (index, S) in SCALARS[..] |> iter.enumerate() {
        sizes[index] = if *S == b1 { 1 } else { meta.type_info(*S).size };
    }
    return sizes;
};

const takes_bytes := fn(entry: *Entry) -> b8 {
    return switch entry.kind {
        case .structure: { entry.parts.count > 0 };
        case .array: { entry.count > 0 };
        case _: { true };
    };
};

const name_take := fn(input: *mut Input) -> Result(String, Stopped) {
    let start := input.position;
    let count := input.number_take(u16)!;
    let bytes := input.take(count, "a name")!;
    // A dump writes names as they are, so nothing but a name may pass.
    if count == 0 or count > NAME_BYTES_MAX or not (bytes |> iter.all(fn(byte) is_word(*byte))) {
        input.position = start;
        return .error(input.stop_syntax(f"a name of at most {NAME_BYTES_MAX} bytes", "other text"));
    }
    return .value(text.from_utf8(bytes).or(""));
};

const scalar_take := fn(input: *mut Input) -> Result(u64, Stopped) {
    let start := input.position;
    let name := name_take(input)!;
    let .some(scalar) := name_find(SCALAR_NAMES[..], name) else {
        input.position = start;
        return .error(input.stop_syntax("a scalar type", name));
    };
    return .value(scalar);
};

const type_take := fn(input: *mut Input, types_count: u16) -> Result(u16, Stopped) {
    let start := input.position;
    let number := input.number_take(u16)!;
    if number >= types_count {
        input.position = start;
        return .error(input.stop_syntax(f"a type below {types_count}", f"{number}"));
    }
    return .value(number);
};

pub const boolean_take := fn(input: *mut Input) -> Result(b8, Stopped) {
    let byte := input.number_take(u8)!;
    if byte > 1 {
        input.position -= 1;
        return .error(input.stop_syntax("0 or 1", f"{byte}"));
    }
    return .value(byte == 1);
};

pub const bits_take := fn(input: *mut Input, width: u64) -> Result(u128, Stopped) {
    let mut bits: u128 = 0;
    copy(meta.bytes_mut(&mut bits)[..width], input.take(width, "an integer")!);
    return .value(bits);
};

pub const character_take := fn(input: *mut Input) -> Result(char, Stopped) {
    let number := input.number_take(u32)!;
    let .some(character) := char.from(number) else {
        input.position -= 4;
        return .error(input.stop_syntax("a character's number", f"{number}"));
    };
    return .value(character);
};

/// The position of `name` in the parts, tried first at `hint`, as `name_find` does.
const part_find := fn(parts: Slice(*EntryPart), name: String, hint: u64) -> ?u64 {
    if hint < parts.count and parts[hint].name == name {
        return .some(hint);
    }
    for (position, part) in parts |> iter.enumerate() {
        if part.name == name {
            return .some(position);
        }
    }
    return .none;
};

/// A type of a file in nya's words, as far as a schema tells: it holds no name of a struct, an enum or a union.
pub const entry_words := fn(entries: Slice(*Entry), number: u16) -> String {
    let mut out := text.Buffer.create(context.temporary);
    let mut held := number;
    let mut suffix := "";
    for _ in 0 .. ENTRY_WORDS_DEPTH {
        let entry := &entries[held];
        switch entry.kind {
            case .list: {
                _ = out.write("Slice(*");
                suffix = f"){suffix}";
                held = entry.element;
            };
            case .array: {
                suffix = f"[{entry.count}]{suffix}";
                held = entry.element;
            };
            case .optional: {
                _ = out.write("?");
                held = entry.element;
            };
            case .flags: {
                _ = out.write("flags(");
                suffix = f"){suffix}";
                held = entry.names;
            };
            case .scalar: {
                return f"{out.view()}{SCALAR_NAMES[entry.scalar]}{suffix}";
            };
            case .string: {
                return f"{out.view()}String{suffix}";
            };
            case .structure, .enumeration, .alternatives: {
                let word: String = switch entry.kind {
                    case .structure: { "struct" };
                    case .enumeration: { "enum" };
                    case _: { "union" };
                };
                _ = out.write(word);
                _ = out.write(" { ");
                for (index, part) in entry.parts[..math.min(entry.parts.count, ENTRY_WORDS_PARTS)] |> iter.enumerate() {
                    _ = out.write(if index > 0 { ", " } else { "" });
                    _ = out.write(text.truncate(part.name, ENTRY_WORDS_NAME_BYTES));
                }
                let rest := if entry.parts.count > ENTRY_WORDS_PARTS { ", ..." } else { "" };
                return f"{out.view()}{rest} }{suffix}";
            };
        }
    }
    return f"{out.view()}...{suffix}";
};

const ENTRY_WORDS_DEPTH := 8;
const ENTRY_WORDS_PARTS: u64 = 4;
const ENTRY_WORDS_NAME_BYTES: u64 = 32;

/// The steps of a path in the schema that a difference shows, the last ones.
const PATH_STEPS_MAX: u64 = 16;

// Comparing a file's schema with a type's

/// A type of the file met where the reader's type has one of its own.
const Pair := struct {
    file: u16;
    own: u16;
    /// The pair it was reached from, and by which name. `[]` stands for every element.
    above: ?u64 = .none;
    name: String = "";
    is_secret: b8 = false;
};

/// What a read of the file does about a difference.
const Outcome := enum {
    /// Goes on.
    passes;
    refuses_type;
    refuses_unknown;
    refuses_missing;
};

const Comparison := struct {
    file: Slice(*Entry);
    own: *Own;
    version: u32;
    input: *mut Input;
    /// Takes a line per difference. Without it the first one a read refuses ends the comparison.
    out: ?*mut text.Buffer = .none;
    count: u32 = 0;
    pairs: list.DynamicArray(Pair);
    /// The pairs of numbers already met, each as its file number and its own, 16 bits each. No more are held than are
    /// reached, so a file that states many types and reaches few costs few bytes.
    met: set.Set(u32);
};

pub const comparison_run := fn(
    file: Slice(*Entry),
    own: *Own,
    version: u32,
    input: *mut Input,
    out: ?*mut text.Buffer,
) -> Result(u32, Stopped) {
    let mut comparison: Comparison = .{
        file,
        own,
        version,
        input,
        out,
        pairs = list.DynamicArray(Pair).create(input.scratch()),
        met = set.Set(u32).create(input.scratch()),
    };
    comparison.reach(.{ file = 0, own = 0 })!;
    let mut index: u64 = 0;
    while index < comparison.pairs.items.count limit none {
        comparison.pair_compare(index)!;
        index += 1;
    }
    return .value(comparison.count);
};

const Comparison.reach := fn(comparison: *mut Comparison, pair: Pair) -> Result(void, Stopped) {
    let key := (u32.(pair.file) << 16) | u32.(pair.own);
    if comparison.met.insert(key)! {
        _ = comparison.pairs.push(pair)!;
    }
};

/// `inventory[].count`, and `...count` for one of more than `PATH_STEPS_MAX` steps.
const Comparison.path := fn(comparison: *Comparison, index: u64, name: String) -> String {
    let mut path := text.truncate(name, FOUND_BYTES_MAX);
    let mut at: ?u64 = .some(index);
    let mut steps: u64 = 0;
    // As long as the file makes it.
    while let .some(position) := at limit iterations PATH_STEPS_MAX {
        let pair := &comparison.pairs.items[position];
        if pair.name.count > 0 {
            let has_point := path.count > 0 and not text.starts_with(path, "[");
            let point := if has_point { "." } else { "" };
            path = f"{text.truncate(pair.name, FOUND_BYTES_MAX)}{point}{path}";
        }
        at = pair.above;
        steps += 1;
        if steps == PATH_STEPS_MAX {
            break;
        }
    }
    return if at is .some(_) { f"...{path}" } else { path };
};

const Comparison.failure_make := fn(
    comparison: *Comparison,
    index: u64,
    name: String,
    expected: String,
    found: String,
) -> Result(Failure, arena.OutOfMemory) {
    let input := comparison.input;
    let mut failure := input.failure_at(input.position, expected, found);
    let nearest := if name.count > 0 { name } else { comparison.pairs.items[index].name };
    failure.path = comparison.path(index, name).copy(input.memory)!;
    failure.name = text.truncate(nearest, FOUND_BYTES_MAX).copy(input.memory)!;
    return .value(failure);
};

pub const Comparison.note := fn(
    comparison: *mut Comparison,
    outcome: Outcome,
    index: u64,
    name: String,
    in_file: String,
    in_type: String,
    consequence: String,
) -> Result(void, Stopped) {
    comparison.count += 1;
    if let .some(out) := comparison.out {
        out.write(f"{comparison.path(index, name)}: {in_file} in the file, {in_type} in the type")!;
        out.write(if consequence.count > 0 { ": " } else { "" })!;
        out.write(f"{consequence}\n")!;
        return .{};
    }
    if outcome == .passes {
        return .{};
    }
    let failure := comparison.failure_make(index, name, in_type, in_file)!;
    return .error(
        comparison.input.stop(
            switch outcome {
                case .refuses_unknown: { .unknown_field(failure) };
                case .refuses_missing: { .missing_field(failure) };
                case _: { .type_differs(failure) };
            },
        ),
    );
};

const Comparison.pair_compare := fn(comparison: *mut Comparison, index: u64) -> Result(void, Stopped) {
    let pair := comparison.pairs.items[index];
    let theirs := &comparison.file[pair.file];
    let ours := &comparison.own.entries[pair.own];
    let is_as_large := switch ours.kind {
        case .scalar: { theirs.scalar == ours.scalar };
        case .array: { theirs.count == ours.count };
        case _: { true };
    };
    if theirs.kind != ours.kind or not is_as_large {
        let in_file := entry_words(comparison.file, pair.file);
        return comparison.note(.refuses_type, index, "", in_file, comparison.own.words[pair.own], "refused");
    }
    switch ours.kind {
        case .scalar, .string: {};
        case .list, .array: {
            comparison.reach(.{ file = theirs.element, own = ours.element, above = .some(index), name = "[]" })!;
        };
        case .optional: {
            comparison.reach(.{ file = theirs.element, own = ours.element, above = .some(index) })!;
        };
        case .flags: {
            comparison.reach(.{ file = theirs.names, own = ours.names, above = .some(index) })!;
        };
        case .structure: {
            comparison.fields_compare(index, pair, theirs, ours)!;
        };
        case .enumeration, .alternatives: {
            comparison.names_compare(index, theirs, ours)!;
        };
    }
};

const Comparison.fields_compare := fn(
    comparison: *mut Comparison,
    index: u64,
    pair: Pair,
    theirs: *Entry,
    ours: *Entry,
) -> Result(void, Stopped) {
    let own := comparison.own;
    for (position, part) in theirs.parts |> iter.enumerate() {
        if let .some(found) := part_find(ours.parts, part.name, position) {
            let number := ours.parts[found].number;
            comparison.reach(.{ file = part.number, own = number, above = .some(index), name = part.name })!;
            continue;
        }
        let is_removed := name_find(own.removed[pair.own], part.name) is .some(_);
        let is_lost_key := own.is_keyed[pair.own];
        let is_passed := is_removed or (is_lost_key and comparison.input.skipped is .some(_));
        if is_lost_key and not is_removed {
            // Here and not at each value, of which one byte may be all that the file has.
            let words := own.words[pair.own];
            if let .some(skipped) := comparison.input.lost_key_room(words, part.name)! {
                let failure := comparison.failure_make(index, part.name, f"a field of {words}", part.name)!;
                _ = skipped.push(.unknown_field(failure))!;
            } else if comparison.out is .none and comparison.input.skipped is .none {
                let failure := comparison.failure_make(index, part.name, lost_key_help(words), part.name)!;
                return .error(comparison.input.stop(.unknown_field(failure)));
            }
        }
        let outcome: Outcome = if is_passed { .passes } else { .refuses_unknown };
        let in_type := if is_removed { "removed" } else { "absent" };
        let consequence := if is_removed {
            "skipped"
        } else if is_lost_key {
            "refused without `skipped`"
        } else {
            "refused"
        };
        comparison.note(outcome, index, part.name, entry_words(comparison.file, part.number), in_type, consequence)!;
    }
    for (position, part) in ours.parts |> iter.enumerate() {
        if part_find(theirs.parts, part.name, position) is .some(_) {
            continue;
        }
        let since := if own.since[pair.own].count > position { own.since[pair.own][position] } else { 0 };
        let has_default := since > comparison.version;
        let outcome: Outcome = if has_default { .passes } else { .refuses_missing };
        let words := own.words[part.number];
        let in_type := if since > 0 and since != SINCE_ANY { f"{words}, since {since}" } else { words };
        let consequence := if has_default { "takes its default" } else { "refused" };
        comparison.note(outcome, index, part.name, "absent", in_type, consequence)!;
    }
};

/// The values of an enum and the variants of a union, which matter only where a value has one.
const Comparison.names_compare := fn(
    comparison: *mut Comparison,
    index: u64,
    theirs: *Entry,
    ours: *Entry,
) -> Result(void, Stopped) {
    let words := if ours.kind == .enumeration { "a value" } else { "a variant" };
    for (position, part) in theirs.parts |> iter.enumerate() {
        let .some(found) := part_find(ours.parts, part.name, position) else {
            comparison.note(.passes, index, part.name, words, "absent", "refused where it stands")!;
            continue;
        };
        if ours.kind == .enumeration {
            continue;
        }
        let number := ours.parts[found].number;
        if (part.number == PAYLOAD_NONE) != (number == PAYLOAD_NONE) {
            let payload := if number == PAYLOAD_NONE { "no payload" } else { comparison.own.words[number] };
            let in_file := if part.number == PAYLOAD_NONE { "no payload" } else {
                entry_words(comparison.file, part.number)
            };
            comparison.note(.refuses_type, index, part.name, in_file, payload, "refused")!;
        } else if number != PAYLOAD_NONE {
            comparison.reach(.{ file = part.number, own = number, above = .some(index), name = part.name })!;
        }
    }
    for (position, part) in ours.parts |> iter.enumerate() {
        if part_find(theirs.parts, part.name, position) is .none {
            comparison.note(.passes, index, part.name, "absent", words, "")!;
        }
    }
};

/// Compares the types a binary `.ns` file was written with against `T`, and writes a line for each difference that says
/// what a read does about it. Returns how many there are. An error leaves `out` as it was.
pub const ns_difference := fn(
    T: type,
    bytes: Slice(*u8),
    out: *mut text.Buffer,
    source: String = "",
) -> Result(u32, Error)
requires T: Serializable
{
    let mut input: Input = .{ memory = context.temporary, bytes, source };
    let before := *out;
    return switch difference_write(T, &mut input, out) {
        case .value(count): { .value(count) };
        case .error(stopped): {
            output_restore(out, before);
            .error(input.error(stopped))
        };
    };
};

const difference_write := fn(T: type, input: *mut Input, out: *mut text.Buffer) -> Result(u32, Stopped) {
    let header := binary_header_read(input)!;
    let file := schema_read(input, header.start + header.schema_bytes)!;
    const VERSION := document_of(T).version;
    let mut count: u32 = 0;
    if header.data_version != VERSION {
        let consequence := if header.data_version > VERSION { ": refused" } else { "" };
        out.write(f"version: {header.data_version} in the file, {VERSION} in the type{consequence}\n")!;
        count += 1;
    }
    return .value(count + comparison_run(file, own_of(T), header.data_version, input, .some(out))!);
};
