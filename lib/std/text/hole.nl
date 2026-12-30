//! The holes of a prefixed literal, R-195, and `f"{count:>4} of {{total}"`, R-281, built from them: `{code}` is a hole
//! and `{{` a brace.
scope hole;

const debug_form := scope "std/text/value";
const error := scope "std/error";
const io := scope "std/io";
const meta := scope "std/meta";
const number := scope "std/text/number";
const text := scope "std/text";

/// One `{...}`: the code between its braces, and the byte of the literal its opening brace stands at.
pub const Hole := struct {
    offset: u64;
    text: String;
};

/// The first byte after the closing brace.
pub const Hole.end := fn(hole: *Hole) -> u64 {
    return hole.offset + hole.text.count + "{}".count;
};

/// The walk of `holes`.
@opaque
pub const Holes := struct {
    source: String;
    position: u64 = 0;
};

pub const Holes.Item := Hole;

/// Every hole of `source` in order. A `{` that nothing closes is a compile error at its byte.
pub const holes := fn(source: String) -> Holes {
    return .{ source };
};

pub const Holes.walk := fn(found: Holes) -> Holes {
    return found;
};

pub const Holes.next := fn(found: *mut Holes) -> ?Hole {
    let bytes := found.source.bytes();
    let mut at := found.position;
    while at < bytes.count limit none {
        if bytes[at] == '\\' {
            // The brace of a `\u{...}` opens no hole.
            at += if at + 2 < bytes.count and bytes[at + 1] == 'u' and bytes[at + 2] == '{' { 3 } else { 2 };
        } else if bytes[at] != '{' {
            at += 1;
        } else if at + 1 < bytes.count and bytes[at + 1] == '{' {
            at += 2;
        } else {
            let .some(end) := code_end(bytes, at + 1, '}') else {
                meta.fail_at(found.source, at, "a hole without its `}`, or a brace to write `{{`");
            };
            found.position = end + 1;
            return .some(.{ offset = at, text = found.source[at + 1 .. end] });
        }
    }
    found.position = bytes.count;
    return .none;
};

/// The first `wanted` from `start` on that stands outside every bracket, text and character of the code.
pub const code_end := fn(bytes: Slice(*u8), start: u64, wanted: u8) -> ?u64 {
    let mut depth: u64 = 0;
    let mut at := start;
    while at < bytes.count limit none {
        let byte := bytes[at];
        if depth == 0 and byte == wanted {
            return at;
        }
        if byte == '"' or byte == '\'' {
            at = quoted_end(bytes, at)?;
        } else if byte == '(' or byte == '[' or byte == '{' {
            depth += 1;
        } else if byte == ')' or byte == ']' or byte == '}' {
            if depth == 0 {
                return .none;
            }
            depth -= 1;
        }
        at += 1;
    }
    return .none;
};

/// The quote that ends the text or character starting at `start`.
const quoted_end := fn(bytes: Slice(*u8), start: u64) -> ?u64 {
    let mut at := start + 1;
    while at < bytes.count limit none {
        if bytes[at] == bytes[start] {
            return at;
        }
        at += if bytes[at] == '\\' { 2 } else { 1 };
    }
    return .none;
};

/// A hole's code and its options, R-209.
pub const Parts := struct {
    code: String;
    options: text.Options = .{};
    /// The code of a width that is a hole itself, `{x:0>{width}}`, and its byte in the literal.
    width: ?Hole = .none;
    precision_at: ?u64 = .none;
    form_at: ?u64 = .none;
};

/// Splits `code:[[fill]align][width][.precision][type]`. What is no option is a compile error at its byte.
pub const parts := fn(source: String, hole: Hole) -> Parts {
    let start := hole.offset + 1;
    let bytes := source.bytes()[0 .. hole.end() - 1];
    let .some(colon) := code_end(bytes, start, ':') else {
        return .{ code = hole.text };
    };
    let mut split := Parts.{ code = source[start .. colon] };
    let mut at := colon + 1;
    if at == bytes.count {
        meta.fail_at(source, colon, "`:` opens a hole's options, and none follow");
    }

    // A fill may be an alignment's own sign, `{x:<<4}`, so the second character is asked first.
    let fill := source[at .. bytes.count].first().or(' ');
    let after_fill := at + text.encode(fill).count;
    if after_fill < bytes.count and let .some(alignment) := alignment_of(bytes[after_fill]) {
        split.options.fill = fill;
        split.options.alignment = .some(alignment);
        at = after_fill + 1;
    } else if let .some(alignment) := alignment_of(bytes[at]) {
        split.options.alignment = .some(alignment);
        at += 1;
    }

    if at < bytes.count and bytes[at] == '{' {
        let .some(end) := code_end(bytes, at + 1, '}') else {
            meta.fail_at(source, at, "a width's hole without its `}`");
        };
        split.width = .some(.{ offset = at, text = source[at + 1 .. end] });
        at = end + 1;
    } else {
        let width := digits_read(source, bytes, at);
        split.options.width = width.value.or(0);
        at = width.end;
    }
    if at < bytes.count and bytes[at] == '.' {
        split.precision_at = .some(at);
        let precision := digits_read(source, bytes, at + 1);
        if precision.value is .none {
            meta.fail_at(source, at, "digits follow the `.` of a precision");
        }
        split.options.precision = precision.value;
        at = precision.end;
    }
    if at < bytes.count and (bytes[at] == 'x' or bytes[at] == '?') {
        split.form_at = .some(at);
        split.options.form = if bytes[at] == 'x' { .hexadecimal } else { .debug };
        at += 1;
    }
    if at < bytes.count {
        meta.fail_at(source, at, "not a hole's option, which are `[[fill]align][width][.precision][type]`");
    }
    return split;
};

const alignment_of := fn(byte: u8) -> ?text.Alignment {
    return switch byte {
        case '<': { .some(.left) };
        case '>': { .some(.right) };
        case '^': { .some(.center) };
        case _: { .none };
    };
};

const WIDTH_MAX: u64 = 1_000_000;

/// A number of a hole's options, `.none` where no digit stands, and the byte after it.
const Digits := struct {
    value: ?u64;
    end: u64;
};

/// The number at `start`.
const digits_read := fn(source: String, bytes: Slice(*u8), start: u64) -> Digits {
    let mut value: u64 = 0;
    let mut at := start;
    while at < bytes.count and text.is_digit(bytes[at]) limit none {
        value = value * 10 + (bytes[at] - '0');
        if value > WIDTH_MAX {
            meta.fail_at(source, start, "a width or precision past 1000000");
        }
        at += 1;
    }
    return .{ value = if at == start { .none } else { .some(value) }, end = at };
};

// Writing a literal

/// The prelude's `f`, whose `String` stands in `context.temporary`, R-281.
pub const text_literal := fn(source_literal: meta.Literal) -> meta.Code {
    let written := parts_write(source_literal, quote { writer });
    return quote {
        let mut writer := io.Writer.into(context.temporary);
        text_of(&writer, $written)
    };
};

const text_of := fn(writer: *io.Writer, outcome: Result(void, error.Error)) -> String {
    if let .error(failure) := outcome {
        if failure.name == "out_of_memory" {
            meta.trap(.out_of_memory, "no memory is left for an f-string");
        }
        meta.trap(.assert, "a value's `format` failed in an f-string");
    }
    return writer.written();
};

/// Writes a text to `out`, and an `f"..."` part by part without building it, R-209. Its value is a
/// `Result(void, error.Error)`: the first part that fails is the last one written, and holes behind it do not run.
pub const message_write := fn(out: *mut io.Writer, $message: meta.Code) -> meta.Code {
    let .some(source_literal) := message.prefixed("f") else {
        return quote { $out.write($message) };
    };
    return parts_write(source_literal, quote { $out });
};

/// One write after the other to `out`, the code of a writer.
const parts_write := fn(source_literal: meta.Literal, out: meta.Code) -> meta.Code {
    let source := source_literal.text;
    let mut writes := meta.Code.empty(.statements);
    let mut start: u64 = 0;
    for hole in holes(source) {
        text_append(&mut writes, out, source, start, hole.offset);
        write_append(&mut writes, hole_write(source_literal, hole, out));
        start = hole.end();
    }
    text_append(&mut writes, out, source, start, source.count);
    return quote {
        let mut outcome: Result(void, error.Error) = .value(.{});
        $writes;
        outcome
    };
};

const write_append := fn(writes: *mut meta.Code, write: meta.Code) {
    writes.append(
        quote {
            if outcome is .value(_) {
                outcome = $write;
            }
        },
    );
};

const text_append := fn(writes: *mut meta.Code, out: meta.Code, source: String, start: u64, end: u64) {
    if start == end {
        return;
    }
    let part := unescaped(source, start, end);
    write_append(writes, quote { $out.write($part) });
};

const hole_write := fn(source_literal: meta.Literal, hole: Hole, out: meta.Code) -> meta.Code {
    let split := parts(source_literal.text, hole);
    let start := hole.offset + 1;
    let expression := meta.parse_expression(source_literal, start, start + split.code.count);
    options_check(source_literal.text, hole, &split, expression.type);
    let stated := split.options;
    let .some(width) := split.width else {
        return quote { value_write($out, $expression, $stated) };
    };
    let width_expression := meta.parse_expression(source_literal, width.offset + 1, width.end() - 1);
    return quote {
        let mut options := $stated;
        options.width = $width_expression;
        value_write($out, $expression, options)
    };
};

/// An option that does not fit the value's type is an error at its byte, R-209. A type with parts reads them itself.
const options_check := fn(source: String, hole: Hole, split: *Parts, T: type) {
    if meta.kind(T) is .distinct {
        return options_check(source, hole, split, meta.part_types(T)[0]);
    }
    let is_integer := meta.kind(T) is .integer;
    let is_float := meta.kind(T) is .float;
    let is_text := T == b8 or T == b1 or T == char or T == String;
    if split.options.form == .hexadecimal and (is_float or is_text) {
        meta.fail_at(source, split.form_at.or(hole.offset), "`x` writes integers");
    }
    if split.precision_at is .some(_) and (is_integer or is_text or split.options.form == .debug) {
        meta.fail_at(source, split.precision_at.or(hole.offset), "a precision is a float's");
    }
};

/// What a hole becomes. The value is read through a pointer, so a pointer to a value prints the value.
pub const value_write := fn(out: *mut io.Writer, value: $T, options: text.Options) -> Result(void, error.Error)
requires T: Formattable
{
    if options.form == .debug {
        // The closure takes where the value stands, not a second copy of it.
        let place := &value;
        return number.padded_write(out, options, fn[place](into) debug_form.debug_write(into, place));
    }
    return value.format(out, options);
};

/// A `#secret` type that attaches no `format` of its own.
pub const value_write := fn(out: *mut io.Writer, _: $T, options: text.Options) -> Result(void, error.Error)
requires not T: Formattable
{
    return number.text_write(out, debug_form.REDACTED, options);
};

/// The text between two holes as it prints: `{{` is a brace, and the escapes are those of a `"..."`, R-106.
pub const unescaped := fn(source: String, start: u64, end: u64) -> String {
    let bytes := source.bytes();
    let mut printed := io.Writer.into(meta.arena());
    let mut at := start;
    while at < end limit none {
        if bytes[at] == '{' {
            // `holes` took every other brace that opens.
            append(&mut printed, "{");
            at += 2;
        } else if bytes[at] == '\\' {
            at = escape_append(&mut printed, source, at, end);
        } else {
            let first := at;
            while at < end and bytes[at] != '{' and bytes[at] != '\\' limit none {
                at += 1;
            }
            append(&mut printed, source[first .. at]);
        }
    }
    return printed.written();
};

/// The byte of `source` that wrote the byte `offset` of `unescaped(source, start, ...)`, to say where a mistake stands.
pub const escaped_offset := fn(source: String, start: u64, offset: u64) -> u64 {
    let bytes := source.bytes();
    let mut at := start;
    let mut left := offset;
    while left > 0 and at < bytes.count limit none {
        if bytes[at] == '\\' {
            let mut printed := io.Writer.into(meta.arena());
            let next := escape_append(&mut printed, source, at, bytes.count);
            let count := printed.written().count;
            if count > left {
                return at;
            }
            left -= count;
            at = next;
        } else {
            at += if bytes[at] == '{' { 2 } else { 1 };
            left -= 1;
        }
    }
    return at;
};

const append := fn(printed: *mut io.Writer, part: String) {
    if printed.write(part) is .error(_) {
        meta.trap(.out_of_memory, "the compiler's memory is full");
    }
};

/// Writes the character of the escape at `start` and returns the byte after it.
const escape_append := fn(printed: *mut io.Writer, source: String, start: u64, end: u64) -> u64 {
    let bytes := source.bytes();
    if start + 1 >= end {
        meta.fail_at(source, start, "an escape without its character");
    }
    let plain := switch bytes[start + 1] {
        case 'n': { "\n" };
        case 't': { "\t" };
        case '0': { "\0" };
        case '\\': { "\\" };
        case '"': { "\"" };
        case '\'': { "'" };
        case 'u': { "" };
        case _: { meta.fail_at(source, start, "no escape: they are `\\n \\t \\0 \\\\ \\\" \\' \\u{...}`") };
    };
    if plain.count > 0 {
        append(printed, plain);
        return start + 2;
    }
    let digits_start := start + "\\u{".count;
    let mut at := digits_start;
    let mut scalar: u32 = 0;
    while at < end and at < digits_start + 6 limit none {
        let .some(digit) := text.hex_digit_value(bytes[at]) else {
            break;
        };
        scalar = scalar * 16 + digit;
        at += 1;
    }
    let is_whole := digits_start < end and bytes[digits_start - 1] == '{' and at > digits_start and at < end and
        bytes[at] == '}';
    let .some(character) := char.from(scalar) else {
        meta.fail_at(source, start, "no character has this number");
    };
    if not is_whole {
        meta.fail_at(source, start, "a character by its number is `\\u{1F400}`, one to six hexadecimal digits");
    }
    if printed.write(character) is .error(_) {
        meta.trap(.out_of_memory, "the compiler's memory is full");
    }
    return at + 1;
};
