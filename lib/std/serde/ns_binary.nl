//! Shared by the files of `std/serde`, and nothing of it is a program's to import: `std/serde` names what is.
//!
//! The binary form of `.ns`, R-409: read by code derived from the type where the file has the reader's own schema, and
//! by the names in the file's where it differs.
scope ns_binary;

const .{ arena, convert, iter, list, math, meta, slice } := scope "std";
const .{ copy } := scope "std/memory";
const hash := scope "std/hash";

const .{ Input, Mark, Step, Stopped, CALLS_MAX } := scope "std/serde/input";
const .{ raw_check } := scope "std/serde/json";
const .{
    NsOptions,
    binary_header_read,
    version_check,
    BINARY_HEADER_BYTES,
    BINARY_MAGIC,
    FLAG_REDACTED,
    NS_VERSION,
} := scope "std/serde/ns";
const .{
    Entry,
    EntryPart,
    bits_take,
    boolean_take,
    character_take,
    comparison_run,
    encoded_bytes_min,
    enum_integer,
    number_push,
    own_of,
    part_of_value,
    schema_read,
    PAYLOAD_NONE,
    SCALAR_BYTES,
} := scope "std/serde/ns_schema";
const .{
    Secrecy,
    array_count,
    base_get,
    default_of,
    document_of,
    element_of,
    enum_name,
    enum_name_expect,
    enum_names,
    field_names,
    has_mark,
    kept,
    name_find,
    part_secrecy,
    parts_of,
    secrecy_of,
    shape_of,
    stored,
    type_words,
    NUMBERS,
} := scope "std/serde/type";
const .{
    absent_value,
    attached_text,
    base_make,
    entries_sorted,
    entry_put,
    is_nan,
    list_items,
    list_make,
    missing_field,
    set_make,
    structure_make,
    text_make,
} := scope "std/serde/walk";

// Reading the binary form

pub const BinaryReader := struct {
    input: Input;
    /// The file's own types, where they differ from the reader's.
    entries: Slice(*Entry) = .{};
    /// Of the secrets a dump stepped over, `.none` before the first.
    hidden_bytes: ?u64 = .none;
};

pub const binary_read := fn(T: type, reader: *mut BinaryReader) -> Result(?T, Stopped) {
    let input := &mut reader.input;
    let header := binary_header_read(input)!;
    version_check(input, header, T, 8)!;
    let own := own_of(T);
    let content := header.start + header.schema_bytes;
    let is_equal := slice.equal(input.bytes[header.start .. content], own.bytes);
    if is_equal {
        input.position = content;
    } else {
        reader.entries = schema_read(input, content)!;
        _ = comparison_run(reader.entries, own, header.data_version, input, .none)!;
    }
    input.start = content;
    let value := if is_equal {
        binary_child_read(T, reader, .none, secrecy_of(T), true, 0)!
    } else {
        binary_child_read(T, reader, .none, secrecy_of(T), false, 0)!
    };
    if input.position < input.bytes.count {
        return .error(input.stop_syntax("the end", f"{input.bytes.count - input.position} more bytes"));
    }
    return .value(.some(value));
};

/// The value of a field, an element or, without a step, the root. `number` is its type's in the file's schema, unused
/// where that equals the reader's own.
const binary_child_read := fn(
    T: type,
    reader: *mut BinaryReader,
    step: ?*Step,
    $secrecy: Secrecy,
    $is_equal: b8,
    number: u16,
    is_part_secret: b8 = false,
) -> Result(T, Stopped)
limit depth CALLS_MAX
{
    let input := &mut reader.input;
    input.frame_begin()!;
    defer input.frame_end();
    // A secret of the file is one here too, though the type has lost its tag since.
    let shown: Secrecy = if not is_equal and reader.is_marked(number, is_part_secret) { .secret } else { secrecy };
    let before := input.step_begin(step, shown, type_words(T));
    defer input.step_end(before);
    input.values += if step is .some(_) { 1 } else { 0 };
    // What the file left out is for its own schema to say, whose secrets need not be the reader's.
    let is_left_out := if is_equal {
        input.is_redacted and secrecy == .secret
    } else {
        reader.is_left_out(number, is_part_secret)
    };
    let read: Result(T, Stopped) = if is_left_out {
        .error(reader.left_out_stop())
    } else {
        binary_value_read(T, reader, is_equal, number)
    };
    if let .error(stopped) := read {
        input.memory_note(stopped);
    }
    return read;
};

/// Whether the file's own schema tags the value's field or its type as a secret.
const BinaryReader.is_marked := fn(reader: *BinaryReader, number: u16, is_part_secret: b8) -> b8 {
    return is_part_secret or reader.entries[number].is_secret;
};

/// Whether the file has one byte, 0, in place of the value.
const BinaryReader.is_left_out := fn(reader: *BinaryReader, number: u16, is_part_secret: b8) -> b8 {
    return reader.input.is_redacted and reader.is_marked(number, is_part_secret);
};

const BinaryReader.left_out_take := fn(reader: *mut BinaryReader) -> Result(void, Stopped) {
    let input := &mut reader.input;
    let start := input.position;
    if input.number_take(u8)! != 0 {
        let failure := input.failure_at(start, "the byte 0 of a secret left out", "another byte");
        return .error(input.stop(.corrupt(failure)));
    }
};

/// The error of reading one, after its byte was held to be the one it has to be.
const BinaryReader.left_out_stop := fn(reader: *mut BinaryReader) -> Stopped {
    if let .error(stopped) := reader.left_out_take() {
        return stopped;
    }
    return reader.input.stop_redacted();
};

/// Steps over a value that gave an unknown name to `skipped`, from its start.
const unknown_skip := fn(
    reader: *mut BinaryReader,
    stopped: Stopped,
    mark: Mark,
    step: *Step,
    $secrecy: Secrecy,
    words: String,
    number: u16,
    is_part_secret: b8 = false,
) -> Result(void, Stopped) {
    reader.input.unknown_skip(stopped, mark)!;
    let shown: Secrecy = if reader.is_marked(number, is_part_secret) { .secret } else { secrecy };
    let before := reader.input.step_begin(.some(step), shown, words);
    defer reader.input.step_end(before);
    entry_skip(reader, number, is_part_secret)!;
};

/// Steps over a value of a type of the file's schema, which is held to the same rules as one that is read.
pub const entry_skip := fn(reader: *mut BinaryReader, number: u16, is_part_secret: b8 = false) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    let input := &mut reader.input;
    let entry := &reader.entries[number];
    input.frame_begin()!;
    defer input.frame_end();
    if reader.is_left_out(number, is_part_secret) {
        return reader.left_out_take();
    }
    switch entry.kind {
        case .scalar: {
            if entry.scalar < NUMBERS {
                // Every pattern of its bits is a number.
                _ = input.take(SCALAR_BYTES[entry.scalar], "a number")!;
            } else if SCALAR_BYTES[entry.scalar] == 1 {
                _ = boolean_take(input)!;
            } else {
                _ = character_take(input)!;
            }
        };
        case .string: {
            _ = input.string_take()!;
        };
        case .enumeration: {
            _ = entry_value_take(input, entry)!;
        };
        case .flags: {
            _ = entry_flags_take(reader, entry)!;
        };
        case .optional: {
            if boolean_take(input)! {
                entry_skip(reader, entry.element)!;
            }
        };
        case .list, .array: {
            input.enter()!;
            let count := if entry.kind == .list { input.count_take()! } else { u64.(entry.count) };
            let element := &reader.entries[entry.element];
            let is_whole := not reader.is_left_out(entry.element, false);
            if is_whole and element.kind == .scalar and element.scalar < NUMBERS {
                // At most 2^32 of 16 bytes.
                _ = input.take(count * SCALAR_BYTES[element.scalar], "the elements")!;
            } else {
                // Each takes a byte or ends the file.
                for _ in 0 .. count {
                    entry_skip(reader, entry.element)!;
                }
            }
            input.leave();
        };
        case .structure: {
            input.enter()!;
            for part in entry.parts {
                entry_skip(reader, part.number, part.is_secret)!;
            }
            input.leave();
        };
        case .alternatives: {
            input.enter()!;
            let part := entry_variant_take(input, entry)!;
            if part.number != PAYLOAD_NONE {
                entry_skip(reader, part.number)!;
            }
            input.leave();
        };
    }
};

/// The value of an enum of the file's schema.
pub const entry_value_take := fn(input: *mut Input, entry: *Entry) -> Result(*EntryPart, Stopped) {
    let bits := bits_take(input, SCALAR_BYTES[entry.scalar])!;
    let .some(position) := part_of_value(entry, bits) else {
        return .error(input.stop_value("a value of the enum", f"the bits {bits}"));
    };
    return .value(&entry.parts[position]);
};

pub const entry_variant_take := fn(input: *mut Input, entry: *Entry) -> Result(*EntryPart, Stopped) {
    let found := input.number_take(u16)!;
    if found >= entry.parts.count {
        return .error(input.stop_value("a variant of the union", f"number {found}"));
    }
    return .value(&entry.parts[found]);
};

/// The bits of a set of flags, none of which is past the names of its enum.
pub const entry_flags_take := fn(reader: *mut BinaryReader, entry: *Entry) -> Result(u128, Stopped) {
    let input := &mut reader.input;
    let bits := bits_take(input, SCALAR_BYTES[reader.entries[entry.element].scalar])!;
    let count := reader.entries[entry.names].parts.count;
    if count < 128 and bits >> count != 0 {
        return .error(input.stop_value("names of the enum", "a bit of none"));
    }
    return .value(bits);
};

/// A value whose memory is its encoding: numbers, and structs and arrays of them without padding or another order. A
/// distinct type is none, and neither is a struct with a clause or a niche, which refuse some of the bytes, or a type
/// with a secret, which may be left out.
const is_packed := fn(T: type) -> b8 {
    if meta.clause(T).count > 0 or has_mark(T, "niche") or secrecy_of(T) != .open {
        return false;
    }
    return switch shape_of(T) {
        case .integer, .float: { true };
        case .array: {
            let E := element_of(T);
            is_packed(E) and meta.type_info(T).size == array_count(T) * meta.type_info(E).size
        };
        case .structure, .tuple: {
            let mut size: u64 = 0;
            for field in meta.fields(T) {
                if field.offset != size or not is_packed(field.type) {
                    return false;
                }
                size += meta.type_info(field.type).size;
            }
            size > 0 and size == meta.type_info(T).size
        };
        case _: { false };
    };
};

const binary_value_read := fn(T: type, reader: *mut BinaryReader, $is_equal: b8, number: u16) -> Result(T, Stopped)
limit depth CALLS_MAX
{
    const SHAPE := shape_of(T);
    let input := &mut reader.input;
    input.frame_begin()!;
    defer input.frame_end();
    let above := input.path;
    let entry := if is_equal { ENTRY_UNUSED } else { &reader.entries[number] };
    if SHAPE == .boolean {
        return .value(if boolean_take(input)! { true } else { false });
    } else if SHAPE == .integer or SHAPE == .float {
        return .value(input.number_take(T)!);
    } else if SHAPE == .character {
        return .value(character_take(input)!);
    } else if SHAPE == .string {
        return .value(input.string_take()!.copy(input.memory)!);
    } else if SHAPE == .text {
        return .value(text_make(T, input.string_take()!, input)!);
    } else if SHAPE == .raw {
        let held := input.string_take()!;
        raw_check(held, input)!;
        return .value(.{ text = held.copy(input.memory)! });
    } else if SHAPE == .enumeration {
        return .value(binary_enum_read(T, input, is_equal, entry)!);
    } else if SHAPE == .flags {
        return .value(binary_flags_read(T, reader, is_equal, entry)!);
    } else if SHAPE == .optional {
        if not boolean_take(input)! {
            return .value(.none);
        }
        return .value(.some(binary_value_read(element_of(T), reader, is_equal, entry.element)!));
    } else if SHAPE == .pointer {
        input.enter()!;
        let value := binary_value_read(element_of(T), reader, is_equal, number)!;
        input.leave();
        let room := input.memory.push_uninitialized(element_of(T), 1)!;
        room[0] = value;
        return .value(&room[0]);
    } else if SHAPE == .distinct_value or SHAPE == .written {
        return .value(base_make(T, binary_value_read(element_of(T), reader, is_equal, number)!, input)!);
    } else if SHAPE == .structure or SHAPE == .tuple {
        const Parts := if SHAPE == .tuple { T } else { parts_of(T) };
        const PARTS := meta.fields(Parts);
        input.enter()!;
        let mut parts := meta.unwritten(Parts);
        if is_equal {
            unroll for (index, field) in meta.fields(T) |> iter.enumerate() {
                let step: Step = .{ above, name = field.name, offset = input.position };
                let value := binary_child_read(field.type, reader, .some(&step), part_secrecy(field), true, 0)!;
                meta.field_set(&mut parts, PARTS[index], value);
            }
        } else {
            binary_fields_read(T, &mut parts, reader, entry)!;
        }
        input.leave();
        if SHAPE == .tuple {
            return .value(parts);
        } else {
            return structure_make(T, parts, input);
        }
    } else if SHAPE == .array {
        const E := element_of(T);
        input.enter()!;
        let mut items := meta.unwritten(T);
        // The memory of a packed array is its encoding, as that of a packed list is.
        const IS_PACKED := is_packed(T) and (is_equal or shape_of(E) == .integer or shape_of(E) == .float);
        if IS_PACKED and (is_equal or not reader.is_left_out(entry.element, false)) {
            const SIZE := meta.type_info(T).size;
            const ELEMENT_SIZE := meta.type_info(E).size;
            copy(meta.bytes_mut(&mut items), input.take(SIZE, f"{array_count(T)} elements of {ELEMENT_SIZE} bytes")!);
            input.values += array_count(T);
        } else {
            for index in 0 .. array_count(T) {
                let step: Step = .{ above, index = .some(index), offset = input.position };
                items[index] = binary_child_read(E, reader, .some(&step), secrecy_of(E), is_equal, entry.element)!;
            }
        }
        input.leave();
        return .value(items);
    } else if SHAPE == .list {
        let items := binary_elements_read(element_of(T), reader, is_equal, entry.element)!;
        return .value(list_make(T, items, input)!);
    } else if SHAPE == .set {
        let items := binary_elements_read(element_of(T), reader, is_equal, entry.element)!;
        return .value(set_make(T, items.items, input)!);
    } else if SHAPE == .map {
        const Stored := (meta.argument_types(T)[0], meta.argument_types(T)[1]);
        let mut entries := T.create(input.memory);
        for held in binary_elements_read(Stored, reader, is_equal, entry.element)!.items {
            entry_put(&mut entries, held.0, held.1, input)!;
        }
        return .value(entries);
    } else {
        return binary_union_read(T, reader, is_equal, entry);
    }
};

/// In place of the file's type where the reader knows all of it.
const ENTRY_UNUSED: *Entry = meta.constant(Entry.{ kind = .scalar });

const binary_elements_read := fn(
    E: type,
    reader: *mut BinaryReader,
    $is_equal: b8,
    number: u16,
) -> Result(list.DynamicArray(E), Stopped)
limit depth CALLS_MAX
{
    const SIZE := meta.type_info(E).size;
    // One number reads the same whatever the rest of the schema is.
    const IS_PACKED := is_packed(E) and (is_equal or shape_of(E) == .integer or shape_of(E) == .float);
    // A file of another version may leave out what a value of this one has, but no element is free.
    const LEAST := if is_equal or IS_PACKED { encoded_bytes_min(E) } else { 1 };
    let input := &mut reader.input;
    input.enter()!;
    // A secret left out takes one byte, whatever its type.
    let count := input.count_take(if input.is_redacted { 1 } else { LEAST })!;
    let mut items := list.DynamicArray(E).create(input.memory);
    let is_whole := is_equal or not reader.is_left_out(number, false);
    if IS_PACKED and is_whole {
        let bytes := input.take(count * SIZE, f"{count} elements of {SIZE} bytes")!;
        let room := input.memory.push_uninitialized(E, count)!;
        let room_bytes: Slice(*mut u8) = .{ start = meta.cast(*mut u8, room.start), count = count * SIZE };
        copy(room_bytes, bytes);
        input.values += count;
        items.items = room;
        items.capacity = count;
    } else {
        // Room for no more than the document's own size, whatever count it claims. The rest grows as it is read.
        let fitting := (input.bytes.count - input.position) / math.max(SIZE, 1) + 1;
        items.reserve(math.min(count, fitting))!;
        for index in 0 .. count {
            let step: Step = .{ above = input.path, index = .some(index), offset = input.position };
            let rewind := input.rewind_mark();
            switch binary_child_read(E, reader, .some(&step), secrecy_of(E), is_equal, number) {
                case .value(item): {
                    _ = items.push(item)!;
                };
                case .error(stopped): {
                    let mark := input.mark_from(rewind);
                    unknown_skip(reader, stopped, mark, &step, secrecy_of(E), type_words(E), number)!;
                };
            }
        }
    }
    input.leave();
    return .value(items);
};

/// Matches the file's fields by name. `comparison_run` has shown that every one has its place or is skipped, and
/// `schema_read` that none is there twice.
const binary_fields_read := fn(
    T: type,
    parts: *mut $P,
    reader: *mut BinaryReader,
    entry: *Entry,
) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    const FIELDS := meta.fields(T);
    const PARTS := meta.fields(P);
    const NAMES := field_names(T);
    let input := &mut reader.input;
    let above := input.path;
    let mut filled: b8[FIELDS.count] = .{};
    let mut hint: u64 = 0;
    for part in entry.parts {
        let step: Step = .{ above, name = part.name, offset = input.position };
        let .some(index) := name_find(NAMES, part.name, hint) else {
            // No type of the reader says what may be shown of it, so nothing is.
            let before := input.step_begin(.some(&step), .secret, "the value of a removed field");
            defer input.step_end(before);
            entry_skip(reader, part.number, part.is_secret)!;
            continue;
        };
        filled[index] = true;
        hint = index + 1;
        unroll for (field_index, field) in FIELDS |> iter.enumerate() {
            if index == field_index {
                const SECRECY := part_secrecy(field);
                let rewind := input.rewind_mark();
                let read := binary_child_read(
                    field.type,
                    reader,
                    .some(&step),
                    SECRECY,
                    false,
                    part.number,
                    part.is_secret,
                );
                switch read {
                    case .value(value): {
                        meta.field_set(parts, PARTS[field_index], value);
                    };
                    case .error(stopped): {
                        let .some(value) := default_of(field) else {
                            return .error(stopped);
                        };
                        let mark := input.mark_from(rewind);
                        unknown_skip(
                            reader,
                            stopped,
                            mark,
                            &step,
                            SECRECY,
                            type_words(field.type),
                            part.number,
                            part.is_secret,
                        )!;
                        meta.field_set(parts, PARTS[field_index], value);
                    };
                }
            }
        }
    }
    unroll for (field_index, field) in FIELDS |> iter.enumerate() {
        if not filled[field_index] {
            let .some(value) := absent_value(field, input) else {
                return .error(input.stop(missing_field(input, field, input.position)));
            };
            meta.field_set(parts, PARTS[field_index], value);
        }
    }
};

const binary_enum_read := fn(E: type, input: *mut Input, $is_equal: b8, entry: *Entry) -> Result(E, Stopped) {
    if is_equal {
        let number := input.number_take(enum_integer(E))!;
        if let .some(value) := E.from_value(number) and enum_name(value) is .some(_) {
            return .value(value);
        }
        return .error(input.stop_value(f"a value of {type_words(E)}", f"{number}"));
    } else {
        const NAMES := enum_names(E);
        let part := entry_value_take(input, entry)!;
        let .some(index) := name_find(NAMES, part.name) else {
            return .error(input.stop_unknown("a value", type_words(E), part.name));
        };
        return .value(meta.values(E)[index]);
    }
};

const binary_flags_read := fn(T: type, reader: *mut BinaryReader, $is_equal: b8, entry: *Entry) -> Result(T, Stopped) {
    const E := element_of(T);
    const NAMES := enum_names(E);
    let input := &mut reader.input;
    let mut values: T = .{};
    if is_equal {
        let bits := bits_take(input, meta.type_info(T).size)!;
        if NAMES.count < 128 and bits >> NAMES.count != 0 {
            return .error(input.stop_value(f"values of {type_words(E)}", "a bit of none"));
        }
        for position in 0 .. NAMES.count {
            if ((bits >> position) & 1) == 1 {
                values = values.with(meta.values(E)[position]);
            }
        }
    } else {
        let bits := entry_flags_take(reader, entry)!;
        for (position, part) in reader.entries[entry.names].parts |> iter.enumerate() {
            // `schema_read` has held the names to the bits of the integer, 128 at most.
            if ((bits >> position) & 1) == 0 {
                continue;
            }
            if let .some(index) := name_find(NAMES, part.name, position) {
                values = values.with(meta.values(E)[index]);
            } else {
                let stopped := input.stop_unknown("values", type_words(E), part.name);
                input.unknown_skip(stopped, input.mark())!;
            }
        }
    }
    return .value(values);
};

const binary_union_read := fn(U: type, reader: *mut BinaryReader, $is_equal: b8, entry: *Entry) -> Result(U, Stopped)
limit depth CALLS_MAX
{
    const NAMES := kept(variant_names(U));
    let input := &mut reader.input;
    let above := input.path;
    input.enter()!;
    let mut name := "";
    let mut number: u16 = 0;
    if is_equal {
        let found := input.number_take(u16)!;
        if found >= NAMES.count {
            return .error(input.stop_value(f"a variant of {type_words(U)}", f"number {found}"));
        }
        name = NAMES[found];
    } else {
        let part := entry_variant_take(input, entry)!;
        name = part.name;
        number = part.number;
    }
    unroll for variant in meta.variants(U) {
        if variant.name == name {
            let step: Step = .{ above, name = variant.name, offset = input.position };
            let made := if variant.type == void {
                meta.variant_make(U, variant, .{})
            } else {
                meta.variant_make(
                    U,
                    variant,
                    binary_child_read(variant.type, reader, .some(&step), part_secrecy(variant), is_equal, number)!,
                )
            };
            input.leave();
            return .value(made);
        }
    }
    return .error(input.stop_unknown("a variant", type_words(U), name));
};

const variant_names := fn(U: type) -> Result(Slice(*String), arena.OutOfMemory) {
    let mut names := list.DynamicArray(String).create(meta.arena());
    for variant in meta.variants(U) {
        _ = names.push(variant.name)!;
    }
    return .value(names.items);
};

// Writing the binary form

pub const BinaryWriter := struct {
    input: Input;
    out: *mut list.DynamicArray(u8);
    /// Puts one byte, 0, for each secret.
    redacts: b8 = false;
};

pub const binary_write := fn(writer: *mut BinaryWriter, value: *$T, options: NsOptions) -> Result(void, Stopped) {
    let out := writer.out;
    let start := out.items.count;
    let own := own_of(T);
    // The header and the schema are known, and so is the least that the value takes, which is what a list of numbers
    // takes in all: `out` grows once for it, and no block of an arena is left behind by each doubling.
    out.reserve(start + BINARY_HEADER_BYTES + own.bytes.count + body_bytes_least(value))!;
    out.append(BINARY_MAGIC[..])!;
    number_push(out, NS_VERSION)!;
    number_push(out, if writer.redacts { FLAG_REDACTED } else { u16.(0) })!;
    number_push(out, document_of(T).version)!;
    number_push(out, convert.exact(u32, own.bytes.count))!;
    number_push(out, u64.(0))!;
    out.append(own.bytes)!;
    binary_child_write(writer, value, .none, secrecy_of(T))!;
    if options.checksum {
        let checksum := hash.xxh3(out.items[start + BINARY_HEADER_BYTES..]);
        copy(out.items[start + 16 .. start + BINARY_HEADER_BYTES], meta.bytes(&checksum));
    }
};

/// The fewest bytes a value takes in the binary form behind its schema: the count and the elements of a list, where the
/// elements take at least `encoded_bytes_min` each, and what `encoded_bytes_min` says of any other type.
const body_bytes_least := fn(value: *$T) -> u64 {
    if shape_of(T) == .list {
        return 4 + list_items(value).count * encoded_bytes_min(element_of(T));
    }
    return encoded_bytes_min(T);
};

const BinaryWriter.count_write := fn(writer: *mut BinaryWriter, count: u64) -> Result(void, Stopped) {
    if count > u32.maximum {
        return .error(writer.input.stop_value(f"at most {u32.maximum} elements", f"{count}"));
    }
    number_push(writer.out, convert.exact(u32, count))!;
};

pub const BinaryWriter.string_write := fn(writer: *mut BinaryWriter, value: String) -> Result(void, Stopped) {
    writer.count_write(value.count)!;
    writer.out.append(value.bytes())!;
};

const binary_child_write := fn(
    writer: *mut BinaryWriter,
    value: *$T,
    step: ?*Step,
    $secrecy: Secrecy,
) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    let input := &mut writer.input;
    input.frame_begin()!;
    defer input.frame_end();
    let before := input.step_begin(step, secrecy, type_words(T));
    defer input.step_end(before);
    input.values += 1;
    if input.secret is .some(_) and writer.redacts {
        _ = writer.out.push(0)!;
        return .{};
    }
    let written := binary_value_write(writer, value);
    if let .error(stopped) := written {
        input.memory_note(stopped);
    }
    return written;
};

const holds_nan := fn(value: *$T) -> b8 {
    const SHAPE := shape_of(T);
    if SHAPE == .float {
        return is_nan(*value);
    } else if SHAPE == .array {
        if not has_float(T) {
            return false;
        }
        for index in 0 .. array_count(T) {
            if holds_nan(&(*value)[index]) {
                return true;
            }
        }
        return false;
    } else if SHAPE == .structure or SHAPE == .tuple {
        unroll for field in meta.fields(T) {
            if has_float(field.type) {
                let held := meta.field_get(*value, field);
                if holds_nan(&held) {
                    return true;
                }
            }
        }
        return false;
    } else {
        return false;
    }
};

/// Whether a value of the type has a float anywhere in it, and so a NaN to write as the canonical one.
const has_float := fn(T: type) -> b8 {
    return switch shape_of(T) {
        case .float: { true };
        case .array: { has_float(element_of(T)) };
        case .structure, .tuple: {
            for field in meta.fields(T) {
                if has_float(field.type) {
                    return true;
                }
            }
            false
        };
        case _: { false };
    };
};

const binary_value_write := fn(writer: *mut BinaryWriter, value: *$T) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    const SHAPE := shape_of(T);
    let input := &mut writer.input;
    input.frame_begin()!;
    defer input.frame_end();
    let above := input.path;
    if SHAPE == .boolean {
        _ = writer.out.push(if *value { 1 } else { 0 })!;
    } else if SHAPE == .integer {
        number_push(writer.out, *value)!;
    } else if SHAPE == .float {
        // Every NaN goes as the canonical one, R-042.
        number_push(writer.out, if is_nan(*value) { T.nan } else { *value })!;
    } else if SHAPE == .character {
        number_push(writer.out, value.value())!;
    } else if SHAPE == .string {
        writer.string_write(*value)!;
    } else if SHAPE == .text {
        writer.string_write(attached_text(value, input)!)!;
    } else if SHAPE == .raw {
        raw_check(value.text, input)!;
        writer.string_write(value.text)!;
    } else if SHAPE == .enumeration {
        _ = enum_name_expect(*value, input)!;
        number_push(writer.out, meta.enum_value(*value))!;
    } else if SHAPE == .flags {
        let mut bits: u64 = 0;
        for (position, name) in meta.values(element_of(T)) |> iter.enumerate() {
            if *name in *value {
                bits |= u64.(1) << position;
            }
        }
        writer.out.append(meta.bytes(&bits)[..meta.type_info(T).size])!;
    } else if SHAPE == .optional {
        _ = writer.out.push(if value is .some(_) { 1 } else { 0 })!;
        if let .some(held) := value {
            binary_value_write(writer, held)!;
        }
    } else if SHAPE == .pointer {
        input.enter()!;
        binary_value_write(writer, *value)!;
        input.leave();
    } else if SHAPE == .distinct_value or SHAPE == .written {
        let base := base_get(value);
        binary_value_write(writer, &base)!;
    } else if SHAPE == .structure or SHAPE == .tuple {
        input.enter()!;
        unroll for field in meta.fields(T) {
            let step: Step = .{ above, name = field.name };
            let held: stored(field.type) = meta.field_get(*value, field);
            binary_child_write(writer, &held, .some(&step), part_secrecy(field))!;
        }
        input.leave();
    } else if SHAPE == .array {
        input.enter()!;
        // The memory of a packed array is its encoding, but for the NaNs, which go as the canonical one.
        if is_packed(T) and not (has_float(T) and holds_nan(value)) {
            writer.out.append(meta.bytes(value))!;
            input.values += array_count(T);
        } else {
            for index in 0 .. array_count(T) {
                let step: Step = .{ above, index = .some(index) };
                if stored(element_of(T)) == element_of(T) {
                    binary_child_write(writer, &(*value)[index], .some(&step), secrecy_of(element_of(T)))!;
                } else {
                    let held: stored(element_of(T)) = (*value)[index];
                    binary_child_write(writer, &held, .some(&step), secrecy_of(element_of(T)))!;
                }
            }
        }
        input.leave();
    } else if SHAPE == .list {
        input.enter()!;
        binary_items_write(writer, list_items(value))!;
        input.leave();
    } else if SHAPE == .set or SHAPE == .map {
        const IS_SET := SHAPE == .set;
        const K := if IS_SET { element_of(T) } else { meta.argument_types(T)[0] };
        const V := if IS_SET { void } else { meta.argument_types(T)[1] };
        let entries := entries_sorted(value, K, V, input, false)!;
        // Two levels, as the list of pairs a map is.
        input.enter()!;
        writer.count_write(entries.count)!;
        for (index, entry) in entries |> iter.enumerate() {
            let step: Step = .{ above, index = .some(index) };
            if IS_SET {
                binary_child_write(writer, entry.1, .some(&step), secrecy_of(K))!;
            } else {
                let pair := (*entry.1, *entry.2);
                binary_child_write(writer, &pair, .some(&step), secrecy_of((K, V)))!;
            }
        }
        input.leave();
    } else {
        input.enter()!;
        number_push(writer.out, convert.exact(u16, meta.enum_value(meta.variant(*value))))!;
        unroll for variant in meta.variants(T) {
            if variant.type != void {
                if let .some(payload) := meta.variant_get(value, variant) {
                    let step: Step = .{ above, name = variant.name };
                    binary_child_write(writer, payload, .some(&step), part_secrecy(variant))!;
                }
            }
        }
        input.leave();
    }
};

const binary_items_write := fn(writer: *mut BinaryWriter, items: Slice(*$E)) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    let above := writer.input.path;
    writer.count_write(items.count)!;
    if is_packed(E) {
        // The memory of a packed list is its encoding, but for the NaNs, which go as the canonical one.
        if not has_float(E) or not (items |> iter.any(fn(item) holds_nan(item))) {
            let size := items.count * meta.type_info(E).size;
            let bytes: Slice(*u8) = .{ start = meta.cast(*u8, items.start), count = size };
            writer.out.append(bytes)!;
            writer.input.values += items.count;
            return .{};
        }
    }
    for (index, item) in items |> iter.enumerate() {
        let step: Step = .{ above, index = .some(index) };
        binary_child_write(writer, item, .some(&step), secrecy_of(E))!;
    }
};
