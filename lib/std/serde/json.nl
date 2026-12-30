//! JSON, RFC 8259, read and written in one pass over the type.
scope json;

const .{ arena, list, math, meta, text } := scope "std";

const .{
    Error,
    Escapes,
    Input,
    Stopped,
    is_whitespace,
    integer_write,
    output_restore,
    read_finish,
    write_finish,
    CALLS_MAX,
    REDACTED,
} := scope "std/serde/input";
const .{ Secrets, Serializable, are_secrets_settled, secrecy_of, type_words, SECRETS_HELP } := scope "std/serde/type";
const .{
    Container,
    Found,
    ListStyle,
    Presence,
    Variant,
    child_write,
    document_read,
    float_spelled,
    has_json_keys,
    is_infinite,
    is_nan,
    number_parse,
    quoted_write,
} := scope "std/serde/walk";

const JSON_INDENT: u64 = 2;

/// The longest indentation written in one piece: 64 spaces.
const SPACES := "                                                                ";

const REDACTED_JSON := "\"<redacted>\"";

/// `pretty` is for writing, the rest for reading.
pub const JsonOptions := struct {
    /// One member or element per line.
    pretty: b8 = false;
    /// What errors call the bytes.
    source: String = "";
    absent: Absent = .refuse;
    surrogates: Surrogates = .refuse;
    unknown_fields: UnknownFields = .refuse;
    /// As `NsOptions.skipped`, and takes the fields that `unknown_fields` skips.
    skipped: ?*mut list.DynamicArray(Error) = .none;
    /// As `NsOptions.skipped_more`.
    skipped_more: ?*mut u64 = .none;
};

/// What half a surrogate pair in a string reads as, which is no character: an error, or U+FFFD in its place.
pub const Surrogates := enum {
    refuse;
    replace;
};

/// What a field that the document leaves out is: an error, or its default, `.none` for an option without one. A field
/// with neither is an error in both.
pub const Absent := enum {
    refuse;
    fill;
};

/// What a member is that the type has no field for: an error, or a value stepped over.
pub const UnknownFields := enum {
    refuse;
    skip;
};

/// Everything read is copied into `memory`, so the value outlives `bytes`.
pub const json_parse := fn(
    T: type,
    bytes: Slice(*u8),
    memory: *mut arena.Arena,
    options: JsonOptions = .{},
) -> Result(T, Error)
requires T: Serializable and has_json_keys(T)
{
    let input: Input = .{
        memory,
        bytes,
        source = options.source,
        is_text = true,
        fills_absent = options.absent == .fill,
        skips_fields = options.unknown_fields == .skip,
        skipped = options.skipped,
        skipped_more = options.skipped_more,
    };
    let mut reader: JsonReader = .{
        input,
        escapes = if options.surrogates == .replace { .json_replacing } else { .json },
    };
    return read_finish(T, "json", &mut reader.input, document_read(T, &mut reader));
};

/// Fields come in declaration order. A NaN or an infinity is `value_refused`, since JSON has neither. An error leaves
/// `out` as it was. With `.write` a secret whose own JSON is `"<redacted>"` is `value_refused`, since it would read as
/// one left out.
pub const json_write := fn(
    out: *mut text.Buffer,
    value: $T,
    options: JsonOptions = .{},
    $secrets: Secrets = .refused,
) -> Result(void, Error)
requires T: Serializable and has_json_keys(T) and meta.require(are_secrets_settled(T, secrets), SECRETS_HELP)
{
    let before := *out;
    let mut writer: JsonWriter = .{ input = .{ memory = context.temporary }, out, options, secrets };
    let written := child_write(&mut writer, &value, .none, secrecy_of(T));
    if written is .error(_) {
        output_restore(out, before);
    }
    write_finish(T, "json", &mut writer.input, out.count - before.count, written)!;
};

// Reading JSON, RFC 8259

pub const JsonReader := struct {
    input: Input;
    escapes: Escapes = .json;
};

pub const JsonReader.HAS_EXPRESSIONS: b8 = false;

pub const JsonReader.MAPS_ARE_OBJECTS: b8 = true;

pub const JsonReader.HAS_COMMENTS: b8 = false;

pub const JsonReader.begin := fn(reader: *mut JsonReader, _: type) -> Result(void, Stopped) {
    reader.input.space_skip(false)!;
};

pub const JsonReader.end := fn(reader: *mut JsonReader) -> Result(void, Stopped) {
    reader.input.space_skip(false)!;
    if reader.input.position < reader.input.bytes.count {
        return .error(reader.input.stop_syntax("the end", reader.input.front_words()));
    }
};

pub const JsonReader.value_offset := fn(reader: *JsonReader) -> u64 {
    return reader.input.position;
};

/// The byte that closed the struct just read.
pub const JsonReader.end_offset := fn(reader: *JsonReader) -> u64 {
    return reader.input.position - 1;
};

/// Whether a value left out stands at the front, where a secret belongs. Elsewhere it is a string as any other.
pub const JsonReader.is_redacted := fn(reader: *JsonReader, is_secret: b8) -> b8 {
    return is_secret and text.starts_with(reader.input.bytes[reader.input.position..], REDACTED_JSON.bytes());
};

/// The error where another value stands than the one wanted, or none at all.
pub const JsonReader.stop_other := fn(reader: *mut JsonReader, expected: String) -> Stopped {
    let input := &mut reader.input;
    let found: ?String = switch input.front() {
        case '{': { .some("an object") };
        case '[': { .some("an array") };
        case '"': { .some("a string") };
        case 't', 'f': { .some("a boolean") };
        case 'n': { .some("null") };
        case '-', '0' ..= '9': { .some("a number") };
        case _: { .none };
    };
    return if let .some(words) := found {
        input.stop_type(expected, words)
    } else {
        input.stop_syntax(expected, input.front_words())
    };
};

pub const JsonReader.boolean_read := fn(reader: *mut JsonReader) -> Result(b8, Stopped) {
    let is_true := reader.input.front() == 't';
    if not is_true and reader.input.front() != 'f' {
        return .error(reader.stop_other("b8"));
    }
    reader.input.word_expect(if is_true { "true" } else { "false" })!;
    return .value(is_true);
};

/// A number as JSON spells it: no leading zero, digits on both sides of a point.
pub const JsonReader.number_read := fn(reader: *mut JsonReader, expected: String) -> Result(String, Stopped) {
    let input := &mut reader.input;
    if input.front() != '-' and not text.is_digit(input.front()) {
        return .error(reader.stop_other(expected));
    }
    let start := input.position;
    let number := input.number_read()!;
    if let .some(at) := number_unexpected(number.bytes()) {
        input.position = start + math.min(at, number.count - 1);
        return .error(input.stop_syntax("a number as JSON spells it", input.front_words()));
    }
    return .value(number);
};

/// The first byte with which it is no number of JSON's grammar, its count where it ends too soon.
pub const number_unexpected := fn(bytes: Slice(*u8)) -> ?u64 {
    let first: u64 = if bytes.count > 0 and bytes[0] == '-' { 1 } else { 0 };
    let mut at := digits_end(bytes, first);
    let mut is_json := at > first and (bytes[first] != '0' or at == first + 1);
    if is_json and at < bytes.count and bytes[at] == '.' {
        let end := digits_end(bytes, at + 1);
        is_json = end > at + 1;
        at = end;
    }
    if is_json and at < bytes.count and (bytes[at] == 'e' or bytes[at] == 'E') {
        at += 1;
        if at < bytes.count and (bytes[at] == '+' or bytes[at] == '-') {
            at += 1;
        }
        let end := digits_end(bytes, at);
        is_json = end > at;
        at = end;
    }
    return if is_json and at == bytes.count { .none } else { .some(at) };
};

const digits_end := fn(bytes: Slice(*u8), start: u64) -> u64 {
    let mut end := start;
    while end < bytes.count and text.is_digit(bytes[end]) limit none {
        end += 1;
    }
    return end;
};

/// A 128 bit integer comes as a number or as text, since most peers keep a number in an `f64`.
pub const JsonReader.integer_read := fn(reader: *mut JsonReader, T: type) -> Result(T, Stopped) {
    if (T != u128 and T != s128) or reader.input.front() != '"' {
        return number_parse(T, reader.number_read(type_words(T))!, &mut reader.input);
    }
    let held := reader.string_read(type_words(T))!;
    // `T.parse` takes a `+` and leading zeros, which JSON has not.
    if number_unexpected(held.bytes()) is .none {
        if let .value(value) := T.parse(held) {
            return .value(value);
        }
    }
    return .error(reader.input.stop_value(f"the digits of a {type_words(T)}", held));
};

pub const JsonReader.float_read := fn(reader: *mut JsonReader, T: type) -> Result(T, Stopped) {
    return number_parse(T, reader.number_read(type_words(T))!, &mut reader.input);
};

pub const JsonReader.string_read := fn(reader: *mut JsonReader, expected: String) -> Result(String, Stopped) {
    if reader.input.front() != '"' {
        return .error(reader.stop_other(expected));
    }
    reader.input.position += 1;
    return reader.input.quoted_read(reader.escapes);
};

pub const JsonReader.character_read := fn(reader: *mut JsonReader) -> Result(char, Stopped) {
    let held := reader.string_read("char, a string of one character")!;
    let .some(character) := held.first() else {
        return .error(reader.input.stop_value("one character", "none"));
    };
    if text.encode(character).count != held.count {
        return .error(reader.input.stop_value("one character", held));
    }
    return .value(character);
};

pub const JsonReader.name_read := fn(reader: *mut JsonReader, expected: String) -> Result(String, Stopped) {
    return reader.string_read(expected);
};

/// `null`, the bare value, or `{"some": value}`.
pub const JsonReader.option_read := fn(reader: *mut JsonReader) -> Result(Presence, Stopped) {
    if reader.input.front() == 'n' {
        reader.input.word_expect("null")!;
        return .value(.none);
    }
    if reader.begins_some() {
        _ = reader.variant_open("")!;
        return .value(.wrapped);
    }
    return .value(.bare);
};

/// Whether an object whose first member is `some` is at the front. Whatever is wrong in it is told where it is read.
const JsonReader.begins_some := fn(reader: *mut JsonReader) -> b8 {
    let input := &mut reader.input;
    if input.front() != '{' {
        return false;
    }
    let start := input.position;
    defer input.position = start;
    input.position += 1;
    while is_whitespace(input.front()) limit none {
        input.position += 1;
    }
    // An escape in the name makes it another spelling, which no writer uses.
    return text.starts_with(input.bytes[input.position..], "\"some\"".bytes());
};

/// A value of any type as the text it stands in the document as. Half a surrogate pair is an error in it, since what
/// is passed on is not repaired.
pub const JsonReader.raw_read := fn(reader: *mut JsonReader) -> Result(String, Stopped) {
    let start := reader.input.position;
    let escapes := reader.escapes;
    reader.escapes = .json;
    defer reader.escapes = escapes;
    reader.skip()!;
    return .value(text.from_utf8(reader.input.bytes[start .. reader.input.position]).or(""));
};

/// Refuses a text that is not one JSON value, or one that nests too deep for the place `input` stands at.
pub const raw_check := fn(held: String, input: *mut Input) -> Result(void, Stopped) {
    let mut reader: JsonReader = .{
        input = .{
            memory = input.scratch(),
            bytes = held.bytes(),
            is_text = true,
            depth = input.depth,
            frames = input.frames,
        },
    };
    if let .error(stopped) := raw_pass(&mut reader) {
        if stopped is .out_of_memory {
            return .error(stopped);
        }
        let failure := input.failure_here("the text of one JSON value", held);
        let is_deep := reader.input.failure is .some(.limit_exceeded(_));
        return .error(input.stop(if is_deep { .limit_exceeded(failure) } else { .value_refused(failure) }));
    }
};

const raw_pass := fn(reader: *mut JsonReader) -> Result(void, Stopped) {
    reader.begin(void)!;
    reader.skip()!;
    reader.end()!;
};

/// Whether an option would take the value for its own `null` or `some`.
pub const raw_begins_option := fn(held: String) -> b8 {
    let mut reader: JsonReader = .{ input = .{ memory = context.temporary, bytes = held.bytes() } };
    while is_whitespace(reader.input.front()) limit none {
        reader.input.position += 1;
    }
    return reader.input.front() == 'n' or reader.begins_some();
};

pub const JsonReader.record_open := fn(reader: *mut JsonReader, expected: String) -> Result(Container, Stopped) {
    if reader.input.front() != '{' {
        return .error(reader.stop_other(expected));
    }
    reader.input.enter()!;
    reader.input.position += 1;
    return .value(.{});
};

pub const JsonReader.list_open := fn(reader: *mut JsonReader, _: b8, expected: String) -> Result(Container, Stopped) {
    if reader.input.front() != '[' {
        return .error(reader.stop_other(expected));
    }
    reader.input.enter()!;
    reader.input.position += 1;
    return .value(.{ close = ']' });
};

/// Takes the comma before a member or an element, or the closing byte after the last.
const JsonReader.part_next := fn(reader: *mut JsonReader, container: *mut Container, close: u8) -> Result(b8, Stopped) {
    let input := &mut reader.input;
    input.space_skip(false)!;
    if input.front() == close {
        input.position += 1;
        input.leave();
        return .value(false);
    }
    if container.count > 0 {
        input.byte_expect(',')!;
        input.space_skip(false)!;
    }
    container.count += 1;
    return .value(true);
};

pub const JsonReader.member_next := fn(reader: *mut JsonReader, container: *mut Container) -> Result(?Found, Stopped) {
    if not reader.part_next(container, '}')! {
        return .value(.none);
    }
    let input := &mut reader.input;
    input.byte_expect('"')!;
    let offset := input.position;
    let name := input.quoted_read(reader.escapes)!;
    input.space_skip(false)!;
    input.byte_expect(':')!;
    input.space_skip(false)!;
    return .value(.some(.{ name, offset }));
};

pub const JsonReader.element_next := fn(reader: *mut JsonReader, container: *mut Container) -> Result(b8, Stopped) {
    return reader.part_next(container, ']');
};

/// A variant without a payload is its name, any other an object of one member.
pub const JsonReader.variant_open := fn(reader: *mut JsonReader, expected: String) -> Result(Variant, Stopped) {
    let offset := reader.input.position;
    if reader.input.front() == '"' {
        return .value(.{ name = reader.string_read(expected)!, offset, has_payload = false });
    }
    let mut container := reader.record_open(expected)!;
    let .some(member) := reader.member_next(&mut container)! else {
        return .error(reader.input.stop_value(expected, "an empty object"));
    };
    return .value(.{ name = member.name, offset = member.offset, has_payload = true });
};

pub const JsonReader.payload_close := fn(reader: *mut JsonReader) -> Result(void, Stopped) {
    reader.input.space_skip(false)!;
    reader.input.byte_expect('}')!;
    reader.input.leave();
};

/// Steps over a value of any type.
pub const JsonReader.skip := fn(reader: *mut JsonReader) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    reader.input.frame_begin()!;
    defer reader.input.frame_end();
    switch reader.input.front() {
        case '{': {
            let mut container := reader.record_open("")!;
            while reader.member_next(&mut container)! is .some(_) limit none {
                reader.skip()!;
            }
        };
        case '[': {
            let mut container := reader.list_open(false, "")!;
            while reader.element_next(&mut container)! limit none {
                reader.skip()!;
            }
        };
        case '"': {
            _ = reader.string_read("")!;
        };
        case 't', 'f': {
            _ = reader.boolean_read()!;
        };
        case 'n': {
            reader.input.word_expect("null")!;
        };
        case _: {
            _ = reader.number_read("a value")!;
        };
    }
};

pub const JsonWriter := struct {
    input: Input;
    out: *mut text.Buffer;
    options: JsonOptions;
    secrets: Secrets = .write;
};

pub const JsonWriter.MAPS_ARE_OBJECTS: b8 = true;

pub const JsonWriter.write := fn(writer: *mut JsonWriter, part: String) -> Result(void, Stopped) {
    writer.out.write(part)!;
};

pub const JsonWriter.redacts := fn(writer: *JsonWriter) -> b8 {
    return writer.secrets == .redact;
};

pub const JsonWriter.redacted_write := fn(writer: *mut JsonWriter) -> Result(void, Stopped) {
    writer.string_write(REDACTED)!;
};

pub const JsonWriter.written_count := fn(writer: *JsonWriter) -> u64 {
    return writer.out.count;
};

/// Whether what was written from `start` on reads as a redacted value does, a `Raw` with spaces around it too.
pub const JsonWriter.looks_redacted := fn(writer: *JsonWriter, start: u64) -> b8 {
    return text.trim(writer.out.view()[start..]) == REDACTED_JSON;
};

pub const JsonWriter.raw_write := fn(writer: *mut JsonWriter, value: String) -> Result(void, Stopped) {
    writer.write(value)!;
};

/// 128 bits go as text, since most peers keep a number in an `f64`.
pub const JsonWriter.integer_write := fn(writer: *mut JsonWriter, value: $N) -> Result(void, Stopped) {
    if N == u128 or N == s128 {
        writer.write("\"")!;
        integer_write(writer.out, value)!;
        writer.write("\"")!;
    } else {
        integer_write(writer.out, value)!;
    }
};

pub const JsonWriter.float_write := fn(writer: *mut JsonWriter, value: $F) -> Result(void, Stopped) {
    if is_nan(value) or is_infinite(value) {
        return .error(writer.input.stop_value("a number JSON has", f"{value}"));
    }
    writer.write(float_spelled(value))!;
};

pub const JsonWriter.string_write := fn(writer: *mut JsonWriter, value: String) -> Result(void, Stopped) {
    quoted_write(writer.out, value, .json)!;
};

pub const JsonWriter.character_write := fn(writer: *mut JsonWriter, value: char) -> Result(void, Stopped) {
    let encoded := text.encode(value);
    writer.string_write(text.from_utf8(encoded.bytes[..encoded.count]).or(""))!;
};

pub const JsonWriter.name_write := fn(writer: *mut JsonWriter, name: String) -> Result(void, Stopped) {
    writer.string_write(name)!;
};

pub const JsonWriter.none_write := fn(writer: *mut JsonWriter) -> Result(void, Stopped) {
    writer.write("null")!;
};

pub const JsonWriter.some_open := fn(writer: *mut JsonWriter, is_shown: b8) -> Result(void, Stopped) {
    if is_shown {
        writer.variant_open("some")!;
    }
};

pub const JsonWriter.some_close := fn(writer: *mut JsonWriter, is_shown: b8) -> Result(void, Stopped) {
    if is_shown {
        writer.variant_close()!;
    }
};

pub const JsonWriter.record_open := fn(writer: *mut JsonWriter) -> Result(Container, Stopped) {
    writer.input.enter()!;
    writer.write("{")!;
    return .value(.{});
};

pub const JsonWriter.list_open := fn(writer: *mut JsonWriter, _: ListStyle) -> Result(Container, Stopped) {
    writer.input.enter()!;
    writer.write("[")!;
    return .value(.{});
};

pub const JsonWriter.element_begin := fn(writer: *mut JsonWriter, container: *mut Container) -> Result(void, Stopped) {
    if container.count > 0 {
        writer.write(",")!;
    }
    container.count += 1;
    writer.line_begin()!;
};

const JsonWriter.line_begin := fn(writer: *mut JsonWriter) -> Result(void, Stopped) {
    if writer.options.pretty {
        writer.write("\n")!;
        let mut left := writer.input.depth * JSON_INDENT;
        while left > 0 limit iterations CALLS_MAX {
            let run := math.min(left, SPACES.count);
            writer.write(SPACES[..run])!;
            left -= run;
        }
    }
};

pub const JsonWriter.member_begin := fn(
    writer: *mut JsonWriter,
    container: *mut Container,
    name: String,
) -> Result(void, Stopped) {
    writer.element_begin(container)!;
    writer.string_write(name)!;
    writer.write(if writer.options.pretty { ": " } else { ":" })!;
};

pub const JsonWriter.close := fn(
    writer: *mut JsonWriter,
    container: *Container,
    bracket: String,
) -> Result(void, Stopped) {
    writer.input.leave();
    if container.count > 0 {
        writer.line_begin()!;
    }
    writer.write(bracket)!;
};

pub const JsonWriter.record_close := fn(writer: *mut JsonWriter, container: *mut Container) -> Result(void, Stopped) {
    writer.close(container, "}")!;
};

pub const JsonWriter.list_close := fn(writer: *mut JsonWriter, container: *mut Container) -> Result(void, Stopped) {
    writer.close(container, "]")!;
};

pub const JsonWriter.variant_open := fn(writer: *mut JsonWriter, name: String) -> Result(void, Stopped) {
    let mut container := writer.record_open()!;
    writer.member_begin(&mut container, name)!;
};

pub const JsonWriter.variant_close := fn(writer: *mut JsonWriter) -> Result(void, Stopped) {
    let container: Container = .{ count = 1 };
    writer.close(&container, "}")!;
};
