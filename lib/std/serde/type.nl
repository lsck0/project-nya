//! Shared by the files of `std/serde`, and nothing of it is a program's to import: `std/serde` names what is.
//!
//! What a type is in a document, derived at compile time: its shape, its names, what it reaches and what of it is
//! `#secret`.
scope type;

const .{ arena, container, convert, flags, handle, iter, keyed, list, map, meta, set, text } := scope "std";
const .{ secret } := scope "std/text";

const .{ Input, Stopped, is_whitespace, is_word, CALLS_MAX } := scope "std/serde/input";

/// The version of a type's data, and the fields it no longer has. A file has the version of its root type; a struct
/// below the root carries the tag for its own `removed`.
pub const Document := struct {
    version: u32 = 0;
    removed: Slice(*String) = .{};
};

/// On a field a later version added: a file of a lower one leaves it out and gives it its default.
pub const Since := struct {
    version: u32;
};

pub const document_of := fn(T: type) -> Document {
    return meta.tag_find(T, Document).or(.{});
};

/// Any one JSON value, kept as its text: what a program passes on without knowing its shape. JSON holds it as it stands
/// and the nya forms as a string, and either way it is checked to be one value, nested no deeper than any other.
pub const Raw := struct {
    text: String;
};

/// How a document holds a type.
pub const Shape := enum {
    boolean;
    integer;
    float;
    character;
    string;
    /// The type attaches its own `parse` and `format`, and is their text.
    text;
    /// `Raw`.
    raw;
    enumeration;
    /// A `flags(E)`.
    flags;
    optional;
    pointer;
    distinct_value;
    /// The type attaches its own `Serializable`, and is the type that names. Or a `Keyed`, which is `keyed_fields`.
    written;
    structure;
    tuple;
    alternatives;
    /// Any number of elements.
    list;
    /// As many elements as the type says: an array or a vector.
    array;
    /// A list of its members, each once.
    set;
    map;
    /// No document holds it.
    unsupported;
};

/// The types a document holds, R-237, induced for every type whose parts are members. A type that is written as another
/// attaches three functions: `written_as`, which names that type, `written: fn(value: *Self) -> W` and
/// `from_written: fn(written: W) -> ?Self`, `.none` for one it refuses.
pub const Serializable := struct {};

pub const Serializable.written_as: fn() -> type;

/// A raw writing pointer, a function, a handle, a lock or an `@opaque` type without a way of its own is no member, and
/// neither is what holds one, nor a union with a `requires`, which nothing can ask before it stands.
pub const Serializable.induced := fn(T: type) -> type
requires meta.require(unsupported_help(T) == "", unsupported_help(T))
{
    return T;
};

/// The first part of a type that no document can hold, for the error at the call, and "" where it has none.
const unsupported_help := fn(T: type) -> String {
    let reached := types_of(T);
    for (index, Part) in reached.types |> iter.enumerate() {
        if shape_of(*Part) != .unsupported {
            continue;
        }
        let path := types_located(T).paths[index];
        let place := if path == "" { "the value" } else { f"`{path}`" };
        let union_help := convert.union_help(*Part);
        if union_help != "" {
            return kept(f"{place}: {union_help}".copy(meta.arena()));
        }
        let name := meta.type_info(*Part).name;
        let reason := if has_mark(*Part, "opaque") {
            "is `@opaque`, so its module alone makes one: there, attach `written_as`, `written` and `from_written`, or `parse` and `format`"
        } else if is_machinery(meta.generic(*Part)) {
            "shows only its insides to a document: keep its values in a list or a map"
        } else {
            "is a type that no document holds"
        };
        return kept(f"{place} has the type `{name}`, which {reason}".copy(meta.arena()));
    }
    return "";
};

/// The integers, the floats and the rest, in this order.
pub const SCALARS: type[_] = .{ u8, u16, u32, u64, u128, s8, s16, s32, s64, s128, f16, f32, f64, b8, b1, char };

pub const INTEGERS: u64 = 10;
pub const NUMBERS: u64 = 13;

pub const shape_of := fn(T: type) -> Shape {
    if T == b1 or T == b8 {
        return .boolean;
    }
    if T == f16 or T == f32 or T == f64 {
        return .float;
    }
    if SCALARS[..INTEGERS] |> iter.any(fn(N) *N == T) {
        return .integer;
    }
    if T == char {
        return .character;
    }
    if T == String {
        return .string;
    }
    if T == Raw {
        return .raw;
    }
    for mark in meta.marks(T) {
        if mark.name == "not" and mark.arguments |> iter.any(fn(shape) shape.type == Serializable) {
            return .unsupported;
        }
    }
    let generic := meta.generic(T);
    if generic == flags.Flags {
        // Before what it attaches, a `parse` and a `format` among it.
        return .flags;
    }
    if generic == keyed.Keyed or meta.is_attached(T, "written_as") {
        return .written;
    }
    if meta.is_attached(T, "parse") and meta.is_attached(T, "format") {
        return .text;
    }
    if generic == Option {
        return .optional;
    }
    if generic == Slice {
        return if pointer_of(meta.argument_types(T)[0]).is_mutable { .unsupported } else { .list };
    }
    if generic == list.DynamicArray or generic == list.Fixed {
        return .list;
    }
    if generic == map.Map {
        return .map;
    }
    if generic == set.Set {
        return .set;
    }
    if is_machinery(generic) {
        return .unsupported;
    }
    if has_mark(T, "opaque") {
        // It has no way of its own, or it would be `.written` or `.text`. Its fields are its module's alone, R-133: a
        // document that filled them would forge the proof that such a value is.
        return .unsupported;
    }
    if has_mark(T, "c_union") {
        // It says nowhere which variant it holds.
        return .unsupported;
    }
    return switch meta.kind(T) {
        case .array, .vector: { .array };
        case .distinct: { .distinct_value };
        case .pointer: { if pointer_of(T).is_mutable { .unsupported } else { .pointer } };
        case .enum: { .enumeration };
        case .tuple: { .tuple };
        case .struct, .union: {
            // Only `Parts` lets a clause be asked first, and a union and a struct with a `b1` have none.
            if is_asked(T) and not convert.has_parts(T) {
                .unsupported
            } else if meta.kind(T) is .union {
                .alternatives
            } else {
                .structure
            }
        };
        case _: { .unsupported };
    };
};

/// The containers a program works with and does not keep. As structs their slots, links and counts would show, and a
/// document could break the order they rest on.
const is_machinery := fn(generic: type) -> b8 {
    return generic == container.Ring or generic == container.Queue or generic == container.Heap or
        generic == container.Cache or generic == handle.Pool;
};

pub const has_mark := fn(T: type, name: String) -> b8 {
    return meta.marks(T) |> iter.any(fn[name](mark) mark.name == name);
};

/// What a struct is read into, field by field, before `convert.checked` makes the `T`.
pub const parts_of := fn(T: type) -> type {
    return if convert.has_parts(T) { convert.Parts(T) } else { T };
};

/// Whether a value of the type may be refused once all of its parts are read.
const is_asked := fn(T: type) -> b8 {
    return meta.clause(T).count > 0 or has_mark(T, "niche");
};

/// What the `#secret` tags of a type make of its values, R-208. `secrecy_of` and `part_secrecy` are the one place that
/// asks for a tag, and `Input.step_begin` the one that carries the answer down a walk. Below the outermost secret
/// nothing shows, in no error, log, dump or difference: no name, key, count, variant or position.
pub const Secrecy := enum {
    open;
    /// Something in the value is a secret, so the value is not shown whole.
    holds;
    secret;
};

/// What a writer puts for a `#secret` value. A save that silently lost a password would be as bad as a leak, so the
/// call that writes a type with one says which it means.
pub const Secrets := enum {
    /// It does not compile.
    refused;
    /// For what is shown: `<redacted>`, a string in JSON, a bare word in `.ns` text, and one byte, 0, in the binary form.
    redact;
    /// For what is read back: the value itself.
    write;
};

/// The entry of a writer's clause: no type with a secret is written without a word on it.
pub const are_secrets_settled := fn(T: type, secrets: Secrets) -> b8 {
    return secrets != .refused or secrecy_of(T) == .open;
};

pub const SECRETS_HELP := "the type holds a `#secret`: pass `.redact` behind the options for what is shown, `.write` for what is read back";

/// A type that attaches its own text, or is written as a type without a tag, puts what its fields hold where no tag tells
/// it apart, so it is one secret as soon as it reaches one.
pub const secrecy_of := fn(T: type) -> Secrecy
limit depth CALLS_MAX
{
    let mut held := T;
    loop limit iterations CALLS_MAX {
        if is_tagged(held) {
            return .secret;
        }
        let shape := shape_of(held);
        if (shape == .text or shape == .written) and meta.holds_secret(held) {
            if shape == .text or secrecy_of(element_of(held)) == .open {
                return .secret;
            }
        }
        if shape == .map or shape == .set {
            // A key is a name in a path and in a message, so a secret one hides the whole map.
            if secrecy_of(meta.argument_types(held)[0]) != .open {
                return .secret;
            }
        }
        if shape != .optional and shape != .pointer and shape != .distinct_value and shape != .written {
            break;
        }
        held = element_of(held);
    }
    return if types_of(held).types |> iter.any(fn(Part) holds_tagged(*Part)) { .holds } else { .open };
};

/// Of a field, or of a variant with a payload, which may carry the tag itself.
pub const part_secrecy := fn(part: meta.FieldInfo) -> Secrecy {
    return if is_tagged(part) { .secret } else { secrecy_of(part.type) };
};

const is_tagged := fn(target: $D) -> b8 {
    return meta.tag_find(target, secret) is .some(_);
};

const holds_tagged := fn(T: type) -> b8 {
    if is_tagged(T) {
        return true;
    }
    return switch shape_of(T) {
        case .structure: { meta.fields(T) |> iter.any(fn(field) is_tagged(*field)) };
        case .alternatives: { meta.variants(T) |> iter.any(fn(variant) is_tagged(*variant)) };
        case .text, .written: { meta.holds_secret(T) };
        case _: { false };
    };
};

/// A `b1` is read and written as the `b8` it widens to, since no pointer reaches it.
pub const stored := fn(T: type) -> type {
    return if T == b1 { b8 } else { T };
};

/// What a list, set, array, option, pointer or distinct type is over.
pub const element_of := fn(T: type) -> type {
    if is_keyed(T) {
        return keyed_fields(T);
    } else if shape_of(T) == .written {
        return T.written_as();
    }
    return switch meta.kind(T) {
        case .pointer: { pointer_of(T).target };
        case .distinct, .vector: { meta.part_types(T)[0] };
        case _: {
            if meta.generic(T) == Slice {
                pointer_of(meta.argument_types(T)[0]).target
            } else {
                meta.argument_types(T)[0]
            }
        };
    };
};

const pointer_of := fn(T: type) -> meta.Pointer {
    let .some(pointer) := meta.pointer(T) else {
        unreachable("a pointer has a target");
    };
    return pointer;
};

/// The elements an array or a vector has.
pub const array_count := fn(T: type) -> u64 {
    // A vector of three lanes takes the room of four, R-045, so its size does not tell.
    return if meta.kind(T) is .vector { T.count } else { meta.argument_values(T)[0] };
};

/// The most bytes a `text.Fixed` holds.
pub const text_capacity := fn(T: type) -> u64
requires meta.generic(T) == text.Fixed
{
    return meta.argument_values(T)[0];
};

/// Every type a value of `T` reaches, `T` first and each once, with the path it was first met at.
const ReachedTypes := struct {
    types: Slice(*type);
    paths: Slice(*String);
};

/// The types alone, which every call asks for: their `paths` are all empty.
pub const types_of := fn(T: type) -> ReachedTypes {
    return types_reach(T, false);
};

/// The same types in the same order, each with its path, for an error that names where it was met.
pub const types_located := fn(T: type) -> ReachedTypes {
    return types_reach(T, true);
};

const types_reach := fn(T: type, has_paths: b8) -> ReachedTypes {
    let mut found := list.DynamicArray(type).create(meta.arena());
    let mut paths := list.DynamicArray(String).create(meta.arena());
    type_reach(&mut found, &mut paths, T, "");
    let mut index: u64 = 0;
    while index < found.items.count limit none {
        let Part := found.items[index];
        let path := paths.items[index];
        switch shape_of(Part) {
            case .optional, .pointer, .distinct_value, .written, .list, .array, .set, .flags: {
                type_reach(&mut found, &mut paths, element_of(Part), path);
            };
            case .map: {
                type_reach(&mut found, &mut paths, meta.argument_types(Part)[0], path);
                type_reach(&mut found, &mut paths, meta.argument_types(Part)[1], path);
            };
            case .structure, .tuple: {
                for field in meta.fields(Part) {
                    type_reach(&mut found, &mut paths, field.type, path_join(path, field.name, has_paths));
                }
            };
            case .alternatives: {
                for variant in meta.variants(Part) {
                    if variant.type != void {
                        type_reach(&mut found, &mut paths, variant.type, path_join(path, variant.name, has_paths));
                    }
                }
            };
            case _: {};
        }
        index += 1;
    }
    return .{ types = found.items, paths = paths.items };
};

pub const type_reach := fn(found: *mut type[], paths: *mut String[], T: type, path: String) {
    if not (found.items |> iter.any(fn[T](known) *known == T)) {
        _ = kept(found.push(T));
        _ = kept(paths.push(path));
    }
};

/// Only the paths of `types_located` are built: a path is a string made in the compiler's arena for each type.
const path_join := fn(path: String, name: String, has_paths: b8) -> String {
    if not has_paths {
        return "";
    }
    return if path.count == 0 { name } else { kept(f"{path}.{name}".copy(meta.arena())) };
};

/// Compile time code alone calls it, whose arena is the compiler's memory.
pub const kept := fn(result: Result($T, arena.OutOfMemory)) -> T {
    let .value(value) := result else {
        meta.trap(.out_of_memory, "the compile time arena is full");
    };
    return value;
};

/// The names of an enum's values, in declaration order.
pub const enum_names := fn(E: type) -> Slice(*String) {
    let mut names := list.DynamicArray(String).create(meta.arena());
    for variant in meta.type_info(E).variants {
        _ = kept(names.push(variant.name));
    }
    return names.items;
};

/// Whether the values of `E` are 0, 1, 2 and so on in the order of their names, so that a value is its own index.
const are_values_dense := fn(E: type) -> b8 {
    for (index, known) in meta.values(E) |> iter.enumerate() {
        let .some(number) := convert.checked(u64, meta.enum_value(*known)) else {
            return false;
        };
        if number != index {
            return false;
        }
    }
    return true;
};

pub const enum_name := fn(value: $E) -> ?String {
    const NAMES := enum_names(E);
    const IS_DENSE := are_values_dense(E);
    if IS_DENSE {
        let at := convert.checked(u64, meta.enum_value(value))?;
        return if at < NAMES.count { .some(NAMES[at]) } else { .none };
    }
    for (index, known) in meta.values(E) |> iter.enumerate() {
        if *known == value {
            return .some(NAMES[index]);
        }
    }
    return .none;
};

pub const enum_name_expect := fn(value: $E, input: *mut Input) -> Result(String, Stopped) {
    let .some(name) := enum_name(value) else {
        return .error(input.stop_value(f"a named value of {type_words(E)}", f"{meta.enum_value(value)}"));
    };
    return .value(name);
};

pub const variant_name := fn(value: *$U) -> String {
    return meta.type_info(U).variants[meta.enum_value(meta.variant(*value))].name;
};

pub const field_names := fn(T: type) -> Slice(*String) {
    let mut names := list.DynamicArray(String).create(meta.arena());
    for field in meta.fields(T) {
        _ = kept(names.push(field.name));
    }
    return names.items;
};

/// The position of `name`, looked for first at `hint`, behind the last one found, since a document's names most often
/// come in the order they were declared.
pub const name_find := fn(names: Slice(*String), name: String, hint: u64 = 0) -> ?u64 {
    if hint < names.count and names[hint] == name {
        return .some(hint);
    }
    for (position, known) in names |> iter.enumerate() {
        if *known == name {
            return .some(position);
        }
    }
    return .none;
};

/// The type as an error names it and an `.nc` declaration states it: `u16`, `Theme`, `?u32`, without the scopes in
/// front of a name.
pub const type_words := fn(T: type) -> String {
    const WORDS := kept(scopes_drop(type_name(T), meta.arena()));
    return WORDS;
};

const type_name := fn(T: type) -> String {
    if meta.kind(T) is .struct {
        for field in meta.fields(T) {
            if let .some(key) := meta.tag_find(*field, KeyField) {
                return key.of;
            }
        }
    }
    return meta.type_info(T).name;
};

/// Without spaces and without each name a `.` follows.
pub const scopes_drop := fn(name: String, to: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let mut out := text.Buffer.create(to);
    let bytes := name.bytes();
    let mut word: u64 = 0;
    for index in 0 .. bytes.count {
        let byte := bytes[index];
        if is_word(byte) {
            continue;
        }
        if byte != '.' {
            out.write(name[word .. index])!;
            if not is_whitespace(byte) {
                out.write(name[index ..= index])!;
            }
        }
        word = index + 1;
    }
    out.write(name[word..])!;
    return .value(out.view());
};

/// Whether some value of `F`, written bare in an option, would read as an absent one or as a `.some`, which is where
/// `is_ambiguous` has to look at the value. A peer may send the fields of a struct in any order, `some` first.
pub const can_be_ambiguous := fn(F: type, is_json: b8) -> b8 {
    return switch shape_of(F) {
        case .optional: { true };
        case .pointer, .distinct_value, .written: { can_be_ambiguous(element_of(F), is_json) };
        case .enumeration: { not is_json and name_find(enum_names(F), "none") is .some(_) };
        case .alternatives: {
            meta.variants(F)
                |> iter.any(
                    fn[is_json](variant) if variant.type == void {
                        variant.name == "none" and not is_json
                    } else {
                        variant.name == "some"
                    },
                )
        };
        case .structure: { is_json and meta.fields(F) |> iter.any(fn(field) field.name == "some") };
        case .map, .raw: { is_json };
        case _: { false };
    };
};

// A `Keyed` in a document is a struct with a field for each key. Its values by position would go to other keys as soon
// as the enum is reordered, without an error.

/// The tag of such a field.
const KeyField := struct {
    /// The `Keyed`, which an error names in place of the struct made for it.
    of: String;
};

pub const is_keyed := fn(T: type) -> b8 {
    return meta.generic(T) == keyed.Keyed;
};

const keyed_fields := fn(T: type) -> type {
    let mut fields := list.DynamicArray(meta.FieldInfo).create(meta.arena());
    for name in enum_names(meta.argument_types(T)[0]) {
        let tag: KeyField = .{ of = meta.type_info(T).name };
        _ = kept(fields.push(meta.field_tagged(meta.field_make(*name, meta.argument_types(T)[1]), meta.any(&tag))));
    }
    return meta.struct_make(fields.items);
};

pub const keyed_make := fn(T: type, fields: element_of(T)) -> T {
    let mut made := meta.unwritten(T);
    unroll for (index, field) in meta.fields(element_of(T)) |> iter.enumerate() {
        made.values[index] = meta.field_get(fields, field);
    }
    return made;
};

pub const is_key := fn(field: meta.FieldInfo) -> b8 {
    return meta.tag_find(field, KeyField) is .some(_);
};

/// Whether the fields of a struct are the keys of a `Keyed`.
pub const has_keys := fn(T: type) -> b8 {
    return meta.fields(T) |> iter.any(fn(field) is_key(*field));
};

/// What a field is given where its struct says so, and a key where `Value` has a default.
pub const default_of := fn($field: meta.FieldInfo) -> ?field.type {
    if not is_key(field) {
        return meta.field_default(field);
    } else if not has_default(field.type) {
        return .none;
    } else if meta.generic(field.type) == Option {
        return .some(.none);
    } else {
        return .some(meta.default(field.type));
    }
};

/// Whether a `Keyed` made without values has one of the type for each key: a declared default, or a number's zero. An
/// enum's first value is no default, since nobody said so.
const has_default := fn(T: type) -> b8
limit depth CALLS_MAX
{
    if meta.generic(T) == Option or meta.generic(T) == Slice or T == String {
        return true;
    } else if meta.generic(T) == flags.Flags {
        // The empty set.
        return true;
    } else if has_mark(T, "opaque") {
        // It comes from its own `from_written` or `parse` alone.
        return false;
    } else if is_keyed(T) {
        // Its one field declares `.{}`, whatever the values are.
        return has_default(meta.argument_types(T)[1]);
    }
    return switch meta.kind(T) {
        case .integer, .float, .boolean: { true };
        case .struct: {
            let mut is_whole := true;
            unroll for field in meta.fields(T) {
                is_whole = is_whole and meta.field_default(field) is .some(_);
            }
            is_whole
        };
        case .array: { array_count(T) == 0 or has_default(element_of(T)) };
        case .tuple: { meta.fields(T) |> iter.all(fn(field) has_default(field.type)) };
        // A predicate or a niche may refuse the base's.
        case .distinct: { not is_asked(T) and has_default(element_of(T)) };
        case _: { false };
    };
};

/// What a distinct type and one with its own `Serializable` are written as.
pub const base_get := fn(value: *$T) -> element_of(T) {
    if is_keyed(T) {
        let mut fields := meta.unwritten(element_of(T));
        unroll for (index, field) in meta.fields(element_of(T)) |> iter.enumerate() {
            meta.field_set(&mut fields, field, value.values[index]);
        }
        return fields;
    } else if shape_of(T) == .written {
        return value.written();
    } else {
        return element_of(T).(*value);
    }
};
