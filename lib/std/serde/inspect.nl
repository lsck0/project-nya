//! Looking at documents and values: `check` for every error of a document, `ns_dump` for a binary file as text without
//! its type, and `differences` for the paths at which two values differ. A `#secret` value shows in none of them.
scope inspect;

const .{ arena, iter, list, math, meta, slice, text } := scope "std";
const .{ copy } := scope "std/memory";

const .{
    Error,
    Input,
    Step,
    Stopped,
    output_restore,
    path_text,
    CALLS_MAX,
    DEPTH_MAX,
    REDACTED,
} := scope "std/serde/input";
const .{ JsonReader } := scope "std/serde/json";
const .{ binary_header_read, is_binary, BINARY_HEADER_BYTES, NS_MAGIC, NS_VERSION } := scope "std/serde/ns";
const .{
    BinaryReader,
    binary_read,
    entry_flags_take,
    entry_skip,
    entry_value_take,
    entry_variant_take,
} := scope "std/serde/ns_binary";
const .{
    Entry,
    boolean_take,
    character_take,
    entry_words,
    schema_read,
    PAYLOAD_NONE,
    SCALAR_NAMES,
} := scope "std/serde/ns_schema";
const .{ NsReader, NsWriter } := scope "std/serde/ns_text";
const .{
    Secrecy,
    Serializable,
    array_count,
    base_get,
    element_of,
    part_secrecy,
    secrecy_of,
    shape_of,
    stored,
    type_words,
    INTEGERS,
    SCALARS,
} := scope "std/serde/type";
const .{
    document_read,
    entries_sorted,
    entry_value,
    has_json_keys,
    is_json_key,
    is_nan,
    list_items,
    value_spelled,
} := scope "std/serde/walk";

/// Every error of a JSON or `.ns` document, not only its first, for a tool that shows them all; `NcOptions.findings`
/// is the same for `.nc`. An empty list says that it reads. An error past which nothing can be told, a `syntax` one,
/// is the last, and the first one of a binary document the only one: `ns_difference` tells the rest.
pub const check := fn(
    T: type,
    bytes: Slice(*u8),
    memory: *mut arena.Arena,
    source: String = "",
) -> Result(Slice(*Error), arena.OutOfMemory)
requires T: Serializable and has_json_keys(T)
{
    let mut findings := list.DynamicArray(Error).create(memory);
    let is_text := not is_binary(bytes);
    let input: Input = .{ memory, bytes, source, is_text, findings = .some(&mut findings) };
    let last := if not is_text {
        let mut reader: BinaryReader = .{ input };
        switch binary_read(T, &mut reader) {
            case .value(_): { .none };
            case .error(stopped): { .some(reader.input.error(stopped)) };
        }
    } else if text.starts_with(bytes, NS_MAGIC.bytes()) {
        text_check(T, NsReader.{ input })
    } else {
        text_check(T, JsonReader.{ input })
    };
    if let .some(failure) := last {
        _ = findings.push(failure)!;
    }
    return .value(findings.items);
};

const text_check := fn(T: type, start: $R) -> ?Error {
    let mut reader := start;
    return switch document_read(T, &mut reader) {
        case .value(_): { .none };
        case .error(stopped): { .some(reader.input.error(stopped)) };
    };
};

// Showing a binary file without its type

/// Writes a binary `.ns` file as its text form, with its header and its types as comments. Without a `#secret` value,
/// which shows as `<redacted>` and is left out of the sizes and the count of values, it reads back as the same value.
/// The same where the file was written without its secrets. A text past `DUMP_BYTES_MAX`, or one of too many parts for
/// `DUMP_LAYOUTS_MAX`, is `limit_exceeded`. An error leaves `out` as it was.
pub const ns_dump := fn(out: *mut text.Buffer, bytes: Slice(*u8), source: String = "") -> Result(void, Error) {
    let mut reader: BinaryReader = .{ input = .{ memory = context.temporary, bytes, source } };
    let before := *out;
    if let .error(stopped) := dump_write(out, &mut reader) {
        output_restore(out, before);
        return .error(reader.input.error(stopped));
    }
};

/// The most text for each byte of the file. A value has the names of its fields once in the file and in the dump each
/// time, so one byte may stand for kilobytes of them.
const DUMP_BYTES_MAX: u64 = 256;

/// The most places for a line to break for each byte of the file. Every part of a value is one, and a byte may lie in
/// a hundred structs of one field each.
const DUMP_LAYOUTS_MAX: u64 = 16;

/// Free of both, for a small file.
const DUMP_BYTES_FREE: u64 = 65536;
const DUMP_LAYOUTS_FREE: u64 = 4096;

const dump_write := fn(out: *mut text.Buffer, reader: *mut BinaryReader) -> Result(void, Stopped) {
    let input := &mut reader.input;
    let count := input.bytes.count;
    let bytes_max := math.add_saturate(math.multiply_saturate(count, DUMP_BYTES_MAX), DUMP_BYTES_FREE);
    let mut writer := NsWriter.create(input.scratch());
    writer.layouts_max = math.add_saturate(math.multiply_saturate(count, DUMP_LAYOUTS_MAX), DUMP_LAYOUTS_FREE);
    writer.body = text.Buffer.create_capped(input.scratch(), bytes_max);
    let mut content := text.Buffer.create_capped(input.scratch(), bytes_max);
    if let .error(stopped) := content_dump(&mut content, &mut writer, reader) {
        if writer.is_full or writer.body.refused_bytes() is .some(_) or content.refused_bytes() is .some(_) {
            let expected := f"at most {DUMP_BYTES_MAX} bytes and {DUMP_LAYOUTS_MAX} parts of a text for each byte";
            return .error(input.stop(.limit_exceeded(input.failure_at(input.position, expected, "more"))));
        }
        return .error(stopped);
    }
    out.write(content.view())!;
};

const content_dump := fn(
    out: *mut text.Buffer,
    writer: *mut NsWriter,
    reader: *mut BinaryReader,
) -> Result(void, Stopped) {
    let input := &mut reader.input;
    let header := binary_header_read(input)!;
    let content := header.start + header.schema_bytes;
    reader.entries = schema_read(input, content)!;
    input.start = content;
    let root: Step = .{ offset = content };
    if let .error(stopped) := entry_dump(writer, reader, 0, false, &root) {
        if writer.input.failure is .some(_) {
            // The writer's own error is that of its depth.
            let failure := input.failure_at(input.position, f"at most {DEPTH_MAX} levels", "one more");
            return .error(input.stop(.limit_exceeded(failure)));
        }
        return .error(stopped);
    }
    if input.position < input.bytes.count {
        return .error(input.stop_syntax("the end", f"{input.bytes.count - input.position} more bytes"));
    }
    let hidden := reader.hidden_bytes;
    let shown := input.bytes.count - content - hidden.or(0);
    out.write(f"{NS_MAGIC}{NS_VERSION} {header.data_version} 0\n")!;
    out.write(f"// binary form, format {NS_VERSION}, data version {header.data_version}, {input.values} values\n")!;
    let total := if hidden is .some(_) { REDACTED } else { f"{input.bytes.count}" };
    out.write(f"// {total} bytes: {BINARY_HEADER_BYTES} header, {header.schema_bytes} schema, {shown} value")!;
    out.write(if hidden is .some(_) { f", {REDACTED} secret\n" } else { "\n" })!;
    if input.is_redacted {
        out.write("// written without its secrets\n")!;
    }
    for (number, entry) in reader.entries |> iter.enumerate() {
        entry_describe(out, reader.entries, number, entry)!;
    }
    writer.lay_out(out, true)!;
    out.write("\n")!;
};

/// `// 4: struct { name: 1, count: 2 #secret }`
const entry_describe := fn(
    out: *mut text.Buffer,
    entries: Slice(*Entry),
    number: u64,
    entry: *Entry,
) -> Result(void, arena.OutOfMemory) {
    out.write(f"// {number}: ")!;
    out.write(if entry.is_secret { "#secret " } else { "" })!;
    switch entry.kind {
        case .scalar: {
            out.write(SCALAR_NAMES[entry.scalar])!;
        };
        case .string: {
            out.write("String")!;
        };
        case .list: {
            out.write(f"Slice of {entry.element}, {entry_words(entries, entry.element)}")!;
        };
        case .array: {
            out.write(f"array of {entry.count} of {entry.element}, {entry_words(entries, entry.element)}")!;
        };
        case .optional: {
            out.write(f"option of {entry.element}, {entry_words(entries, entry.element)}")!;
        };
        case .flags: {
            out.write(f"flags of {entry.names} in {entry.element}")!;
        };
        case .enumeration: {
            out.write(f"enum {SCALAR_NAMES[entry.scalar]} {{")!;
            for part in entry.parts {
                out.write(f" {part.name} = {integer_words(part.value, entry.scalar)};")!;
            }
            out.write(" }")!;
        };
        case .structure, .alternatives: {
            out.write(if entry.kind == .structure { "struct {" } else { "union {" })!;
            for part in entry.parts {
                out.write(f" {part.name}")!;
                if part.number != PAYLOAD_NONE {
                    out.write(f": {part.number}, {entry_words(entries, part.number)}")!;
                }
                out.write(if part.is_secret { " #secret;" } else { ";" })!;
            }
            out.write(" }")!;
        };
    }
    out.write("\n")!;
};

/// The integer of a type of `SCALARS` whose bits these are.
const integer_words := fn(bits: u128, scalar: u64) -> String {
    let mut held := bits;
    unroll for (index, N) in SCALARS[..INTEGERS] |> iter.enumerate() {
        if index == scalar {
            let mut value: N = 0;
            copy(meta.bytes_mut(&mut value), meta.bytes(&held)[..meta.type_info(N).size]);
            return f"{value}";
        }
    }
    return f"{held}";
};

/// A list whose elements are structs named `0`, `1` and so on: `(1, "a")`.
const is_tuple_entry := fn(entry: *Entry) -> b8 {
    return entry.kind == .structure and entry.parts.count > 0 and entry.parts[0].name == "0";
};

/// Whether the value at the front, bare in an option, would read as an absent one or as a `.some`, as `is_ambiguous`
/// says of a value whose type is known.
const is_entry_ambiguous := fn(reader: *mut BinaryReader, number: u16) -> b8 {
    let input := &mut reader.input;
    let start := input.position;
    defer input.position = start;
    let mut entry := &reader.entries[number];
    // A chain that is longer is an error where it is read.
    for _ in 0 .. DEPTH_MAX {
        if entry.kind != .optional {
            break;
        }
        if input.front() == 0 {
            return true;
        }
        input.position += 1;
        entry = &reader.entries[entry.element];
    }
    let taken := switch entry.kind {
        case .enumeration: { entry_value_take(input, entry) };
        case .alternatives: { entry_variant_take(input, entry) };
        case _: {
            return false;
        };
    };
    // What is wrong here is told where it is read.
    input.failure = .none;
    let .value(part) := taken else {
        return false;
    };
    let word := if part.number == PAYLOAD_NONE { "none" } else { "some" };
    return part.name == word;
};

/// Reads the value of a type of the file's schema and writes it.
const entry_dump := fn(
    writer: *mut NsWriter,
    reader: *mut BinaryReader,
    number: u16,
    is_part_secret: b8,
    step: *Step,
) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    let entries := reader.entries;
    let entry := &entries[number];
    let input := &mut reader.input;
    input.frame_begin()!;
    defer input.frame_end();
    let is_secret := entry.is_secret or is_part_secret;
    // A schema marks the secrets and not what holds one, so nothing found in a value is told of any.
    let secrecy: Secrecy = if is_secret { .secret } else { .holds };
    let before := input.step_begin(.some(step), secrecy, "a value of its type");
    defer input.step_end(before);
    input.values += 1;
    if is_secret {
        let start := input.position;
        entry_skip(reader, number, is_part_secret)!;
        reader.hidden_bytes = .some(reader.hidden_bytes.or(0) + input.position - start);
        return writer.redacted_write();
    }
    let above := input.path;
    switch entry.kind {
        case .scalar: {
            scalar_dump(writer, input, entry.scalar)!;
        };
        case .string: {
            writer.string_write(input.string_take()!)!;
        };
        case .list, .array: {
            let element := &entries[entry.element];
            let is_tall := element.kind == .structure and not is_tuple_entry(element);
            let mut container := writer.list_open(if is_tall { .tall } else { .inline })!;
            let count := if entry.kind == .list { input.count_take()! } else { u64.(entry.count) };
            for index in 0 .. count {
                let inner: Step = .{ above, index = .some(index), offset = input.position };
                writer.element_begin(&mut container)!;
                entry_dump(writer, reader, entry.element, false, &inner)!;
            }
            writer.list_close(&mut container)!;
        };
        case .optional: {
            if not boolean_take(input)! {
                return writer.none_write();
            }
            let is_shown := not entries[entry.element].is_secret and is_entry_ambiguous(reader, entry.element);
            writer.some_open(is_shown)!;
            entry_dump(writer, reader, entry.element, false, step)!;
            writer.some_close(is_shown)!;
        };
        case .structure: {
            let has_names := not is_tuple_entry(entry);
            let mut container := writer.list_open(if has_names { .inline } else { .tuple })!;
            for part in entry.parts {
                let inner: Step = .{ above, name = part.name, offset = input.position };
                if has_names {
                    writer.member_begin(&mut container, part.name)!;
                } else {
                    writer.element_begin(&mut container)!;
                }
                entry_dump(writer, reader, part.number, part.is_secret, &inner)!;
            }
            writer.list_close(&mut container)!;
        };
        case .enumeration: {
            writer.name_write(entry_value_take(input, entry)!.name)!;
        };
        case .alternatives: {
            let part := entry_variant_take(input, entry)!;
            if part.number == PAYLOAD_NONE {
                return writer.name_write(part.name);
            }
            let inner: Step = .{ above, name = part.name, offset = input.position };
            writer.variant_open(part.name)!;
            entry_dump(writer, reader, part.number, part.is_secret, &inner)!;
            writer.variant_close()!;
        };
        case .flags: {
            let bits := entry_flags_take(reader, entry)!;
            let mut container := writer.list_open(.inline)!;
            for (position, part) in entries[entry.names].parts |> iter.enumerate() {
                if ((bits >> position) & 1) == 1 {
                    writer.element_begin(&mut container)!;
                    writer.name_write(part.name)!;
                }
            }
            writer.list_close(&mut container)!;
        };
    }
};

const scalar_dump := fn(writer: *mut NsWriter, input: *mut Input, scalar: u64) -> Result(void, Stopped) {
    unroll for (index, S) in SCALARS[..] |> iter.enumerate() {
        if index == scalar {
            const SHAPE := shape_of(S);
            if SHAPE == .integer {
                writer.integer_write(input.number_take(S)!)!;
            } else if SHAPE == .float {
                writer.float_write(input.number_take(S)!)!;
            } else if SHAPE == .character {
                writer.character_write(character_take(input)!)!;
            } else {
                writer.write(if boolean_take(input)! { "true" } else { "false" })!;
            }
        }
    }
};

// Comparing two values

/// Writes a line for each place where two values differ, `window.width: 800, then 1280`, and returns how many there
/// are: what a save changed, or what a round trip lost. A place both have shows its two values, and one in a list or a
/// map that only one has shows as `absent` in the other. A `#secret` value is one place, whatever it holds. An error
/// leaves `out` as it was.
pub const differences := fn(out: *mut text.Buffer, left: *$T, right: *T) -> Result(u32, Error)
requires T: Serializable
{
    let before := *out;
    let mut walk: DifferenceWalk = .{ input = .{ memory = context.temporary }, out };
    if let .error(stopped) := step_compare(&mut walk, .none, left, right, secrecy_of(T)) {
        output_restore(out, before);
        return .error(walk.input.error(stopped));
    }
    return .value(walk.count);
};

const DifferenceWalk := struct {
    input: Input;
    out: *mut text.Buffer;
    count: u32 = 0;
};

const DifferenceWalk.note := fn(walk: *mut DifferenceWalk, left: String, right: String) -> Result(void, Stopped) {
    let path := path_text(walk.input.path, context.temporary);
    walk.count += 1;
    walk.out.write(f"{path}: {left}, then {right}\n")!;
};

const value_shown := fn(walk: *mut DifferenceWalk, value: *$T) -> Result(String, Stopped) {
    if walk.input.is_hidden or secrecy_of(T) != .open {
        return .value(REDACTED);
    }
    return value_spelled(value, &mut walk.input);
};

const values_note := fn(walk: *mut DifferenceWalk, left: *$T, right: *T) -> Result(void, Stopped) {
    let before := value_shown(walk, left)!;
    let after := value_shown(walk, right)!;
    walk.note(before, after)!;
};

/// The entry of a list or a map that only one of the two has.
const lone_note := fn(
    walk: *mut DifferenceWalk,
    step: *Step,
    value: *$T,
    is_left: b8,
    $secrecy: Secrecy,
) -> Result(void, Stopped) {
    let above := walk.input.step_begin(.some(step), secrecy, type_words(T));
    defer walk.input.step_end(above);
    let shown := value_shown(walk, value)!;
    if is_left {
        walk.note(shown, "absent")!;
    } else {
        walk.note("absent", shown)!;
    }
};

const step_compare := fn(
    walk: *mut DifferenceWalk,
    step: ?*Step,
    left: *$T,
    right: *T,
    $secrecy: Secrecy,
) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    let input := &mut walk.input;
    input.frame_begin()!;
    defer input.frame_end();
    let above := input.step_begin(step, secrecy, type_words(T));
    defer input.step_end(above);
    let compared := if secrecy == .secret { spellings_compare(walk, left, right) } else {
        values_compare(walk, left, right)
    };
    if let .error(stopped) := compared {
        input.memory_note(stopped);
    }
    return compared;
};

/// Two NaNs are spelled alike, and so are equal here, and `-0.0` and `0.0` are not.
const spellings_compare := fn(walk: *mut DifferenceWalk, left: *$T, right: *T) -> Result(void, Stopped) {
    if not leaves_are_equal(walk, left, right)! {
        values_note(walk, left, right)!;
    }
};

/// Whether two leaves are one value. A number, a boolean, a character and a string are compared as they are, a float
/// by its bits but for the NaNs, which are all one; they are spelled only where they differ, for the note, and any
/// other leaf is spelled to be compared.
const leaves_are_equal := fn(walk: *mut DifferenceWalk, left: *$T, right: *T) -> Result(b8, Stopped) {
    const SHAPE := shape_of(T);
    if SHAPE == .boolean or SHAPE == .integer or SHAPE == .character or SHAPE == .string {
        return .value(*left == *right);
    } else if SHAPE == .float {
        return .value((is_nan(*left) and is_nan(*right)) or slice.equal(meta.bytes(left), meta.bytes(right)));
    }
    return spellings_are_equal(walk, left, right);
};

/// The spellings are of no use once compared, so they are returned before the note that may follow is written.
const spellings_are_equal := fn(walk: *mut DifferenceWalk, left: *$T, right: *T) -> Result(b8, Stopped) {
    let mark := context.temporary.scope_begin();
    let spelled_left := value_spelled(left, &mut walk.input)!;
    let spelled_right := value_spelled(right, &mut walk.input)!;
    let is_equal := spelled_left == spelled_right;
    // Not on a failure, whose text stands in the error.
    context.temporary.scope_end(mark);
    return .value(is_equal);
};

const values_compare := fn(walk: *mut DifferenceWalk, left: *$T, right: *T) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    const SHAPE := shape_of(T);
    let input := &mut walk.input;
    input.frame_begin()!;
    defer input.frame_end();
    let above := input.path;
    input.enter()!;
    if SHAPE == .structure or SHAPE == .tuple {
        unroll for field in meta.fields(T) {
            let step: Step = .{ above, name = field.name };
            let before: stored(field.type) = meta.field_get(*left, field);
            let after: stored(field.type) = meta.field_get(*right, field);
            step_compare(walk, .some(&step), &before, &after, part_secrecy(field))!;
        }
    } else if SHAPE == .pointer {
        values_compare(walk, *left, *right)!;
    } else if SHAPE == .distinct_value or SHAPE == .written {
        let before := base_get(left);
        let after := base_get(right);
        values_compare(walk, &before, &after)!;
    } else if SHAPE == .array {
        const E := stored(element_of(T));
        for index in 0 .. array_count(T) {
            let step: Step = .{ above, index = .some(index) };
            if element_of(T) == E {
                step_compare(walk, .some(&step), &(*left)[index], &(*right)[index], secrecy_of(E))!;
            } else {
                let before: E = (*left)[index];
                let after: E = (*right)[index];
                step_compare(walk, .some(&step), &before, &after, secrecy_of(E))!;
            }
        }
    } else if SHAPE == .list {
        const E := element_of(T);
        let before := list_items(left);
        let after := list_items(right);
        for index in 0 .. math.max(before.count, after.count) {
            let step: Step = .{ above, index = .some(index) };
            if index < before.count and index < after.count {
                step_compare(walk, .some(&step), &before[index], &after[index], secrecy_of(E))!;
            } else {
                let is_left := index < before.count;
                lone_note(walk, &step, if is_left { &before[index] } else { &after[index] }, is_left, secrecy_of(E))!;
            }
        }
    } else if SHAPE == .map or SHAPE == .set {
        const K := if SHAPE == .set { element_of(T) } else { meta.argument_types(T)[0] };
        const V := if SHAPE == .set { void } else { meta.argument_types(T)[1] };
        // A key is its name in the path, `volumes.music`, and its `.ns` text where it has none.
        entries_compare(
            walk,
            K,
            V,
            entries_sorted(left, K, V, input, is_json_key(K))!,
            entries_sorted(right, K, V, input, is_json_key(K))!,
        )!;
    } else if SHAPE == .optional {
        if let .some(before) := left and let .some(after) := right {
            values_compare(walk, before, after)!;
        } else if (left is .some(_)) != (right is .some(_)) {
            values_note(walk, left, right)!;
        }
    } else if SHAPE == .alternatives {
        if meta.variant(*left) != meta.variant(*right) {
            values_note(walk, left, right)!;
        } else {
            unroll for variant in meta.variants(T) {
                if variant.type != void {
                    if let .some(before) := meta.variant_get(left, variant) and
                        let .some(after) := meta.variant_get(right, variant)
                        {
                            let step: Step = .{ above, name = variant.name };
                            step_compare(walk, .some(&step), before, after, part_secrecy(variant))!;
                        }
                }
            }
        }
    } else {
        spellings_compare(walk, left, right)!;
    }
    input.leave();
};

/// Both lists are sorted by the text of their keys. A map or a set whose keys are secret is one itself and never comes
/// here.
const entries_compare := fn(
    walk: *mut DifferenceWalk,
    K: type,
    V: type,
    left: Slice(*(String, *K, entry_value(V))),
    right: Slice(*(String, *K, entry_value(V))),
) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    let above := walk.input.path;
    let mut before: u64 = 0;
    let mut after: u64 = 0;
    while before < left.count or after < right.count limit none {
        let order: Order = if before == left.count {
            .greater
        } else if after == right.count {
            .less
        } else {
            left[before].0.compare(&right[after].0)
        };
        let entry := if order is .greater { &right[after] } else { &left[before] };
        let step: Step = .{ above, name = entry.0 };
        if V == void {
            if not (order is .equal) {
                let place := walk.input.step_begin(.some(&step), .open, "");
                defer walk.input.step_end(place);
                walk.note(
                    if order is .less { "present" } else { "absent" },
                    if order is .less { "absent" } else { "present" },
                )!;
            }
        } else if order is .equal {
            step_compare(walk, .some(&step), left[before].2, right[after].2, secrecy_of(V))!;
        } else {
            lone_note(walk, &step, entry.2, order is .less, secrecy_of(V))!;
        }
        before += if order is .greater { 0 } else { 1 };
        after += if order is .less { 0 } else { 1 };
    }
};
