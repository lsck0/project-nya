//! Reading past what is wrong: `mend` gives a value for every document that has the outline of one, and says of each
//! part that did not read what was found and what stands in its place. For what a person edits, where one bad line must
//! not lose the others.
//!
//! ```nya
//! let read := serde.mend(Settings, bytes, memory, "settings.ns")!;
//! for fault in read.faults {
//!     log.warn("a setting is not as written", fault);
//! }
//! ```
//!
//! `std/serde/walk` reads every part that is right or wrong as a whole, and this file the structs, lists and maps they
//! stand in.
scope mend;

const .{ arena, convert, iter, list, log, math, meta, text } := scope "std";

const .{
    Error,
    Input,
    Mark,
    Step,
    Stopped,
    is_whitespace,
    is_word,
    read_finish,
    CALLS_MAX,
    DEPTH_MAX,
    FINDINGS_MAX,
    FOUND_BYTES_MAX,
    REDACTED,
} := scope "std/serde/input";
const .{ JsonReader } := scope "std/serde/json";
const .{ secret } := scope "std/text";
const .{ is_binary, version_check, NS_MAGIC } := scope "std/serde/ns";
const .{ NsReader } := scope "std/serde/ns_text";
const .{
    Secrecy,
    Serializable,
    base_get,
    default_of,
    document_of,
    element_of,
    field_names,
    name_find,
    part_secrecy,
    parts_of,
    secrecy_of,
    shape_of,
    type_words,
} := scope "std/serde/type";
const .{
    Container,
    Found,
    base_make,
    has_json_keys,
    is_left_out,
    is_newer,
    key_step_read,
    list_make,
    missing_field,
    resolved_read,
    structure_make,
    value_text,
} := scope "std/serde/walk";

/// A part of a document that did not read.
pub const Fault := struct {
    /// Where it stands, and what was expected and found. Nothing of a `#secret` value shows.
    error: Error;
    /// The value in its place as `.ns` spells it, cut as `found` is. Empty where nothing is: an element left out, a
    /// field the type does not have, text behind the end.
    used: String = "";
    /// Of a field the type does not have, all of it as it stands, name and value, for a program that writes it back.
    /// Empty where it does not read, or something of the document is hidden. It may hold a secret, for only the build
    /// that has the field knows its tag.
    #secret
    unread: String = "";
};

pub const Mended := struct(T: type) {
    value: T;
    /// In the order they were met. Empty where the document reads as it stands.
    faults: Slice(*Fault);
};

/// Reads JSON or the text form of `.ns`, told apart by the first bytes. A field that does not parse, has another type,
/// is refused by a clause or is missing takes its default: the part of `defaults` where given, else the one its struct
/// declares, else `.none` for an option. An unknown field is stepped over, and an element of a list, a set or a map that
/// does not read is left out. An array, a tuple and a `#secret` value are read whole or not at all. What has no default
/// breaks what it stands in.
///
/// A clause of a struct that its fields break puts the defaults into the fields the broken entry names.
///
/// An error is left for what has no such repair: a root without `defaults` that is broken itself, a secret that was
/// left out, whose default the next save would keep in its place, the binary form, whose checksum tells that it was
/// damaged, more than 1000 faults, and memory. In the text form a checksum that no longer fits is a fault, as the
/// person's edit is what it tells, and so is a first line that is damaged or gone. A document of a newer version is read
/// as far as the type goes and always has the fault `version_differs`, unless the version itself does not read. One of a
/// newer format is still an error.
///
/// Whoever writes the value back over a document of a newer version gives it this build's version, unless they put the
/// newer one back, and what a known field held that did not read is lost: `unread` is only for fields the type does not
/// have.
///
/// Where the document is not well formed, its lines tell what the brackets no longer do: a struct that closes too early
/// goes on with the next field that is indented as its first one.
///
/// Where a document of a type with a secret is not well formed, nobody can tell where the secret ends, so no fault then
/// shows anything of the document, not even the name of an unknown field.
pub const mend := fn(
    T: type,
    bytes: Slice(*u8),
    memory: *mut arena.Arena,
    source: String = "",
    defaults: ?*T = .none,
) -> Result(Mended(T), Error)
requires T: Serializable and has_json_keys(T)
{
    let mut input: Input = .{ memory, bytes, source, is_text = true, mends = true };
    if is_binary(bytes) {
        let failure := input.failure_at(0, "JSON or the text form of .ns", "the binary form");
        return .error(.syntax(failure));
    }
    // A person may have lost the first line or a part of it. No JSON starts so or has a line that does.
    let is_ns := text.starts_with(bytes, NS_NAME.bytes()) or root_line_find(bytes) is .some(_);
    let mut overlooked := Error[].create(memory);
    input.overlooked = .some(&mut overlooked);
    return if is_ns {
        document_mend(T, "ns text", NsReader.{ input }, defaults)
    } else {
        document_mend(T, "json", JsonReader.{ input }, defaults)
    };
};

/// What the first line of an `.ns` file starts with, however damaged the rest of it is.
const NS_NAME := "ns";
/// How far into a document its root is looked for where the first line does not read.
const ROOT_OFFSET_MAX: u64 = 64;

/// Whether the document can be stepped over to its end, whatever its values are.
const is_well_formed := fn(T: type, start: $R) -> b8 {
    let mut reader := start;
    // The errors of the first line are told by the reading that counts.
    reader.input.overlooked = .none;
    return outline_pass(T, &mut reader) is .value(_);
};

const outline_pass := fn(T: type, reader: *mut $R) -> Result(void, Stopped) {
    reader.begin(T)!;
    reader.skip()!;
    reader.end()!;
};

/// `R` is the reader of either form.
const Mender := struct(R: type) {
    reader: R;
    faults: list.DynamicArray(Fault);
    /// All that were noted, those too that a fault around them took the place of.
    noted: u64 = 0;
    is_malformed: b8;
    /// The document ended inside a part, so nothing it stands in is asked for its close.
    is_cut: b8 = false;
    /// What was read last ended without its closing byte, where a member of what is around it began.
    is_unclosed: b8 = false;
    /// The line that `indentation_at` last looked at: up to where, its start and its indentation.
    seen: u64 = 0;
    line: u64 = 0;
    indentation: u64 = 0;
};

/// An object or a list being read.
const Group := struct {
    container: Container;
    is_list: b8;
    /// Never closed: what follows belongs to what is around it.
    is_ended: b8 = false;
    /// In a document that is not well formed, how far the line is indented that it opened on, and, of a struct or a
    /// map, the first member that starts a line and stands deeper than that one.
    opened: ?u64 = .none;
    indentation: ?u64 = .none;
};

const document_mend := fn(T: type, form: String, start: $R, defaults: ?*T) -> Result(Mended(T), Error) {
    let is_malformed := not is_well_formed(T, start);
    let mut mender: Mender(R) = .{
        reader = start,
        faults = list.DynamicArray(Fault).create(start.input.memory),
        is_malformed,
    };
    mender.reader.input.is_spilled = is_malformed and secrecy_of(T) != .open;
    let read := root_mend(T, &mut mender, defaults);
    let value := read_finish(T, form, &mut mender.reader.input, read)!;
    log.count("serde.read.faults", mender.faults.items.count);
    for fault in mender.faults.items {
        // Not the fault whole, which would show as a secret because of `unread`.
        log.debug(
            "a part of a document was mended",
            .{ type_name = meta.type_info(T).name, refusal = fault.error, used = fault.used },
        );
    }
    return .value(.{ value, faults = mender.faults.items });
};

const root_mend := fn(T: type, mender: *mut Mender($R), defaults: ?*T) -> Result(?T, Stopped) {
    let input := &mut mender.reader.input;
    root_begin(T, mender)!;
    input.start = mender.reader.value_offset();
    let value := part_mend(T, mender, .none, .none, secrecy_of(T), defaults, false)!;
    if not mender.is_cut {
        if let .error(stopped) := mender.reader.end() {
            mender.fault_note(stopped, "")!;
        }
    }
    return .value(value);
};

/// Reads the first line. What is read behind one whose version is damaged is taken for the type's own.
const root_begin := fn(T: type, mender: *mut Mender($R)) -> Result(void, Stopped) {
    let input := &mut mender.reader.input;
    let begun := mender.reader.begin(T);
    let met := input.failure;
    if begun is .error(_) and not input.is_from_newer and let .some(data_version) := input.data_version {
        // The line is damaged behind its version, before that was compared.
        version_check(input, .{ data_version, start = 0 }, T, NS_MAGIC.count + 2)!;
    }
    if let .some(overlooked) := input.overlooked {
        for failure in overlooked.items {
            input.failure = .some(*failure);
            mender.fault_note(.stopped, "")!;
        }
    }
    input.failure = met;
    let .error(stopped) := begun else {
        return .{};
    };
    if not (input.failure is .some(.syntax(_))) {
        return .error(stopped);
    }
    mender.fault_note(stopped, "")!;
    let root: ?u64 = if R.HAS_COMMENTS { root_find(input.bytes) } else { .none };
    if let .some(start) := root {
        input.position = start;
    } else if text.starts_with(input.bytes, NS_NAME.bytes()) {
        // The error may be in a comment further down.
        input.position = line_end(input.bytes, input.position);
    } else {
        input.position = 0;
    }
    // A comment that is no UTF-8 ends with its line.
    while not space_pass(mender)! limit none {
        input.position = line_end(input.bytes, input.position);
    }
};

/// Where the root of an `.ns` text starts whose first line does not read. The break behind that line may be lost, so the
/// root may stand in it too. Without a `.{` there, a line that starts like a root comes before a lone `(` or `.` in the
/// first one, which may be the damage.
const root_find := fn(bytes: Slice(*u8)) -> ?u64 {
    let line := bytes[..math.min(line_end(bytes, 0), ROOT_OFFSET_MAX)];
    let first := line[..text.find(line, "//".bytes()).or(line.count)];
    let mut at: u64 = 0;
    while at < first.count and not is_root(first[at..]) limit none {
        at += 1;
    }
    let in_first: ?u64 = if at < first.count { .some(at) } else { .none };
    if text.find(first, ".{".bytes()) is .some(_) {
        return in_first;
    }
    return if let .some(start) := root_line_find(bytes) { .some(start) } else { in_first };
};

/// The first line that starts like the root of an `.ns` text, behind its indentation.
const root_line_find := fn(bytes: Slice(*u8)) -> ?u64 {
    let mut line: u64 = 0;
    while line < bytes.count and line < ROOT_OFFSET_MAX limit none {
        let at := line + indentation_bytes(bytes[line..]);
        if is_root(bytes[at..]) {
            return .some(at);
        }
        line = line_end(bytes, at);
    }
    return .none;
};

/// Whether a `.{`, a `(` or the `.` of a variant stands at the front, and not the point of a number.
const is_root := fn(words: Slice(*u8)) -> b8 {
    return text.starts_with(words, "(".bytes()) or (words.count > 1 and words[0] == '.' and words[1] > '9');
};

/// Behind the line that `position` stands on.
const line_end := fn(bytes: Slice(*u8), position: u64) -> u64 {
    let rest := bytes[position..];
    return if let .some(count) := text.find(rest, "\n".bytes()) { position + count + 1 } else { bytes.count };
};

/// Puts the error that waits into the list.
const Mender.fault_note := fn(mender: *mut Mender($R), stopped: Stopped, used: String) -> Result(void, Stopped) {
    let input := &mut mender.reader.input;
    let .some(failure) := input.failure else {
        return .error(stopped);
    };
    if stopped is .out_of_memory {
        return .error(stopped);
    }
    if mender.noted >= FINDINGS_MAX {
        let failure_last := input.failure_here(f"at most {FINDINGS_MAX} faults", "one more");
        return .error(input.stop(.limit_exceeded(failure_last)));
    }
    mender.noted += 1;
    _ = mender.faults.push(.{ error = failure, used = text.truncate(used, FOUND_BYTES_MAX).copy(input.memory)! })!;
    input.failure = .none;
    input.is_unknown = false;
};

/// The value of a field, an element, a payload or the root, and `default` in place of one that does not read. An
/// element without one is `.none`, and anything else without one is the error of what it stands in. Leaves the reader
/// behind the value, where the next part or the end of `group` is to stand.
///
/// A part that is given up is stepped over from its start, so a byte is read at most once for each level around it.
const part_mend := fn(
    T: type,
    mender: *mut Mender($R),
    group: ?*mut Group,
    step: ?*Step,
    $secrecy: Secrecy,
    default: ?*T,
    $is_element: b8,
) -> Result(?T, Stopped)
limit depth CALLS_MAX
{
    let input := &mut mender.reader.input;
    input.frame_begin()!;
    defer input.frame_end();
    let mark := input.mark();
    let kept_count := mender.faults.items.count;
    let indentation := mender.indentation_at(input.position);
    defer input.step_end(mark.place);
    _ = input.step_begin(step, secrecy, type_words(T));
    input.values += if step is .some(_) { 1 } else { 0 };
    let mut read: Result(T, Stopped) = if is_left_out(&mender.reader, secrecy) {
        .error(input.stop_redacted())
    } else {
        value_mend(T, mender, default)
    };
    if read is .value(_) {
        if let .error(stopped) := part_end(mender, group) {
            read = .error(stopped);
        }
    }
    let stopped: Stopped = switch read {
        case .value(value): {
            return .value(.some(value));
        };
        case .error(met): { met };
    };
    input.memory_note(stopped);
    // The next save would lose a secret that a default stands in for. Elsewhere the word is a mistake as any other.
    let is_lost := input.failure is .some(.redacted(_)) and secrecy != .open;
    let is_final := stopped is .out_of_memory or is_lost;
    if is_final or (default is .none and not is_element) {
        return .error(stopped);
    }
    // The part is given up whole, and with it what was wrong inside it.
    mender.faults.truncate(kept_count);
    let used := if let .some(value) := default { used_text(value, input, secrecy) } else { "" };
    mender.fault_note(stopped, used)!;
    input.restore(mark);
    mender.is_cut = false;
    mender.is_unclosed = false;
    _ = part_pass(mender, group, indentation, true)!;
    return .value(if let .some(value) := default { .some(*value) } else { .none });
};

/// Nothing of a secret, but an open field of a struct that has one beside it shows.
const used_text := fn(value: *$T, input: *mut Input, $secrecy: Secrecy) -> String {
    return if input.secret is .some(_) or secrecy != .open { REDACTED } else { value_text(value, input) };
};

/// The close of a payload, which is missing where what stands in it was never closed either.
const payload_end := fn(mender: *mut Mender($R)) -> Result(void, Stopped) {
    if mender.is_cut or mender.is_unclosed {
        mender.reader.input.leave();
        return .{};
    }
    mender.reader.payload_close()!;
};

const value_mend := fn(T: type, mender: *mut Mender($R), default: ?*T) -> Result(T, Stopped)
limit depth CALLS_MAX
{
    const SHAPE := shape_of(T);
    let input := &mut mender.reader.input;
    input.frame_begin()!;
    defer input.frame_end();
    if input.secret is .some(_) {
        // How many parts of it are wrong is as much its own affair as which.
        return value_read(T, mender);
    } else if SHAPE == .structure {
        return structure_mend(T, mender, default);
    } else if SHAPE == .list {
        return list_mend(T, mender);
    } else if SHAPE == .set {
        return set_mend(T, mender);
    } else if SHAPE == .map {
        return map_mend(T, mender);
    } else if SHAPE == .alternatives {
        return union_mend(T, mender);
    } else if SHAPE == .optional {
        let presence := mender.reader.option_read()!;
        if presence == .none {
            return .value(.none);
        }
        let below: ?*element_of(T) = if let .some(held) := default and let .some(value) := held {
            .some(value)
        } else {
            .none
        };
        let value := value_mend(element_of(T), mender, below)!;
        if presence == .wrapped {
            payload_end(mender)!;
        }
        return .value(.some(value));
    } else if SHAPE == .pointer {
        input.enter()!;
        let below: ?*element_of(T) = if let .some(held) := default { .some(*held) } else { .none };
        let value := value_mend(element_of(T), mender, below)!;
        input.leave();
        let room := input.memory.push_uninitialized(element_of(T), 1)!;
        room[0] = value;
        return .value(&room[0]);
    } else if SHAPE == .distinct_value or SHAPE == .written {
        let held: ?element_of(T) = if let .some(value) := default { .some(base_get(value)) } else { .none };
        let below: ?*element_of(T) = if let .some(base) := &held { .some(base) } else { .none };
        return base_make(T, value_mend(element_of(T), mender, below)!, input);
    } else {
        return value_read(T, mender);
    }
};

/// Whole or not at all, as every other reader does.
const value_read := fn(T: type, mender: *mut Mender($R)) -> Result(T, Stopped) {
    let .some(value) := resolved_read(T, &mut mender.reader)! else {
        return .error(mender.reader.input.stop_value(type_words(T), "a value with an error in it"));
    };
    return .value(value);
};

const structure_mend := fn(T: type, mender: *mut Mender($R), default: ?*T) -> Result(T, Stopped)
limit depth CALLS_MAX
{
    const FIELDS := meta.fields(T);
    const NAMES := field_names(T);
    const PARTS := meta.fields(parts_of(T));
    const REMOVED := document_of(T).removed;
    let input := &mut mender.reader.input;
    let above := input.path;
    let mut parts := meta.unwritten(parts_of(T));
    let mut filled: b8[FIELDS.count] = .{};
    let mut hint: u64 = 0;
    let mut group: Group = .{ container = mender.reader.record_open(type_words(T))!, is_list = false };
    while let .some(member) := part_next(mender, &mut group)! limit none {
        let found := name_find(NAMES, member.name, hint);
        let is_repeated := if let .some(index) := found { filled[index] } else { false };
        if found is .none or is_repeated {
            // A newer version may have given the name to another field.
            let is_removed := input.data_version is .some(_) and not input.is_from_newer
                and name_find(REMOVED, member.name) is .some(_);
            if not is_removed {
                let expected := if is_repeated { "each field once" } else { f"a field of {type_words(T)}" };
                let failure := input.failure_member(member.name, member.offset, expected, member.name);
                let stopped := input.stop(if is_repeated { .syntax(failure) } else { .unknown_field(failure) });
                mender.fault_note(stopped, "")!;
            }
            let noted := mender.faults.items.count;
            let end := part_pass(mender, .some(&mut group), mender.indentation_at(input.position), not is_removed)!;
            if let .some(ended_at) := end and found is .none and not is_removed and not input.is_hidden
                and not input.is_spilled {
                    // In JSON the name stands behind its quote.
                    let start := if R.HAS_COMMENTS { member.offset } else { member.offset - 1 };
                    let .value(unread) := text.from_utf8(input.bytes[start .. ended_at]) else {
                        continue;
                    };
                    mender.faults.items[noted - 1].unread = unread.copy(input.memory)!;
                }
            continue;
        }
        let index := found.or(0);
        filled[index] = true;
        hint = index + 1;
        let step: Step = .{ above, name = member.name, offset = mender.reader.value_offset() };
        unroll for (field_index, field) in FIELDS |> iter.enumerate() {
            if index == field_index {
                let fallback := field_fallback(field, default);
                let below: ?*field.type = if let .some(held) := &fallback { .some(held) } else { .none };
                let read := part_mend(
                    field.type,
                    mender,
                    .some(&mut group),
                    .some(&step),
                    part_secrecy(field),
                    below,
                    false,
                )!;
                let .some(value) := read else {
                    // Only an element is ever left out.
                    return .error(input.stop_value(type_words(field.type), "a value with an error in it"));
                };
                meta.field_set(&mut parts, PARTS[field_index], value);
            }
        }
    }

    unroll for (field_index, field) in FIELDS |> iter.enumerate() {
        if not filled[field_index] {
            let is_later := is_newer(field, input);
            let fallback := field_fallback(field, default);
            if fallback is .none or not is_later {
                input.failure = .some(missing_field(input, field, mender.reader.end_offset()));
            }
            let .some(value) := fallback else {
                return .error(.stopped);
            };
            if not is_later {
                mender.fault_note(.stopped, used_text(&value, input, part_secrecy(field)))!;
            }
            meta.field_set(&mut parts, PARTS[field_index], value);
        }
    }
    clause_mend(T, mender, &mut parts, default)!;
    return structure_make(T, parts, input);
};

/// What a field takes in place of what does not read.
const field_fallback := fn($field: meta.FieldInfo, default: ?*$T) -> ?field.type {
    if let .some(whole) := default {
        return .some(meta.field_get(*whole, field));
    }
    if let .some(value) := default_of(field) {
        return .some(value);
    }
    if shape_of(field.type) == .optional {
        return .some(.none);
    }
    return .none;
};

/// Each entry of the struct's clause that its fields break gets the defaults of the fields it names, once. What is
/// broken still is for `structure_make` to refuse.
const clause_mend := fn(T: type, mender: *mut Mender($R), parts: *mut $P, default: ?*T) -> Result(void, Stopped) {
    if P != T {
        let input := &mut mender.reader.input;
        unroll for entry in meta.clause(T) {
            const SOURCE := meta.source(*entry);
            let broken := if let .some(found) := convert.broken(T, parts) {
                meta.source(found) == SOURCE
            } else {
                false
            };
            if broken {
                let mut used := text.Buffer.create(input.scratch());
                unroll for (index, field) in meta.fields(T) |> iter.enumerate() {
                    if name_find(entry.names, field.name) is .some(_) {
                        if let .some(value) := field_fallback(field, default) {
                            meta.field_set(parts, meta.fields(P)[index], value);
                            let shown := used_text(&value, input, part_secrecy(field));
                            let comma := if used.count > 0 { ", " } else { "" };
                            used.write(f"{comma}{field.name} = {shown}")!;
                        }
                    }
                }
                if used.count > 0 {
                    let stopped := input.stop_value(f"`{SOURCE}`", "parts that break it");
                    mender.fault_note(stopped, used.view())!;
                }
            }
        }
    }
};

/// The elements of a list, collected in the scratch arena: where the result is a growing list or a slice, they are
/// copied once into the arena of the result with the count known, and where it holds its elements itself none is.
const list_mend := fn(T: type, mender: *mut Mender($R)) -> Result(T, Stopped) {
    const E := element_of(T);
    let input := &mut mender.reader.input;
    let collected := elements_mend(E, type_words(T), mender)!;
    if meta.generic(T) != Slice and meta.generic(T) != list.DynamicArray {
        return list_make(T, collected, input);
    }
    let mut kept := list.DynamicArray(E).create(input.memory);
    kept.reserve(collected.items.count)!;
    kept.append(collected.items)!;
    return list_make(T, kept, input);
};

const elements_mend := fn(E: type, expected: String, mender: *mut Mender($R)) -> Result(list.DynamicArray(E), Stopped)
limit depth CALLS_MAX
{
    let input := &mut mender.reader.input;
    let above := input.path;
    let mut items := list.DynamicArray(E).create(input.scratch());
    let mut group: Group = .{ container = mender.reader.list_open(false, expected)!, is_list = true };
    let mut index: u64 = 0;
    while part_next(mender, &mut group)! is .some(_) limit none {
        let step: Step = .{ above, index = .some(index), offset = mender.reader.value_offset() };
        let read := part_mend(E, mender, .some(&mut group), .some(&step), secrecy_of(E), .none, true)!;
        if let .some(item) := read {
            _ = items.push(item)!;
        }
        index += 1;
    }
    return .value(items);
};

const set_mend := fn(T: type, mender: *mut Mender($R)) -> Result(T, Stopped)
limit depth CALLS_MAX
{
    let members := elements_mend(element_of(T), type_words(T), mender)!;
    let mut made := T.create(mender.reader.input.memory);
    for member in members.items {
        if not made.insert(*member)! {
            let failure := mender.reader.input.failure_here("each element once", "an element again");
            mender.fault_note(mender.reader.input.stop(.syntax(failure)), "")!;
        }
    }
    return .value(made);
};

/// The first of two entries with one key stays.
const entry_mend := fn(mender: *mut Mender($R), entries: *mut $M, key: $K, value: $V) -> Result(void, Stopped) {
    let input := &mut mender.reader.input;
    if entries.contains(key) {
        let stopped := input.stop(.syntax(input.failure_here("each key once", "a key again")));
        return mender.fault_note(stopped, "");
    }
    entries.put(key, value)!;
};

const map_mend := fn(T: type, mender: *mut Mender($R)) -> Result(T, Stopped)
limit depth CALLS_MAX
{
    const K := meta.argument_types(T)[0];
    const V := meta.argument_types(T)[1];
    let input := &mut mender.reader.input;
    let mut entries := T.create(input.memory);
    if R.MAPS_ARE_OBJECTS {
        let above := input.path;
        let mut group: Group = .{ container = mender.reader.record_open(type_words(T))!, is_list = false };
        while let .some(member) := part_next(mender, &mut group)! limit none {
            let name := if input.is_spilled { REDACTED } else { member.name };
            let named: Step = .{ above, name, offset = member.offset };
            switch key_step_read(K, input, member.name, &named) {
                case .value(key): {
                    let step: Step = .{ above, name, offset = mender.reader.value_offset() };
                    let read := part_mend(V, mender, .some(&mut group), .some(&step), secrecy_of(V), .none, true)!;
                    if let .some(value) := read {
                        entry_mend(mender, &mut entries, key, value)!;
                    }
                };
                case .error(stopped): {
                    mender.fault_note(stopped, "")!;
                    _ = part_pass(mender, .some(&mut group), mender.indentation_at(input.position), true)!;
                };
            }
        }
    } else {
        for entry in elements_mend((K, V), type_words(T), mender)!.items {
            entry_mend(mender, &mut entries, entry.0, entry.1)!;
        }
    }
    return .value(entries);
};

/// A payload that is a struct keeps those of its fields that read. An unknown variant breaks the whole.
const union_mend := fn(U: type, mender: *mut Mender($R)) -> Result(U, Stopped)
limit depth CALLS_MAX
{
    let input := &mut mender.reader.input;
    let start := input.mark();
    let found := mender.reader.variant_open(type_words(U))!;
    unroll for variant in meta.variants(U) {
        if variant.type != void and part_secrecy(variant) != .secret {
            if variant.name == found.name and found.has_payload {
                let step: Step = .{ above = input.path, name = variant.name, offset = mender.reader.value_offset() };
                let read := part_mend(variant.type, mender, .none, .some(&step), part_secrecy(variant), .none, false)!;
                payload_end(mender)!;
                let .some(payload) := read else {
                    return .error(input.stop_value(type_words(variant.type), "a value with an error in it"));
                };
                return .value(meta.variant_make(U, variant, payload));
            }
        }
    }
    // The rest has nothing to mend.
    input.restore(start);
    return value_read(U, mender);
};

// Finding the next part

/// The next member or element, or `.none` behind the last. Where neither stands, that is a fault, and the next one is
/// looked for behind it.
const part_next := fn(mender: *mut Mender($R), group: *mut Group) -> Result(?Found, Stopped) {
    let input := &mut mender.reader.input;
    // Every turn but the last takes a byte.
    loop limit none {
        if group.is_ended or mender.is_cut {
            input.leave();
            mender.is_unclosed = group.is_ended;
            return .value(.none);
        }
        if mender.is_malformed and group.opened is .none {
            group.opened = .some(mender.indentation_at(input.position));
        }
        let mark := input.mark();
        let read: Result(?Found, Stopped) = if group.is_list {
            switch mender.reader.element_next(&mut group.container) {
                case .value(true): { .value(.some(.{ name = "", offset = input.position })) };
                case .value(false): { .value(.none) };
                case .error(stopped): { .error(stopped) };
            }
        } else {
            mender.reader.member_next(&mut group.container)
        };
        let stopped: Stopped = switch read {
            case .value(.some(found)): {
                // In JSON a quote stands before the name.
                let at := found.offset - (if group.is_list or R.HAS_COMMENTS { 0 } else { 1 });
                if starts_outside(mender, group, at) {
                    input.restore(mark);
                    input.position = at;
                    let close := char.from(group.container.close).or('?');
                    mender.fault_note(input.stop_syntax(f"`{close}`", input.front_words()), "")!;
                    group.is_ended = true;
                    continue;
                }
                member_seen(mender, group, at);
                return .value(.some(found));
            };
            case .value(.none): {
                if goes_on(mender, group, mark)! {
                    continue;
                }
                return .value(.none);
            };
            case .error(met): { met };
        };
        mender.fault_note(stopped, "")!;
        input.restore(mark);
        if space_pass(mender)! and input.front() == ',' {
            input.position += 1;
            _ = space_pass(mender)!;
        }
        part_resume(mender, group, mender.indentation_at(input.position));
    }
};

/// Whether the part at `at` is a member of what is around `group`, whose closing line is gone: it starts a line that is
/// indented no deeper than the one `group` opened on. The first members of a struct have to stand deeper, or its lines
/// tell nothing. A list has no members.
const starts_outside := fn(mender: *mut Mender($R), group: *Group, at: u64) -> b8 {
    let input := &mender.reader.input;
    let .some(opened) := group.opened else {
        return false;
    };
    // Nothing stands around the root.
    if input.path is .none or (not group.is_list and group.indentation is .none) {
        return false;
    }
    if group.is_list and not is_member(input.bytes[at..], R.HAS_COMMENTS) {
        return false;
    }
    return if let .some(indentation) := mender.line_begun(at) { indentation <= opened } else { false };
};

const member_seen := fn(mender: *mut Mender($R), group: *mut Group, at: u64) {
    let .some(opened) := group.opened else {
        return;
    };
    if group.indentation is .none and not group.is_list {
        if let .some(indentation) := mender.line_begun(at) {
            // Nothing stands around the root whose fields these could be.
            if indentation > opened or mender.reader.input.path is .none {
                group.indentation = .some(indentation);
            }
        }
    }
};

/// Whether the struct or map that just closed goes on: the next line has a member, indented as its own are, or less but
/// deeper than the line it opened on, where the first one seen was of a part inside it whose opening line is gone. One
/// closing bracket too many would otherwise lose all that follows it. `inside` is the place before that bracket.
const goes_on := fn(mender: *mut Mender($R), group: *mut Group, inside: Mark) -> Result(b8, Stopped) {
    let input := &mut mender.reader.input;
    let .some(own) := group.indentation else {
        return .value(false);
    };
    let opened := group.opened.or(own);
    let behind := input.mark();
    let mut is_readable := space_pass(mender)!;
    if is_readable and input.front() == ',' {
        input.position += 1;
        is_readable = space_pass(mender)!;
    }
    let next := input.position;
    let indentation := mender.line_begun(next).or(u64.maximum);
    let is_own := indentation == own or (opened < indentation and indentation < own);
    if not is_readable or not is_own or not is_member(input.bytes[next..], R.HAS_COMMENTS) {
        input.restore(behind);
        return .value(false);
    }
    group.indentation = .some(indentation);
    input.restore(inside);
    input.position = behind.position - 1;
    mender.fault_note(input.stop_syntax("the next field", input.front_words()), "")!;
    input.position = next;
    group.container.count = 0;
    return .value(true);
};

/// Whether what stands behind a part is what may: a comma, the end of `group`, or the end of the document, which the
/// next part's search tells. A member right behind lacks its comma, which is a fault of its own and costs neither.
const part_end := fn(mender: *mut Mender($R), group: ?*mut Group) -> Result(void, Stopped) {
    let input := &mut mender.reader.input;
    let .some(around) := group else {
        return .{};
    };
    if mender.is_cut {
        return .{};
    }
    if mender.is_unclosed {
        // What follows is a member, which no list has: that was not closed either.
        around.is_ended = around.is_list;
        mender.is_unclosed = around.is_list;
        around.container.count = 0;
        return .{};
    }
    input.space_skip(R.HAS_COMMENTS)!;
    let is_end := input.position >= input.bytes.count;
    if is_end or input.front() == ',' or input.front() == around.container.close {
        return .{};
    }
    let close := char.from(around.container.close).or('?');
    let stopped := input.stop_syntax(f"`,` or `{close}`", input.front_words());
    if around.is_list or not is_member(input.bytes[input.position..], R.HAS_COMMENTS) {
        return .error(stopped);
    }
    around.container.count = 0;
    return mender.fault_note(stopped, "");
};

/// Goes from the start of a part that is not wanted to behind it: by its own form where it has one, else to where the
/// next part seems to start, which is a fault too unless one was noted. Answers where its own form ended.
const part_pass := fn(
    mender: *mut Mender($R),
    group: ?*mut Group,
    indentation: u64,
    is_noted: b8,
) -> Result(?u64, Stopped) {
    let input := &mut mender.reader.input;
    let mark := input.mark();
    let mut passed: Result(void, Stopped) = mender.reader.skip();
    let ended_at := input.position;
    if passed is .value(_) {
        passed = part_end(mender, group);
    }
    let .error(stopped) := passed else {
        return .value(.some(ended_at));
    };
    if stopped is .out_of_memory {
        return .error(stopped);
    }
    if not is_noted {
        mender.fault_note(stopped, "")!;
    }
    input.failure = .none;
    input.restore(mark);
    if let .some(around) := group {
        part_resume(mender, around, indentation);
    } else {
        input.position = input.bytes.count;
        mender.is_cut = true;
    }
    return .value(.none);
};

/// Steps over whitespace, and over comments up to one that is no UTF-8, before which it says no.
const space_pass := fn(mender: *mut Mender($R)) -> Result(b8, Stopped) {
    let input := &mut mender.reader.input;
    if let .error(stopped) := input.space_skip(R.HAS_COMMENTS) {
        if stopped is .out_of_memory {
            return .error(stopped);
        }
        input.failure = .none;
        return .value(false);
    }
    return .value(true);
};

/// The next part starts behind a comma outside of any bracket, or on a line that is indented no deeper than the broken
/// part's, or than the members of `group` are, and starts like a member: so a string or a bracket that never closes
/// costs its own line and not the document.
/// Stops at the byte that closes the group too. Takes at least a byte unless it stands at that one or at the end.
const part_resume := fn(mender: *mut Mender($R), group: *mut Group, line_own: u64) {
    let input := &mut mender.reader.input;
    let own := group.indentation.or(line_own);
    let mut closers: u8[DEPTH_MAX] = .{};
    let mut depth: u64 = 0;
    // The next part has no comma before it.
    group.container.count = 0;
    while input.position < input.bytes.count limit none {
        let byte := input.front();
        let rest := input.bytes[input.position..];
        if byte == '"' {
            input.position += string_bytes(rest);
            continue;
        }
        if R.HAS_COMMENTS and text.starts_with(rest, "//".bytes()) {
            input.position += text.find(rest, "\n".bytes()).or(rest.count);
            continue;
        }
        if R.HAS_COMMENTS and byte == '\'' {
            input.position += character_bytes(rest);
            continue;
        }
        if depth == 0 and byte == group.container.close {
            return;
        }
        input.position += 1;
        switch byte {
            case ',': {
                if depth == 0 {
                    return;
                }
            };
            case '{', '[', '(': {
                if depth < closers.count {
                    closers[depth] = if byte == '{' { '}' } else if byte == '[' { ']' } else { ')' };
                    depth += 1;
                }
            };
            case '}', ']', ')': {
                // One that closes nothing inside the part may still close an outer bracket of it.
                let mut level := depth;
                while level > 0 and closers[level - 1] != byte limit iterations DEPTH_MAX {
                    level -= 1;
                }
                if level > 0 {
                    depth = level - 1;
                } else if byte == group.container.close {
                    input.position -= 1;
                    return;
                }
            };
            case '\n': {
                let line := input.bytes[input.position..];
                let indentation := indentation_bytes(line);
                if indentation <= own and indentation < line.count {
                    let words := line[indentation..];
                    if words[0] == group.container.close {
                        return;
                    }
                    if is_member(words, R.HAS_COMMENTS) {
                        // A list has no members, and a member as far out as the line its struct opened on is none of
                        // its own, but at the root.
                        let is_outside := indentation < own and indentation <= group.opened.or(indentation);
                        group.is_ended = group.is_list or (is_outside and input.path is .some(_));
                        return;
                    }
                }
            };
            case _: {};
        }
    }
    mender.is_cut = true;
};

/// How far the line that `position` stands on is indented. Asked at places that mostly go up, it looks at each byte
/// once, however many parts a line has.
const Mender.indentation_at := fn(mender: *mut Mender($R), position: u64) -> u64 {
    let bytes := mender.reader.input.bytes;
    if position < mender.seen {
        // On the way back to a part given up, which is on the line of the start asked for before or on one above it.
        if position >= mender.line {
            return mender.indentation;
        }
        mender.seen = 0;
        mender.line = 0;
        mender.indentation = 0;
    }
    let mut start := position;
    while start > mender.seen and bytes[start - 1] != '\n' limit none {
        start -= 1;
    }
    if start > mender.seen or start == 0 {
        mender.line = start;
        mender.indentation = indentation_bytes(bytes[start..]);
    }
    mender.seen = position;
    return mender.indentation;
};

/// The indentation of the line that starts with `position`, `.none` where something stands before it.
const Mender.line_begun := fn(mender: *mut Mender($R), position: u64) -> ?u64 {
    let indentation := mender.indentation_at(position);
    return if position == mender.line + indentation { .some(indentation) } else { .none };
};

const indentation_bytes := fn(line: Slice(*u8)) -> u64 {
    let mut count: u64 = 0;
    while count < line.count and (line[count] == ' ' or line[count] == '\t') limit none {
        count += 1;
    }
    return count;
};

/// The bytes of a string with its quotes, or up to the end of its line where it does not close there: neither form lets
/// one run over it.
const string_bytes := fn(rest: Slice(*u8)) -> u64 {
    let mut count: u64 = 1;
    while count < rest.count and rest[count] != '\n' limit none {
        if rest[count] == '"' {
            return count + 1;
        }
        let is_escape := rest[count] == '\\' and count + 1 < rest.count and rest[count + 1] != '\n';
        count += if is_escape { 2 } else { 1 };
    }
    return count;
};

/// The bytes of a character with its quotes, the longest `'\u{10FFFF}'`, or of the lone quote.
const character_bytes := fn(rest: Slice(*u8)) -> u64 {
    let is_escape := rest.count > 1 and rest[1] == '\\';
    let first: u64 = if is_escape { 3 } else { 2 };
    let end := math.min(rest.count, 12);
    // A range that ends before it starts would trap.
    for count in math.min(first, end) .. end {
        if rest[count] == '\'' {
            return count + 1;
        }
    }
    return 1;
};

/// Whether `name =` stands at the front, in JSON `"name":`.
const is_member := fn(words: Slice(*u8), is_nya: b8) -> b8 {
    let mut count: u64 = 0;
    if is_nya {
        while count < words.count and is_word(words[count]) limit none {
            count += 1;
        }
    } else if words.count > 0 and words[0] == '"' {
        count = string_bytes(words);
    }
    if count == 0 {
        return false;
    }
    while count < words.count and is_whitespace(words[count]) and words[count] != '\n' limit none {
        count += 1;
    }
    return count < words.count and words[count] == (if is_nya { '=' } else { ':' });
};
