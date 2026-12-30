//! Shared by the files of `std/serde`, and nothing of it is a program's to import: `std/serde` names what is.
//!
//! The one walk over a type that JSON, `.ns` text and `.nc` are read by, and the one that writes the first two.
scope walk;

const .{ arena, convert, io, iter, list, math, meta, slice, text } := scope "std";
const exact := scope "std/serde/exact";

const .{
    Error,
    Escapes,
    Input,
    Mark,
    Names,
    Step,
    Stopped,
    lost_key_help,
    CALLS_MAX,
    REDACTED,
} := scope "std/serde/input";
const .{ number_unexpected, raw_begins_option, raw_check } := scope "std/serde/json";
const .{ NsWriter } := scope "std/serde/ns_text";
const .{
    Secrecy,
    Since,
    array_count,
    base_get,
    can_be_ambiguous,
    default_of,
    document_of,
    element_of,
    enum_name_expect,
    enum_names,
    field_names,
    has_keys,
    is_key,
    is_keyed,
    kept,
    keyed_make,
    name_find,
    part_secrecy,
    parts_of,
    secrecy_of,
    shape_of,
    text_capacity,
    stored,
    type_words,
    types_of,
    variant_name,
} := scope "std/serde/type";

// Reading a type from text. `R` is the reader of JSON, of `.ns` text or of `.nc`, whose calls have the same names and
// differ in how their form spells a value. Each is called where a value starts, and answers `.none` for one that an
// error `check` noted, or a branch an `if` of an `.nc` file does not take, left without a value. No such value is stored
// anywhere, so nothing looks into it: what it stands in has none either.

/// An object or a list being read or written.
pub const Container := struct {
    count: u64 = 0;
    /// The members of an `.nc` literal.
    members: Slice(*Member) = .{};
    /// Where its layout starts, in `.ns` text being written, and the literal itself in `.nc`.
    group: u32 = 0;
    /// The byte that ends it in a text being read.
    close: u8 = '}';
};

/// A part of an `.nc` literal, or a hole of an `f"..."`.
pub const Member := struct {
    /// A field's, or the text before a hole.
    name: String = "";
    offset: u64;
    value: u32;
};

/// A member whose value comes next.
pub const Found := struct {
    name: String;
    /// Of the name.
    offset: u64;
};

pub const Variant := struct {
    name: String;
    offset: u64;
    has_payload: b8;
};

pub const Presence := enum {
    none;
    bare;
    /// `.some(...)`, closed by `option_close`.
    wrapped;
};

/// What `NcReader.expression_read` found: a literal that takes its type from its place, or the value.
pub const Expressed := union(T: type) {
    literal;
    value: ?T;
};

/// Reads the value of a field, an element or, without a step, the root, and under `check` steps over one that failed.
pub const child_read := fn(T: type, reader: *mut $R, step: ?*Step, $secrecy: Secrecy) -> Result(?T, Stopped)
limit depth CALLS_MAX
{
    let input := &mut reader.input;
    input.frame_begin()!;
    defer input.frame_end();
    let mark := input.mark();
    defer input.step_end(mark.place);
    _ = input.step_begin(step, secrecy, type_words(T));
    input.values += if step is .some(_) { 1 } else { 0 };
    input.branch = .none;
    let read: Result(?T, Stopped) = if is_left_out(reader, secrecy) {
        .error(input.stop_redacted())
    } else {
        resolved_read(T, reader)
    };
    if let .error(stopped) := read {
        input.memory_note(stopped);
        input.recover(stopped, mark)!;
        // Stepping over it is a step into it as well.
        _ = input.step_begin(step, secrecy, type_words(T));
        reader.skip()!;
    }
    input.branch = mark.branch;
    return .value(read.or(.none));
};

/// Whether the document says of the value at the front that it was written without it. An `.nc` file is written by a
/// person, who has no word for that.
pub const is_left_out := fn(reader: *$R, $secrecy: Secrecy) -> b8 {
    if R.HAS_EXPRESSIONS {
        return false;
    } else {
        return reader.is_redacted(secrecy == .secret);
    }
};

/// Steps over a value that gave an unknown name to `skipped`, from its start.
const unknown_skip := fn(
    reader: *mut $R,
    stopped: Stopped,
    mark: Mark,
    step: *Step,
    $secrecy: Secrecy,
    words: String,
) -> Result(void, Stopped) {
    reader.input.unknown_skip(stopped, mark)!;
    let before := reader.input.step_begin(.some(step), secrecy, words);
    defer reader.input.step_end(before);
    reader.skip()!;
};

/// An `.nc` expression that is no literal gives its value at once.
pub const resolved_read := fn(T: type, reader: *mut $R) -> Result(?T, Stopped)
limit depth CALLS_MAX
{
    if R.HAS_EXPRESSIONS {
        if let .value(value) := reader.expression_read(T)! {
            return .value(value);
        }
    }
    return value_read(T, reader);
};

const value_read := fn(T: type, reader: *mut $R) -> Result(?T, Stopped)
limit depth CALLS_MAX
{
    const SHAPE := shape_of(T);
    let input := &mut reader.input;
    input.frame_begin()!;
    defer input.frame_end();
    if SHAPE == .boolean {
        return .value(.some(if reader.boolean_read()! { true } else { false }));
    } else if SHAPE == .integer {
        return .value(.some(reader.integer_read(T)!));
    } else if SHAPE == .float {
        return .value(.some(reader.float_read(T)!));
    } else if SHAPE == .character {
        return .value(.some(reader.character_read()!));
    } else if SHAPE == .string {
        return .value(.some(reader.string_read("String")!.copy(input.memory)!));
    } else if SHAPE == .text {
        return .value(.some(text_make(T, reader.string_read(text_words(T))!, input)!));
    } else if SHAPE == .raw {
        return .value(.some(.{ text = reader.raw_read()!.copy(input.memory)! }));
    } else if SHAPE == .enumeration {
        return .value(.some(enum_read(T, reader)!));
    } else if SHAPE == .flags {
        return flags_read(T, reader);
    } else if SHAPE == .optional {
        let presence := reader.option_read()!;
        if presence == .none {
            return .value(.some(.none));
        }
        let held := resolved_read(element_of(T), reader)!;
        if presence == .wrapped {
            reader.payload_close()!;
        }
        let .some(value) := held else {
            return .value(.none);
        };
        return .value(.some(.some(value)));
    } else if SHAPE == .pointer {
        input.enter()!;
        let held := resolved_read(element_of(T), reader)!;
        input.leave();
        let .some(value) := held else {
            return .value(.none);
        };
        let room := input.memory.push_uninitialized(element_of(T), 1)!;
        room[0] = value;
        return .value(.some(&room[0]));
    } else if SHAPE == .distinct_value or SHAPE == .written {
        let .some(base) := resolved_read(element_of(T), reader)! else {
            return .value(.none);
        };
        return .value(.some(base_make(T, base, input)!));
    } else if SHAPE == .structure {
        return structure_read(T, reader);
    } else if SHAPE == .tuple {
        const PARTS := meta.fields(T);
        let mut out := meta.unwritten(T);
        let mut is_whole := true;
        let mut container := reader.list_open(true, type_words(T))!;
        unroll for (index, part) in PARTS |> iter.enumerate() {
            element_expect(reader, &mut container, PARTS.count, index)!;
            let step: Step = .{ above = input.path, index = .some(index), offset = reader.value_offset() };
            if let .some(value) := child_read(part.type, reader, .some(&step), part_secrecy(part))! {
                meta.field_set(&mut out, part, value);
            } else {
                is_whole = false;
            }
        }
        list_end(reader, &mut container, PARTS.count)!;
        return .value(if is_whole { .some(out) } else { .none });
    } else if SHAPE == .array {
        const COUNT := array_count(T);
        const E := element_of(T);
        let mut out := meta.unwritten(T);
        let mut is_whole := true;
        let mut container := reader.list_open(false, type_words(T))!;
        for index in 0 .. COUNT {
            element_expect(reader, &mut container, COUNT, index)!;
            let step: Step = .{ above = input.path, index = .some(index), offset = reader.value_offset() };
            if let .some(value) := child_read(E, reader, .some(&step), secrecy_of(E))! {
                out[index] = value;
            } else {
                is_whole = false;
            }
        }
        list_end(reader, &mut container, COUNT)!;
        return .value(if is_whole { .some(out) } else { .none });
    } else if SHAPE == .list {
        let .some(items) := elements_read(element_of(T), type_words(T), reader)! else {
            return .value(.none);
        };
        return .value(.some(list_make(T, items, input)!));
    } else if SHAPE == .set {
        let .some(members) := elements_read(element_of(T), type_words(T), reader)! else {
            return .value(.none);
        };
        return .value(.some(set_make(T, members.items, input)!));
    } else if SHAPE == .map {
        return map_read(T, reader);
    } else {
        return union_read(T, reader);
    }
};

/// What an error calls the text of a type with its own `parse`.
pub const text_words := fn(T: type) -> String {
    const WORDS := kept(
        (if meta.generic(T) == text.Fixed {
            f"a String of at most {text_capacity(T)} bytes"
        } else {
            f"the text of {type_words(T)}"
        }).copy(meta.arena()),
    );
    return WORDS;
};

pub const text_make := fn(T: type, held: String, input: *mut Input) -> Result(T, Stopped) {
    let .value(value) := T.parse(held.copy(input.memory)!) else {
        return .error(input.stop_value(text_words(T), held));
    };
    return .value(value);
};

const flags_read := fn(T: type, reader: *mut $R) -> Result(?T, Stopped)
limit depth CALLS_MAX
{
    let input := &mut reader.input;
    let mut values: T = .{};
    let mut container := reader.list_open(false, type_words(T))!;
    while reader.element_next(&mut container)! limit none {
        let mark := input.mark();
        switch enum_read(element_of(T), reader) {
            case .value(value): {
                if value in values {
                    return .error(input.stop(.syntax(input.failure_here("each name once", "a name again"))));
                }
                values = values.with(value);
            };
            case .error(stopped): {
                input.unknown_skip(stopped, mark)!;
                reader.skip()!;
            };
        }
    }
    return .value(.some(values));
};

const elements_read := fn(E: type, expected: String, reader: *mut $R) -> Result(?list.DynamicArray(E), Stopped)
limit depth CALLS_MAX
{
    let input := &mut reader.input;
    let mut items := list.DynamicArray(E).create(input.memory);
    let mut is_whole := true;
    let mut container := reader.list_open(false, expected)!;
    let mut index: u64 = 0;
    while reader.element_next(&mut container)! limit none {
        let mark := input.mark();
        let step: Step = .{ above = input.path, index = .some(index), offset = reader.value_offset() };
        switch child_read(E, reader, .some(&step), secrecy_of(E)) {
            case .value(.some(item)): {
                _ = items.push(item)!;
            };
            case .value(.none): {
                is_whole = false;
            };
            case .error(stopped): {
                unknown_skip(reader, stopped, mark, &step, secrecy_of(E), type_words(E))!;
            };
        }
        index += 1;
    }
    return .value(if is_whole { .some(items) } else { .none });
};

const element_expect := fn(
    reader: *mut $R,
    container: *mut Container,
    count: u64,
    index: u64,
) -> Result(void, Stopped) {
    if not reader.element_next(container)! {
        return .error(reader.input.stop_type(f"{count} elements", f"{index}"));
    }
};

const list_end := fn(reader: *mut $R, container: *mut Container, count: u64) -> Result(void, Stopped) {
    if reader.element_next(container)! {
        return .error(reader.input.stop_type(f"{count} elements", "more"));
    }
};

/// A slice and a growing list take the elements as they were read, a `list.Fixed` a copy if they fit.
pub const list_make := fn(T: type, items: list.DynamicArray($E), input: *mut Input) -> Result(T, Stopped) {
    if meta.generic(T) == Slice {
        return .value(items.items);
    } else if meta.generic(T) == list.DynamicArray {
        return .value(items);
    } else {
        let mut made: T = .{};
        if made.append(items.items) is .error(_) {
            let expected := f"at most {meta.argument_values(T)[0]} elements";
            return .error(input.stop_value(expected, f"{items.items.count}"));
        }
        return .value(made);
    }
};

pub const set_make := fn(T: type, members: Slice(*$K), input: *mut Input) -> Result(T, Stopped) {
    let mut made := T.create(input.memory);
    for member in members {
        if not made.insert(*member)! {
            return .error(input.stop(.syntax(input.failure_here("each element once", "an element again"))));
        }
    }
    return .value(made);
};

pub const entry_put := fn(entries: *mut $M, key: $K, value: $V, input: *mut Input) -> Result(void, Stopped) {
    if entries.contains(key) {
        return .error(input.stop(.syntax(input.failure_here("each key once", "a key again"))));
    }
    entries.put(key, value)!;
};

const enum_read := fn(E: type, reader: *mut $R) -> Result(E, Stopped) {
    return enum_find(E, reader.name_read(type_words(E))!, &mut reader.input);
};

const enum_find := fn(E: type, name: String, input: *mut Input) -> Result(E, Stopped) {
    const NAMES := enum_names(E);
    let .some(index) := name_find(NAMES, name) else {
        return .error(input.stop_unknown("a name", type_words(E), name));
    };
    return .value(meta.values(E)[index]);
};

const structure_read := fn(T: type, reader: *mut $R) -> Result(?T, Stopped)
limit depth CALLS_MAX
{
    const FIELDS := meta.fields(T);
    const NAMES := field_names(T);
    let input := &mut reader.input;
    let above := input.path;
    let is_root := above is .none;
    const PARTS := meta.fields(parts_of(T));
    let mut parts := meta.unwritten(parts_of(T));
    let mut is_whole := true;
    let mut filled: b8[FIELDS.count] = .{};
    let mut unknown: Names = .{};
    let mut hint: u64 = 0;
    let mut container := reader.record_open(type_words(T))!;
    while let .some(member) := reader.member_next(&mut container)! limit none {
        let .some(index) := name_find(NAMES, member.name, hint) else {
            unknown_read(T, reader, member, unknown.add(member.name, input.scratch())!)!;
            continue;
        };
        if filled[index] {
            return .error(name_repeated(input, member));
        }
        filled[index] = true;
        hint = index + 1;
        let step: Step = .{ above, name = member.name, offset = reader.value_offset() };
        unroll for (field_index, field) in FIELDS |> iter.enumerate() {
            if index == field_index {
                const SECRECY := part_secrecy(field);
                let mark := input.mark();
                switch child_read(field.type, reader, .some(&step), SECRECY) {
                    case .value(.some(value)): {
                        meta.field_set(&mut parts, PARTS[field_index], value);
                    };
                    case .value(.none): {
                        is_whole = false;
                    };
                    case .error(stopped): {
                        let .some(value) := default_of(field) else {
                            return .error(stopped);
                        };
                        unknown_skip(reader, stopped, mark, &step, SECRECY, type_words(field.type))!;
                        meta.field_set(&mut parts, PARTS[field_index], value);
                    };
                }
            }
        }
    }

    unroll for (field_index, field) in FIELDS |> iter.enumerate() {
        if not filled[field_index] {
            let mut value := absent_value(field, input);
            if R.HAS_EXPRESSIONS and is_root {
                if let .some(lower) := reader.lower(T) {
                    value = .some(meta.field_get(*lower, field));
                }
            }
            if let .some(found) := value {
                meta.field_set(&mut parts, PARTS[field_index], found);
            } else {
                input.refuse(missing_field(input, field, reader.end_offset()))!;
                is_whole = false;
            }
        }
    }
    return .value(if is_whole { .some(structure_make(T, parts, input)!) } else { .none });
};

/// Of a struct: a `requires` clause, R-240, that refuses what was read refuses the document.
pub const structure_make := fn(T: type, parts: $P, input: *mut Input) -> Result(T, Stopped) {
    if let .some(value) := convert.checked(T, parts) {
        return .value(value);
    }
    let broken := convert.broken(T, &parts);
    let expected := if let .some(
        entry,
    ) := broken { f"`{meta.source(entry)}`" } else { f"a value {type_words(T)} takes" };
    return .error(input.stop_value(expected, "parts that break it"));
};

/// The error of a name given twice in one object, at the name.
const name_repeated := fn(input: *mut Input, member: Found) -> Stopped {
    let failure := input.failure_member(member.name, member.offset, "each field once", f"{member.name} again");
    return input.stop(.syntax(failure));
};

/// Steps over a member that is no field of `T`: one that is in its `removed`, or that the caller lets go.
const unknown_read := fn(T: type, reader: *mut $R, member: Found, is_new: b8) -> Result(void, Stopped) {
    const REMOVED := document_of(T).removed;
    let input := &mut reader.input;
    if not is_new {
        return .error(name_repeated(input, member));
    }
    let is_removed := input.data_version is .some(_) and name_find(REMOVED, member.name) is .some(_);
    let room := input.skipped_room();
    if has_keys(T) and input.skipped is .some(_) {
        // An enum loses a key without a word in the type's `removed`, so whoever asks for `skipped` reads past it.
        if let .some(skipped) := input.lost_key_room(type_words(T), member.name)! {
            let expected := f"a field of {type_words(T)}";
            let failure := input.failure_member(member.name, member.offset, expected, member.name);
            _ = skipped.push(.unknown_field(failure))!;
        }
    } else if not is_removed and input.skips_fields and room is .none {
        input.skipped_count();
    } else if not is_removed {
        // `.nc` and `mend` are read without such a list.
        let can_skip := has_keys(T) and not R.HAS_EXPRESSIONS and not input.mends;
        let expected := if can_skip { lost_key_help(type_words(T)) } else { f"a field of {type_words(T)}" };
        let failure: Error = .unknown_field(input.failure_member(member.name, member.offset, expected, member.name));
        if input.skips_fields and let .some(skipped) := room {
            _ = skipped.push(failure)!;
        } else {
            input.refuse(failure)!;
        }
    }
    let step: Step = .{
        above = input.path,
        name = if input.is_spilled { REDACTED } else { member.name },
        offset = member.offset,
    };
    // It may be a secret under a misspelled name, of which an error would show a byte.
    let before := input.step_begin(.some(&step), if input.is_hidden { .holds } else { .open }, "");
    defer input.step_end(before);
    reader.skip()!;
};

/// Whether the `.ns` file is older than the field. An enum gains a key without a version, so any file may be older than
/// that.
pub const is_newer := fn($field: meta.FieldInfo, input: *Input) -> b8 {
    const SINCE: u32 = if let .some(since) := meta.tag_find(field, Since) { since.version } else { 0 };
    let .some(held) := input.data_version else {
        return false;
    };
    return is_key(field) or held < SINCE;
};

/// What a field takes that the document leaves out, `.none` where that is an error.
pub const absent_value := fn($field: meta.FieldInfo, input: *Input) -> ?field.type {
    if is_newer(field, input) or input.fills_absent {
        if let .some(value) := default_of(field) {
            return .some(value);
        }
    }
    if shape_of(field.type) == .optional {
        if input.fills_absent {
            return .some(.none);
        }
    }
    return .none;
};

pub const missing_field := fn(input: *mut Input, $field: meta.FieldInfo, offset: u64) -> Error {
    let expected := f"a field of type {type_words(field.type)}";
    return .missing_field(input.failure_named(field.name, offset, expected, "none"));
};

const union_read := fn(U: type, reader: *mut $R) -> Result(?U, Stopped)
limit depth CALLS_MAX
{
    let input := &mut reader.input;
    let found := reader.variant_open(type_words(U))!;
    unroll for variant in meta.variants(U) {
        if variant.name == found.name {
            if found.has_payload != (variant.type != void) {
                let expected := if variant.type == void { "no payload" } else { "a payload" };
                let given := if found.has_payload { "one" } else { "none" };
                return .error(input.stop_type(f"{variant.name} with {expected}", given));
            }
            if variant.type == void {
                return .value(.some(meta.variant_make(U, variant, .{})));
            } else {
                let step: Step = .{ above = input.path, name = variant.name, offset = reader.value_offset() };
                let held := child_read(variant.type, reader, .some(&step), part_secrecy(variant))!;
                reader.payload_close()!;
                let .some(payload) := held else {
                    return .value(.none);
                };
                return .value(.some(meta.variant_make(U, variant, payload)));
            }
        }
    }
    return .error(input.stop_unknown("a variant", type_words(U), found.name));
};

/// An object by its keys' text in JSON, a list of pairs in the nya forms.
const map_read := fn(T: type, reader: *mut $R) -> Result(?T, Stopped)
limit depth CALLS_MAX
{
    const K := meta.argument_types(T)[0];
    const V := meta.argument_types(T)[1];
    let input := &mut reader.input;
    let mut entries := T.create(input.memory);
    if R.MAPS_ARE_OBJECTS {
        let above := input.path;
        let mut is_whole := true;
        let mut container := reader.record_open(type_words(T))!;
        while let .some(member) := reader.member_next(&mut container)! limit none {
            let mark := input.mark();
            // As `failure_member` has it.
            let name := if input.is_spilled { REDACTED } else { member.name };
            let named: Step = .{ above, name, offset = member.offset };
            let step: Step = .{ above, name, offset = reader.value_offset() };
            let stopped := switch key_step_read(K, input, member.name, &named) {
                case .value(key): {
                    switch child_read(V, reader, .some(&step), secrecy_of(V)) {
                        case .value(.some(value)): {
                            entry_put(&mut entries, key, value, input)!;
                            continue;
                        };
                        case .value(.none): {
                            is_whole = false;
                            continue;
                        };
                        case .error(failed): { failed };
                    }
                };
                case .error(failed): { failed };
            };
            if input.is_unknown and input.skipped is .some(_) {
                unknown_skip(reader, stopped, mark, &step, secrecy_of(V), type_words(V))!;
                continue;
            }
            input.recover(stopped, mark)!;
            is_whole = false;
            reader.skip()!;
        }
        return .value(if is_whole { .some(entries) } else { .none });
    } else {
        let .some(pairs) := elements_read((K, V), type_words(T), reader)! else {
            return .value(.none);
        };
        for entry in pairs.items {
            entry_put(&mut entries, entry.0, entry.1, input)!;
        }
        return .value(.some(entries));
    }
};

pub const key_step_read := fn(K: type, input: *mut Input, name: String, step: *Step) -> Result(K, Stopped) {
    let before := input.step_begin(.some(step), .open, "");
    defer input.step_end(before);
    let read := key_read(K, input, name);
    if let .error(stopped) := read {
        input.memory_note(stopped);
    }
    return read;
};

/// A type JSON has a text for, which a map's key needs to be a name there, R-177.
pub const is_json_key := fn(K: type) -> b8 {
    return switch shape_of(K) {
        case .boolean, .integer, .float, .character, .string, .text, .enumeration: { true };
        case .distinct_value, .written: { is_json_key(element_of(K)) };
        case _: { false };
    };
};

/// Whether JSON can name the keys of every map a value of `T` reaches.
pub const has_json_keys := fn(T: type) -> b8 {
    return types_of(T).types
        |> iter.all(fn(Part) shape_of(*Part) != .map or is_json_key(meta.argument_types(*Part)[0]));
};

/// The inverse of `key_text`.
const key_read := fn(K: type, input: *mut Input, name: String) -> Result(K, Stopped)
limit depth CALLS_MAX
{
    const SHAPE := shape_of(K);
    if SHAPE == .string {
        return .value(name.copy(input.memory)!);
    } else if SHAPE == .text {
        return text_make(K, name, input);
    } else if SHAPE == .enumeration {
        return enum_find(K, name, input);
    } else if SHAPE == .distinct_value or SHAPE == .written {
        return base_make(K, key_read(element_of(K), input, name)!, input);
    } else if SHAPE == .boolean {
        if name == "true" or name == "false" {
            return .value(if name == "true" { true } else { false });
        }
    } else if SHAPE == .character {
        if let .some(character) := name.first() and text.encode(character).count == name.count {
            return .value(character);
        }
    } else if number_unexpected(name.bytes()) is .none {
        return number_parse(K, name, input);
    }
    return .error(input.stop_value(f"a key of type {type_words(K)}", name));
};

/// The text the key has in JSON, a string's without its quotes. Whoever shows it has asked for the map's secrecy.
const key_text := fn(key: *$K, input: *mut Input) -> Result(String, Stopped)
limit depth CALLS_MAX
{
    const SHAPE := shape_of(K);
    if SHAPE == .string {
        return .value(*key);
    } else if SHAPE == .text {
        return attached_text(key, input);
    } else if SHAPE == .enumeration {
        return enum_name_expect(*key, input);
    } else if SHAPE == .distinct_value or SHAPE == .written {
        let base := base_get(key);
        // The text may be a view of the base, which ends with this call.
        return .value(key_text(&base, input)!.copy(context.temporary)!);
    } else if SHAPE == .float {
        if is_nan(*key) or is_infinite(*key) {
            return .error(input.stop_value("a number JSON has", f"{*key}"));
        }
        return .value(float_spelled(*key));
    } else {
        return .value(f"{*key}");
    }
};

/// What the type's own `format` writes, called by name, since a hole prints a tagged type as `<redacted>`, R-208.
pub const attached_text := fn(value: *$T, input: *mut Input) -> Result(String, Stopped) {
    let mut out := io.Writer.into(context.temporary);
    if value.format(&mut out, .{}) is .error(_) {
        return .error(input.stop_value(text_words(T), "a value its own format does not write"));
    }
    return .value(out.written());
};

/// What a sorted entry holds of its value: where it stands in the map, and nothing for a set's.
pub const entry_value := fn(V: type) -> type {
    return if V == void { void } else { *V };
};

/// The entries of a map or a set by the text of their keys, that of JSON or that of `.ns`, which the binary form sorts
/// by too, so that one value has one document. Each entry is the text, where its key stands in the map and where its
/// value does, so none is copied, and both hold until the map is next inserted into.
pub const entries_sorted := fn(
    entries: *$M,
    K: type,
    V: type,
    input: *mut Input,
    $is_json: b8,
) -> Result(Slice(*(String, *K, entry_value(V))), Stopped) {
    let mut sorted := list.DynamicArray((String, *K, entry_value(V))).create(context.temporary);
    if V == void {
        sorted.reserve(entries.count())!;
        for member in *entries {
            _ = sorted.push((entry_words(member, input, is_json)!, member, .{}))!;
        }
    } else {
        sorted.reserve(entries.count)!;
        for (key, value) in *entries {
            _ = sorted.push((entry_words(key, input, is_json)!, key, value))!;
        }
    }
    slice.sort_unstable_by(sorted.items, fn(left, right) left.0.compare(&right.0) is .less);
    return .value(sorted.items);
};

/// Gives `context.temporary` back to `before` once a map or a set is written, if nothing was pushed there since
/// `sorted_end`, a mark taken after its entries were sorted: a writer that keeps its text in that arena has pushed some,
/// and a release would cut it.
const temporary_release := fn(before: arena.Mark, sorted_end: arena.Mark) {
    let now := context.temporary.scope_begin();
    if now.used_bytes == sorted_end.used_bytes and now.position == sorted_end.position {
        context.temporary.scope_end(before);
    }
};

const entry_words := fn(key: *$K, input: *mut Input, $is_json: b8) -> Result(String, Stopped) {
    return if is_json { key_text(key, input) } else { value_spelled(key, input) };
};

/// A predicate, R-154, that refuses the base refuses the document.
pub const base_make := fn(T: type, base: $B, input: *mut Input) -> Result(T, Stopped) {
    let made: ?T = if is_keyed(T) {
        .some(keyed_make(T, base))
    } else if shape_of(T) == .written {
        T.from_written(base)
    } else {
        convert.checked(T, base)
    };
    let .some(value) := made else {
        return .error(input.stop_value(f"a value {type_words(T)} takes", value_text(&base, input)));
    };
    return .value(value);
};

// Writing a type to text. `W` is the writer of JSON or of `.ns` text.

/// A secret is hidden from the errors about it, and from the document only where the caller has it redacted.
pub const child_write := fn(writer: *mut $W, value: *$T, step: ?*Step, $secrecy: Secrecy) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    let input := &mut writer.input;
    input.frame_begin()!;
    defer input.frame_end();
    let before := input.step_begin(step, secrecy, type_words(T));
    defer input.step_end(before);
    input.values += 1;
    if input.secret is .some(_) and writer.redacts() {
        return writer.redacted_write();
    }
    let start := writer.written_count();
    let written := value_write(writer, value);
    if let .error(stopped) := written {
        input.memory_note(stopped);
    } else if secrecy == .secret and writer.looks_redacted(start) {
        // It would read as one left out.
        return .error(input.stop_value(f"a secret other than `{REDACTED}`", REDACTED));
    }
    return written;
};

const value_write := fn(writer: *mut $W, value: *$T) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    const SHAPE := shape_of(T);
    let input := &mut writer.input;
    input.frame_begin()!;
    defer input.frame_end();
    let above := input.path;
    if SHAPE == .boolean {
        writer.write(if *value { "true" } else { "false" })!;
    } else if SHAPE == .integer {
        writer.integer_write(*value)!;
    } else if SHAPE == .float {
        writer.float_write(*value)!;
    } else if SHAPE == .character {
        writer.character_write(*value)!;
    } else if SHAPE == .string {
        writer.string_write(*value)!;
    } else if SHAPE == .text {
        // The text is dead once it is written, which a release gives back unless the writer pushed beside it.
        let before := context.temporary.scope_begin();
        let words := attached_text(value, input)!;
        let made := context.temporary.scope_begin();
        writer.string_write(words)!;
        temporary_release(before, made);
    } else if SHAPE == .raw {
        raw_check(value.text, input)!;
        writer.raw_write(value.text)!;
    } else if SHAPE == .enumeration {
        writer.name_write(enum_name_expect(*value, input)!)!;
    } else if SHAPE == .flags {
        let mut container := writer.list_open(.inline)!;
        for held in *value {
            writer.element_begin(&mut container)!;
            writer.name_write(enum_name_expect(held, input)!)!;
        }
        writer.list_close(&mut container)!;
    } else if SHAPE == .optional {
        let .some(held) := value else {
            return writer.none_write();
        };
        let is_shown := is_ambiguous(held, input, W.MAPS_ARE_OBJECTS)!;
        writer.some_open(is_shown)!;
        value_write(writer, held)!;
        writer.some_close(is_shown)!;
    } else if SHAPE == .pointer {
        // Shared data is written twice, and a value that holds itself ends in `limit_exceeded`.
        input.enter()!;
        value_write(writer, *value)!;
        input.leave();
    } else if SHAPE == .distinct_value or SHAPE == .written {
        let base := base_get(value);
        value_write(writer, &base)!;
    } else if SHAPE == .structure {
        let mut container := writer.record_open()!;
        unroll for field in meta.fields(T) {
            let step: Step = .{ above, name = field.name };
            writer.member_begin(&mut container, field.name)!;
            let held: stored(field.type) = meta.field_get(*value, field);
            child_write(writer, &held, .some(&step), part_secrecy(field))!;
        }
        writer.record_close(&mut container)!;
    } else if SHAPE == .tuple {
        let mut container := writer.list_open(.tuple)!;
        unroll for (index, part) in meta.fields(T) |> iter.enumerate() {
            let step: Step = .{ above, index = .some(index) };
            writer.element_begin(&mut container)!;
            let held: stored(part.type) = meta.field_get(*value, part);
            child_write(writer, &held, .some(&step), part_secrecy(part))!;
        }
        writer.list_close(&mut container)!;
    } else if SHAPE == .array {
        const E := stored(element_of(T));
        let mut container := writer.list_open(list_style(E))!;
        for index in 0 .. array_count(T) {
            let step: Step = .{ above, index = .some(index) };
            writer.element_begin(&mut container)!;
            if E == element_of(T) {
                // Written where it stands. Only a `b1` is widened, which no pointer reaches.
                child_write(writer, &(*value)[index], .some(&step), secrecy_of(E))!;
            } else {
                let held: E = (*value)[index];
                child_write(writer, &held, .some(&step), secrecy_of(E))!;
            }
        }
        writer.list_close(&mut container)!;
    } else if SHAPE == .list {
        const E := element_of(T);
        let mut container := writer.list_open(list_style(E))!;
        for (index, held) in list_items(value) |> iter.enumerate() {
            let step: Step = .{ above, index = .some(index) };
            writer.element_begin(&mut container)!;
            child_write(writer, held, .some(&step), secrecy_of(E))!;
        }
        writer.list_close(&mut container)!;
    } else if SHAPE == .set {
        const E := element_of(T);
        let mut container := writer.list_open(list_style(E))!;
        let before := context.temporary.scope_begin();
        let sorted := entries_sorted(value, E, void, input, false)!;
        let sorted_end := context.temporary.scope_begin();
        for (index, entry) in sorted |> iter.enumerate() {
            let step: Step = .{ above, index = .some(index) };
            writer.element_begin(&mut container)!;
            child_write(writer, entry.1, .some(&step), secrecy_of(E))!;
        }
        writer.list_close(&mut container)!;
        temporary_release(before, sorted_end);
    } else if SHAPE == .map {
        const K := meta.argument_types(T)[0];
        const V := meta.argument_types(T)[1];
        if W.MAPS_ARE_OBJECTS {
            let mut container := writer.record_open()!;
            let before := context.temporary.scope_begin();
            let sorted := entries_sorted(value, K, V, input, true)!;
            let sorted_end := context.temporary.scope_begin();
            for entry in sorted {
                let step: Step = .{ above, name = entry.0 };
                writer.member_begin(&mut container, entry.0)!;
                child_write(writer, entry.2, .some(&step), secrecy_of(V))!;
            }
            writer.record_close(&mut container)!;
            temporary_release(before, sorted_end);
        } else {
            let mut container := writer.list_open(.inline)!;
            let before := context.temporary.scope_begin();
            let sorted := entries_sorted(value, K, V, input, false)!;
            let sorted_end := context.temporary.scope_begin();
            for (index, entry) in sorted |> iter.enumerate() {
                let step: Step = .{ above, index = .some(index) };
                writer.element_begin(&mut container)!;
                let pair := (*entry.1, *entry.2);
                child_write(writer, &pair, .some(&step), secrecy_of((K, V)))!;
            }
            writer.list_close(&mut container)!;
            temporary_release(before, sorted_end);
        }
    } else {
        let name := variant_name(value);
        unroll for variant in meta.variants(T) {
            if variant.type != void {
                if let .some(payload) := meta.variant_get(value, variant) {
                    let step: Step = .{ above, name };
                    writer.variant_open(name)!;
                    child_write(writer, payload, .some(&step), part_secrecy(variant))!;
                    writer.variant_close()!;
                    return .{};
                }
            }
        }
        writer.name_write(name)!;
    }
};

/// Whether the value, written bare in an option, would read as an absent one or as a `.some`.
const is_ambiguous := fn(value: *$F, input: *mut Input, $is_json: b8) -> Result(b8, Stopped)
limit depth CALLS_MAX
{
    const SHAPE := shape_of(F);
    if not can_be_ambiguous(F, is_json) {
        return .value(false);
    } else if SHAPE == .optional {
        let .some(held) := value else {
            return .value(true);
        };
        return is_ambiguous(held, input, is_json);
    } else if SHAPE == .pointer {
        return is_ambiguous(*value, input, is_json);
    } else if SHAPE == .distinct_value or SHAPE == .written {
        let base := base_get(value);
        return is_ambiguous(&base, input, is_json);
    } else if SHAPE == .enumeration {
        return .value(enum_name_expect(*value, input)! == "none");
    } else if SHAPE == .alternatives {
        let name := variant_name(value);
        unroll for variant in meta.variants(F) {
            if variant.name == name {
                if variant.type == void {
                    return .value(name == "none" and not is_json);
                } else {
                    return .value(name == "some");
                }
            }
        }
        return .value(false);
    } else if SHAPE == .map {
        // Whether the smallest key is `some`, as the sorted entries would say: found in one pass without sorting, and the
        // key texts it makes are given back, since only the answer is kept.
        let before := context.temporary.scope_begin();
        let mut has_smallest: b8 = false;
        let mut smallest: String = "";
        for (key, _) in *value {
            let words := key_text(key, input)!;
            if not has_smallest or words.compare(&smallest) is .less {
                smallest = words;
                has_smallest = true;
            }
        }
        let is_some := has_smallest and smallest == "some";
        context.temporary.scope_end(before);
        return .value(is_some);
    } else if SHAPE == .raw {
        return .value(raw_begins_option(value.text));
    } else {
        // A struct with a field `some`.
        return .value(true);
    }
};

/// How `.ns` text lays out a list.
pub const ListStyle := enum {
    /// On one line while it fits.
    inline;
    /// A list of structs: one element per line.
    tall;
    /// In parentheses.
    tuple;
};

const list_style := fn(E: type) -> ListStyle {
    return if shape_of(E) == .structure { .tall } else { .inline };
};

pub const list_items := fn(value: *$T) -> Slice(*element_of(T)) {
    if meta.generic(T) == Slice {
        return *value;
    } else if meta.generic(T) == list.DynamicArray {
        return value.items;
    } else {
        return value.view();
    }
};

/// The value as `.ns` spells it, on one line, for a message or a report.
pub const value_text := fn(value: *$T, input: *mut Input) -> String {
    if secrecy_of(T) != .open {
        return REDACTED;
    }
    return value_spelled(value, input).or("a value no document holds");
};

/// The same with its tags not looked at, to compare or to sort by.
pub const value_spelled := fn(value: *$T, input: *mut Input) -> Result(String, Stopped) {
    let mut writer := NsWriter.create(context.temporary);
    writer.input.depth = input.depth;
    writer.input.frames = input.frames;
    let mut out := text.Buffer.create(context.temporary);
    if let .error(stopped) := value_write(&mut writer, value) {
        if stopped is .out_of_memory {
            return .error(stopped);
        }
        if writer.input.failure is .some(.limit_exceeded(_)) {
            return .error(input.stop(.limit_exceeded(input.failure_here("fewer levels", "one more"))));
        }
        return .error(input.stop_value("a value a document holds", "another"));
    }
    writer.lay_out(&mut out, false)!;
    return .value(out.view());
};

pub const document_read := fn(T: type, reader: *mut $R) -> Result(?T, Stopped) {
    if let .error(stopped) := reader.begin(T) {
        reader.input.memory_note(stopped);
        return .error(stopped);
    }
    reader.input.start = reader.value_offset();
    let read := child_read(T, reader, .none, secrecy_of(T))!;
    reader.end()!;
    return .value(read);
};

/// A number token as a value of `T`: a float rounds to nearest, anything else holds exactly or is refused.
pub const number_parse := fn(T: type, number: String, input: *mut Input) -> Result(T, Stopped) {
    let is_negative := text.starts_with(number, "-");
    let digits := if is_negative { number[1..] } else { number };
    let has_zeros := digits.count > 1 and digits.bytes()[0] == '0' and text.is_digit(digits.bytes()[1]);
    if not has_zeros {
        if let .value(value) := T.parse(number) {
            if shape_of(T) == .integer or not is_infinite(value) {
                return .value(value);
            }
            return .error(input.stop_value(type_words(T), number));
        }
    }
    // What is left is out of range, or spelled as `T.parse` takes none: `1e3`, `1_000`, `0xFF`.
    let scanned := switch exact.scan(digits) {
        case .value(found): { found };
        case .error(.invalid(at)): {
            input.position -= digits.count - at;
            return .error(input.stop_syntax("a number", input.front_words()));
        };
    };
    if shape_of(T) == .float {
        if scanned.form == .decimal {
            // `T.parse` took it but for its `_`, or it is out of range.
            let rounded := T.parse_with(number, .{ underscores = true });
            if let .value(value) := rounded and not is_infinite(value) {
                return .value(value);
            }
            return .error(input.stop_value(type_words(T), number));
        }
    }
    // No integer has more than 39 digits, and one below 1 is none, which needs no arithmetic to tell.
    let is_far := if let .some(magnitude) := scanned.magnitude { magnitude < 1 or magnitude > 39 } else { false };
    if shape_of(T) != .integer or not is_far {
        if let .some(magnitude) := scanned.fraction() {
            let whole := if is_negative { magnitude.negate() } else { magnitude };
            if let .some(value) := rational_convert(T, &whole) {
                return .value(value);
            }
        }
    }
    return .error(input.stop_value(type_words(T), number));
};

/// An untyped number in a type, R-262: a decimal float rounds, and an integer and a hexadecimal float are exact.
pub const rational_convert := fn(T: type, number: *exact.Rational) -> ?T {
    if shape_of(T) == .integer {
        return number.integer(T);
    } else {
        let .some((value, is_exact)) := number.nearest(T) else {
            return .none;
        };
        return if is_exact or number.form == .decimal { .some(value) } else { .none };
    }
};

pub const float_wide := fn(value: $F) -> f64 {
    if F == f16 {
        return convert.exact(f32, value);
    } else {
        return value;
    }
};

pub const is_infinite := fn(value: $F) -> b8 {
    return math.is_infinite(float_wide(value));
};

pub const is_nan := fn(value: $F) -> b8 {
    return math.is_nan(float_wide(value));
};

/// The shortest decimal that reads back to the same bits, R-408: positional from 1e-5 up to 1e16, else with an exponent.
pub const float_spelled := fn(value: $F) -> String {
    let positional := f"{value}";
    let is_negative := positional.bytes()[0] == '-';
    let magnitude := if is_negative { positional[1..] } else { positional };
    let bytes := magnitude.bytes();
    // The first and the last digit that is not 0, and where the point stands.
    let mut point := magnitude.count;
    let mut first: ?u64 = .none;
    let mut last: u64 = 0;
    for index in 0 .. bytes.count {
        if bytes[index] == '.' {
            point = index;
        } else if bytes[index] != '0' {
            if first is .none {
                first = .some(index);
            }
            last = index;
        }
    }
    let .some(start) := first else {
        return positional;
    };
    let exponent: s64 = if start < point {
        convert.exact(s64, point - start) - 1
    } else {
        -convert.exact(s64, start - point)
    };
    if -5 <= exponent and exponent < 16 {
        return positional;
    }
    // The digits from the first to the last, the point left out: the run before it and the run after it.
    let mut digits := text.Buffer.create(context.temporary);
    if start < point {
        _ = digits.write(magnitude[start .. math.min(point, last + 1)]);
    }
    if last > point {
        _ = digits.write(magnitude[math.max(point + 1, start) .. last + 1]);
    }
    let shown := digits.view();
    let rest := if shown.count > 1 { shown[1..] } else { "0" };
    let sign := if is_negative { "-" } else { "" };
    return f"{sign}{shown[..1]}.{rest}e{exponent}";
};

const HEXADECIMAL := "0123456789abcdef";

pub const quoted_write := fn(
    out: *mut text.Buffer,
    value: String,
    escapes: Escapes,
) -> Result(void, arena.OutOfMemory) {
    let bytes := value.bytes();
    let mut start: u64 = 0;
    out.write('"')!;
    for index in 0 .. bytes.count {
        let byte := bytes[index];
        if byte >= 0x20 and byte != '"' and byte != '\\' {
            continue;
        }
        out.write(value[start .. index])!;
        start = index + 1;
        switch byte {
            case '"': {
                out.write("\\\"")!;
            };
            case '\\': {
                out.write("\\\\")!;
            };
            case '\n': {
                out.write("\\n")!;
            };
            case '\t': {
                out.write("\\t")!;
            };
            case _: {
                let high := u64.(byte >> 4);
                let low := u64.(byte & 15);
                if escapes == .json {
                    out.write("\\u00")!;
                    out.write(HEXADECIMAL[high ..= high])!;
                    out.write(HEXADECIMAL[low ..= low])!;
                } else if byte == 0 {
                    out.write("\\0")!;
                } else {
                    out.write("\\u{")!;
                    if high > 0 {
                        out.write(HEXADECIMAL[high ..= high])!;
                    }
                    out.write(HEXADECIMAL[low ..= low])!;
                    out.write("}")!;
                }
            };
        }
    }
    out.write(value[start..])!;
    out.write('"')!;
};
