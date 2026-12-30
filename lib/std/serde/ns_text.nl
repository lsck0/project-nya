//! Shared by the files of `std/serde`, and nothing of it is a program's to import: `std/serde` names what is.
//!
//! The text form of `.ns`, R-408: a header line and one nya literal.
scope ns_text;

const .{ arena, convert, list, math, text } := scope "std";
const hash := scope "std/hash";

const .{ Input, Stopped, integer_write, CALLS_MAX, REDACTED } := scope "std/serde/input";
const .{ raw_check } := scope "std/serde/json";
const .{ NsOptions, ns_header_read, version_check, NS_MAGIC, NS_VERSION } := scope "std/serde/ns";
const .{ Secrets, document_of, secrecy_of, type_words } := scope "std/serde/type";
const .{
    Container,
    Found,
    ListStyle,
    Presence,
    Variant,
    child_write,
    float_spelled,
    float_wide,
    is_infinite,
    is_nan,
    number_parse,
    quoted_write,
} := scope "std/serde/walk";

const NS_INDENT: u64 = 4;
const NS_COLUMNS: u64 = 120;

/// The longest indentation written in one piece: 64 spaces.
const SPACES := "                                                                ";

pub const NsReader := struct {
    input: Input;
};

pub const NsReader.HAS_EXPRESSIONS: b8 = false;

pub const NsReader.MAPS_ARE_OBJECTS: b8 = false;

pub const NsReader.HAS_COMMENTS: b8 = true;

pub const NsReader.begin := fn(reader: *mut NsReader, T: type) -> Result(void, Stopped) {
    let header := ns_header_read(&mut reader.input)!;
    version_check(&mut reader.input, header, T, NS_MAGIC.count + 2)!;
    reader.input.space_skip(true)!;
};

pub const NsReader.end := fn(reader: *mut NsReader) -> Result(void, Stopped) {
    reader.input.space_skip(true)!;
    if reader.input.position < reader.input.bytes.count {
        return .error(reader.input.stop_syntax("the end", reader.input.front_words()));
    }
};

pub const NsReader.value_offset := fn(reader: *NsReader) -> u64 {
    return reader.input.position;
};

/// The byte that closed the struct just read.
pub const NsReader.end_offset := fn(reader: *NsReader) -> u64 {
    return reader.input.position - 1;
};

pub const NsReader.has := fn(reader: *NsReader, prefix: String) -> b8 {
    return text.starts_with(reader.input.bytes[reader.input.position..], prefix.bytes());
};

/// Whether a value left out stands at the front. No value is spelled so, whatever type belongs there.
pub const NsReader.is_redacted := fn(reader: *NsReader, _: b8) -> b8 {
    return reader.has(REDACTED);
};

pub const NsReader.stop_other := fn(reader: *mut NsReader, expected: String) -> Stopped {
    let input := &mut reader.input;
    let found: ?String = switch input.front() {
        case '.': { .some(if reader.has(".{") { "a literal in braces" } else { "a name" }) };
        case '(': { .some("a tuple") };
        case '"': { .some("a string") };
        case '\'': { .some("a character") };
        case '-', '0' ..= '9': { .some("a number") };
        case 't': { if reader.has("true") { .some("a boolean") } else { .none } };
        case 'f': { if reader.has("false") { .some("a boolean") } else { .none } };
        case _: { .none };
    };
    return if let .some(words) := found {
        input.stop_type(expected, words)
    } else {
        input.stop_syntax(expected, input.front_words())
    };
};

pub const NsReader.boolean_read := fn(reader: *mut NsReader) -> Result(b8, Stopped) {
    let is_true := reader.has("true");
    if not is_true and not reader.has("false") {
        return .error(reader.stop_other("b8"));
    }
    reader.input.word_expect(if is_true { "true" } else { "false" })!;
    return .value(is_true);
};

const NsReader.is_at_number := fn(reader: *NsReader) -> b8 {
    let rest := reader.input.bytes[reader.input.position..];
    return rest.count > 0 and (text.is_digit(rest[0]) or (rest[0] == '-' and rest.count > 1 and text.is_digit(
        rest[1],
    )));
};

pub const NsReader.integer_read := fn(reader: *mut NsReader, T: type) -> Result(T, Stopped) {
    if not reader.is_at_number() {
        return .error(reader.stop_other(type_words(T)));
    }
    return number_parse(T, reader.input.number_read()!, &mut reader.input);
};

/// Decimal digits, or `f32.nan`, `f32.infinity` and `-f32.infinity` in the field's own type.
pub const NsReader.float_read := fn(reader: *mut NsReader, T: type) -> Result(T, Stopped) {
    if reader.is_at_number() {
        return number_parse(T, reader.input.number_read()!, &mut reader.input);
    }
    let start := reader.input.position;
    let is_negative := reader.input.front() == '-';
    if is_negative {
        reader.input.position += 1;
    }
    if reader.input.word_read() == type_words(T) and reader.input.front() == '.' {
        reader.input.position += 1;
        let name := reader.input.word_read();
        if name == "infinity" {
            return .value(if is_negative { infinity_negative(T) } else { T.infinity });
        }
        if name == "nan" and not is_negative {
            return .value(T.nan);
        }
    }
    reader.input.position = start;
    return .error(reader.stop_other(type_words(T)));
};

const infinity_negative := fn(T: type) -> T {
    if T == f16 {
        return convert.exact(f16, -f32.infinity);
    } else {
        return -T.infinity;
    }
};

pub const NsReader.string_read := fn(reader: *mut NsReader, expected: String) -> Result(String, Stopped) {
    if reader.input.front() != '"' {
        return .error(reader.stop_other(expected));
    }
    reader.input.position += 1;
    return reader.input.quoted_read(.nya);
};

pub const NsReader.character_read := fn(reader: *mut NsReader) -> Result(char, Stopped) {
    if reader.input.front() != '\'' {
        return .error(reader.stop_other("char"));
    }
    return reader.input.character_literal_read();
};

pub const NsReader.name_read := fn(reader: *mut NsReader, expected: String) -> Result(String, Stopped) {
    if reader.input.front() != '.' or reader.has(".{") {
        return .error(reader.stop_other(expected));
    }
    reader.input.position += 1;
    let name := reader.input.word_read();
    if name.count == 0 {
        return .error(reader.input.stop_syntax("a name", reader.input.front_words()));
    }
    return .value(name);
};

pub const NsReader.raw_read := fn(reader: *mut NsReader) -> Result(String, Stopped) {
    let held := reader.string_read("a String of JSON")!;
    raw_check(held, &mut reader.input)!;
    return .value(held);
};

pub const NsReader.option_read := fn(reader: *mut NsReader) -> Result(Presence, Stopped) {
    let start := reader.input.position;
    if reader.input.front() == '.' and not reader.has(".{") {
        let found := reader.variant_open("")!;
        if found.name == "none" and not found.has_payload {
            return .value(.none);
        }
        if found.name == "some" and found.has_payload {
            return .value(.wrapped);
        }
        if found.has_payload {
            reader.input.leave();
        }
        reader.input.position = start;
    }
    return .value(.bare);
};

pub const NsReader.record_open := fn(reader: *mut NsReader, expected: String) -> Result(Container, Stopped) {
    return reader.list_open(false, expected);
};

pub const NsReader.list_open := fn(
    reader: *mut NsReader,
    is_tuple: b8,
    expected: String,
) -> Result(Container, Stopped) {
    if not reader.has(if is_tuple { "(" } else { ".{" }) {
        return .error(reader.stop_other(expected));
    }
    reader.input.enter()!;
    reader.input.position += if is_tuple { 1 } else { 2 };
    return .value(.{ close = if is_tuple { ')' } else { '}' } });
};

/// Takes the comma before a part, or the closing byte with the comma that may stand before it.
pub const NsReader.element_next := fn(reader: *mut NsReader, container: *mut Container) -> Result(b8, Stopped) {
    let input := &mut reader.input;
    input.space_skip(true)!;
    let mut has_comma := container.count == 0;
    if not has_comma and input.front() == ',' {
        has_comma = true;
        input.position += 1;
        input.space_skip(true)!;
    }
    if input.front() == container.close {
        input.position += 1;
        input.leave();
        return .value(false);
    }
    if not has_comma {
        return .error(input.stop_syntax(f"`,` or `{char.from(container.close).or('?')}`", input.front_words()));
    }
    container.count += 1;
    return .value(true);
};

pub const NsReader.member_next := fn(reader: *mut NsReader, container: *mut Container) -> Result(?Found, Stopped) {
    if not reader.element_next(container)! {
        return .value(.none);
    }
    let input := &mut reader.input;
    let offset := input.position;
    let name := input.word_read();
    if name.count == 0 or text.is_digit(name.bytes()[0]) {
        input.position = offset;
        return .error(input.stop_syntax("a field's name", input.front_words()));
    }
    input.space_skip(true)!;
    input.byte_expect('=')!;
    input.space_skip(true)!;
    return .value(.some(.{ name, offset }));
};

pub const NsReader.variant_open := fn(reader: *mut NsReader, expected: String) -> Result(Variant, Stopped) {
    let offset := reader.input.position + 1;
    let name := reader.name_read(expected)!;
    let has_payload := reader.input.front() == '(';
    if has_payload {
        reader.input.enter()!;
        reader.input.position += 1;
        reader.input.space_skip(true)!;
    }
    return .value(.{ name, offset, has_payload });
};

pub const NsReader.payload_close := fn(reader: *mut NsReader) -> Result(void, Stopped) {
    reader.input.space_skip(true)!;
    reader.input.byte_expect(')')!;
    reader.input.leave();
};

/// Steps over a literal of any type: a field in `removed`, or under `check` one that failed.
pub const NsReader.skip := fn(reader: *mut NsReader) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    let input := &mut reader.input;
    input.frame_begin()!;
    defer input.frame_end();
    if reader.has(".{") or input.front() == '(' {
        let mut container := reader.list_open(input.front() == '(', "")!;
        while reader.element_next(&mut container)! limit none {
            // A field's `name =` stands before its value, and the words of a value start none with `=` behind them.
            let start := input.position;
            _ = input.word_read();
            input.space_skip(true)!;
            if input.front() == '=' {
                input.position += 1;
                input.space_skip(true)!;
            } else {
                input.position = start;
            }
            reader.skip()!;
        }
    } else if input.front() == '.' {
        if reader.variant_open("")!.has_payload {
            reader.skip()!;
            reader.payload_close()!;
        }
    } else if input.front() == '"' {
        _ = reader.string_read("")!;
    } else if input.front() == '\'' {
        _ = reader.character_read()!;
    } else if reader.is_redacted(false) {
        input.position += REDACTED.count;
    } else if reader.is_at_number() {
        _ = input.number_read()!;
    } else if reader.has("true") or reader.has("false") {
        _ = reader.boolean_read()!;
    } else {
        // What is left is `f32.nan` and its like.
        if input.front() == '-' {
            input.position += 1;
        }
        let word := input.word_read();
        if word != "f16" and word != "f32" and word != "f64" {
            input.position -= word.count;
            return .error(input.stop_syntax("a value", input.front_words()));
        }
        input.byte_expect('.')!;
        _ = input.word_read();
    }
};

/// A place in the text of an `.ns` value where a line may break. Every part and every open and close of a value is one,
/// so the record stays small: 40 bytes, the fields that need no room of their own packed behind those that do.
const Layout := struct {
    /// The bytes of the text before it, and the columns with all on one line.
    at: u64;
    width: u64;
    /// Of an `open`: the index of its `close`, which the group around it needs to know to lay out.
    end: u32 = 0;
    /// The `open` of its group.
    group: u32;
    /// Of an `open`: the group around it.
    above: ?u32 = .none;
    kind: enum {
        open;
        part;
        close;
    };
    /// Of a `part`.
    is_first: b8 = false;
    /// On one line, a space stands inside its braces.
    has_space: b8 = false;
    /// One line per part, however short.
    is_tall: b8 = false;
    is_broken: b8 = false;
};

/// Keeps the text without the breaks, and where they may stand, so that a group knows its width before it is laid out.
pub const NsWriter := struct {
    input: Input;
    body: text.Buffer;
    layouts: list.DynamicArray(Layout);
    width: u64 = 0;
    group: ?u32 = .none;
    /// How many `layouts` may be, for a value of a stranger's type, whose parts need hold no text.
    layouts_max: u64 = u64.maximum;
    is_full: b8 = false;
    /// What is written to be compared or sorted by holds the value itself.
    secrets: Secrets = .write;
};

pub const NsWriter.MAPS_ARE_OBJECTS: b8 = false;

pub const NsWriter.create := fn(memory: *mut arena.Arena) -> NsWriter {
    // The body and the layouts grow side by side, so each takes an arena of its own, and each is then the last thing
    // pushed into it and grows where it stands.
    return .{
        input = .{ memory },
        body = text.Buffer.create(memory),
        layouts = list.DynamicArray(Layout).create(arena.scratch(memory)),
    };
};

const columns := fn(part: String) -> u64 {
    let mut count: u64 = 0;
    for byte in part.bytes() {
        if (*byte & 0xC0) != 0x80 {
            count += 1;
        }
    }
    return count;
};

pub const NsWriter.write := fn(writer: *mut NsWriter, part: String) -> Result(void, Stopped) {
    writer.body.write(part)!;
    writer.width += columns(part);
};

pub const NsWriter.redacts := fn(writer: *NsWriter) -> b8 {
    return writer.secrets == .redact;
};

/// Without quotes, so that no value is written the same.
pub const NsWriter.redacted_write := fn(writer: *mut NsWriter) -> Result(void, Stopped) {
    writer.write(REDACTED)!;
};

pub const NsWriter.written_count := fn(writer: *NsWriter) -> u64 {
    return writer.body.count;
};

pub const NsWriter.looks_redacted := fn(_: *NsWriter, _: u64) -> b8 {
    return false;
};

pub const NsWriter.raw_write := fn(writer: *mut NsWriter, value: String) -> Result(void, Stopped) {
    writer.string_write(value)!;
};

pub const NsWriter.integer_write := fn(writer: *mut NsWriter, value: $N) -> Result(void, Stopped) {
    let start := writer.body.count;
    integer_write(&mut writer.body, value)!;
    // Digits and a sign are one column each.
    writer.width += writer.body.count - start;
};

pub const NsWriter.float_write := fn(writer: *mut NsWriter, value: $F) -> Result(void, Stopped) {
    if is_nan(value) {
        writer.write(f"{type_words(F)}.nan")!;
    } else if is_infinite(value) {
        let sign := if float_wide(value) < 0.0 { "-" } else { "" };
        writer.write(f"{sign}{type_words(F)}.infinity")!;
    } else {
        writer.write(float_spelled(value))!;
    }
};

pub const NsWriter.string_write := fn(writer: *mut NsWriter, value: String) -> Result(void, Stopped) {
    let start := writer.body.count;
    quoted_write(&mut writer.body, value, .nya)!;
    writer.width += columns(writer.body.view()[start..]);
};

pub const NsWriter.character_write := fn(writer: *mut NsWriter, value: char) -> Result(void, Stopped) {
    let number := value.value();
    writer.write("'")!;
    switch value {
        case '\'': {
            writer.write("\\'")!;
        };
        case '\\': {
            writer.write("\\\\")!;
        };
        case '\n': {
            writer.write("\\n")!;
        };
        case '\t': {
            writer.write("\\t")!;
        };
        case '\0': {
            writer.write("\\0")!;
        };
        case _: {
            if number < 0x20 {
                writer.write(f"\\u{{{number:x}}")!;
            } else {
                writer.body.write(value)!;
                writer.width += 1;
            }
        };
    }
    writer.write("'")!;
};

pub const NsWriter.name_write := fn(writer: *mut NsWriter, name: String) -> Result(void, Stopped) {
    writer.write(".")!;
    writer.write(name)!;
};

pub const NsWriter.none_write := fn(writer: *mut NsWriter) -> Result(void, Stopped) {
    writer.write(".none")!;
};

pub const NsWriter.some_open := fn(writer: *mut NsWriter, is_shown: b8) -> Result(void, Stopped) {
    if is_shown {
        writer.variant_open("some")!;
    }
};

pub const NsWriter.some_close := fn(writer: *mut NsWriter, is_shown: b8) -> Result(void, Stopped) {
    if is_shown {
        writer.variant_close()!;
    }
};

const NsWriter.layout_push := fn(writer: *mut NsWriter, layout: Layout) -> Result(void, Stopped) {
    if writer.layouts.items.count >= writer.layouts_max {
        writer.is_full = true;
        let failure := writer.input.failure_here(
            f"at most {writer.layouts_max} places for a line to break",
            "one more",
        );
        return .error(writer.input.stop(.limit_exceeded(failure)));
    }
    _ = writer.layouts.push(layout)!;
};

pub const NsWriter.record_open := fn(writer: *mut NsWriter) -> Result(Container, Stopped) {
    return writer.list_open(.inline);
};

pub const NsWriter.list_open := fn(writer: *mut NsWriter, style: ListStyle) -> Result(Container, Stopped) {
    writer.input.enter()!;
    let is_root := writer.body.count == 0;
    let group: u32 = convert.exact(u32, writer.layouts.items.count);
    writer.write(if style == .tuple { "(" } else { ".{" })!;
    let opened: Layout = .{
        kind = .open,
        at = writer.body.count,
        width = writer.width,
        group,
        above = writer.group,
        has_space = style != .tuple,
        is_tall = is_root or style == .tall,
    };
    writer.layout_push(opened)!;
    writer.group = .some(group);
    return .value(.{ group });
};

pub const NsWriter.element_begin := fn(writer: *mut NsWriter, container: *mut Container) -> Result(void, Stopped) {
    let is_first := container.count == 0;
    let group := container.group;
    let part: Layout = .{ kind = .part, at = writer.body.count, width = writer.width, group, is_first };
    writer.layout_push(part)!;
    let has_space := writer.layouts.items[group].has_space;
    writer.width += if not is_first { 2 } else if has_space { 1 } else { 0 };
    container.count += 1;
};

pub const NsWriter.member_begin := fn(
    writer: *mut NsWriter,
    container: *mut Container,
    name: String,
) -> Result(void, Stopped) {
    writer.element_begin(container)!;
    writer.write(name)!;
    writer.write(" = ")!;
};

pub const NsWriter.list_close := fn(writer: *mut NsWriter, container: *mut Container) -> Result(void, Stopped) {
    writer.input.leave();
    let group := container.group;
    let end := convert.exact(u32, writer.layouts.items.count);
    writer.layout_push(.{ kind = .close, at = writer.body.count, width = writer.width, group })!;
    let opened := &mut writer.layouts.items[group];
    opened.end = end;
    if container.count == 0 {
        opened.is_tall = false;
    } else if opened.has_space {
        writer.width += 1;
    }
    writer.group = opened.above;
    if opened.is_tall and let .some(above) := opened.above {
        writer.layouts.items[above].is_tall = true;
    }
    writer.write(if opened.has_space { "}" } else { ")" })!;
};

pub const NsWriter.record_close := fn(writer: *mut NsWriter, container: *mut Container) -> Result(void, Stopped) {
    writer.list_close(container)!;
};

pub const NsWriter.variant_open := fn(writer: *mut NsWriter, name: String) -> Result(void, Stopped) {
    writer.input.enter()!;
    writer.write(".")!;
    writer.write(name)!;
    writer.write("(")!;
};

pub const NsWriter.variant_close := fn(writer: *mut NsWriter) -> Result(void, Stopped) {
    writer.input.leave();
    writer.write(")")!;
};

/// Writes the text out as `nya format` leaves it, or, for a message, all on one line.
pub const NsWriter.lay_out := fn(
    writer: *mut NsWriter,
    out: *mut text.Buffer,
    can_break: b8,
) -> Result(void, arena.OutOfMemory) {
    let layouts := writer.layouts.items;
    let body := writer.body.view();
    let mut written: u64 = 0;
    let mut column: u64 = 0;
    let mut indent: u64 = 0;
    for index in 0 .. layouts.count {
        let layout := layouts[index];
        let part := body[written .. layout.at];
        out.write(part)!;
        written = layout.at;
        column += columns(part);
        let group := &mut layouts[layout.group];
        if layout.kind == .open {
            // What follows the group up to the next break stands on its line too.
            let end := if layout.end + 1 < layouts.count { layouts[layout.end + 1].width } else { writer.width };
            let width := column + (end - layout.width) + (if layout.above is .some(_) { 1 } else { 0 });
            let is_free := if let .some(above) := layout.above { layouts[above].is_broken } else { can_break };
            let has_parts := layout.end > index + 1;
            group.is_broken = is_free and has_parts and (layout.is_tall or width > NS_COLUMNS);
            indent += if group.is_broken { NS_INDENT } else { 0 };
        } else if group.is_broken {
            let is_close := layout.kind == .close;
            indent -= if is_close { NS_INDENT } else { 0 };
            out.write(if layout.is_first { "\n" } else { ",\n" })!;
            let mut left := indent;
            while left > 0 limit iterations NS_COLUMNS {
                let run := math.min(left, SPACES.count);
                out.write(SPACES[..run])!;
                left -= run;
            }
            column = indent;
        } else {
            let is_edge := layout.is_first or layout.kind == .close;
            let has_parts := group.end > layout.group + 1;
            let gap := if not is_edge { ", " } else if has_parts and group.has_space { " " } else { "" };
            out.write(gap)!;
            column += gap.count;
        }
    }
    out.write(body[written..])!;
};

pub const ns_text_write := fn(
    out: *mut text.Buffer,
    writer: *mut NsWriter,
    value: *$T,
    options: NsOptions,
    secrets: Secrets,
) -> Result(void, Stopped) {
    // The text stands once before it reaches `out`, in the writer's body, and is laid out into `out` behind its header,
    // whose checksum is filled in once the rest is there. Neither may outgrow what `out` takes in the end.
    writer.secrets = secrets;
    writer.body = text.Buffer.create_capped(context.temporary, out.bytes_left());
    let start := out.view().count;
    let checksum := if options.checksum { CHECKSUM_PLACEHOLDER } else { "0" };
    let header := f"{NS_MAGIC}{NS_VERSION} {document_of(T).version} {checksum}\n";
    out.write(header)!;
    let content_at := out.view().count;
    if let .error(stopped) := content_write(out, writer, value) {
        refusal_pass(out, &writer.body);
        out.truncate(start);
        return .error(stopped);
    }
    if options.checksum {
        let digits := f"{hash.xxh3(out.view().bytes()[content_at..]):0>16x}";
        out.overwrite(content_at - 1 - CHECKSUM_PLACEHOLDER.count, digits.bytes());
    }
};

/// The sixteen digits of a checksum, before it is known.
const CHECKSUM_PLACEHOLDER: String = "0000000000000000";

const content_write := fn(content: *mut text.Buffer, writer: *mut NsWriter, value: *$T) -> Result(void, Stopped) {
    child_write(writer, value, .none, secrecy_of(T))!;
    writer.lay_out(content, true)!;
    content.write("\n")!;
};

/// Has `out` refuse what `gathered` refused, so that whoever capped `out` learns of it there.
const refusal_pass := fn(out: *mut text.Buffer, gathered: *text.Buffer) {
    if let .some(bytes) := gathered.refused_bytes() {
        _ = out.reserve(bytes);
    }
};
