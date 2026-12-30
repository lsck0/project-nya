//! `multipart/form-data`, RFC 7578, what a browser sends for a form with a file in it. The parts are views into the
//! body, which the parser of the request bounded, so reading them costs no memory.
scope multipart;

const headers := scope "std/http/headers";
const math := scope "std/math";
const message := scope "std/http/message";
const text := scope "std/text";
const .{ secret } := scope "std/text";

pub const PARTS_MAX: u64 = 64;
/// The bytes of one part's headers together.
pub const PART_HEAD_BYTES_MAX: u64 = 1024;
/// RFC 2046's own limit.
pub const BOUNDARY_BYTES_MAX: u64 = 70;

pub const MultipartError := union {
    not_multipart;
    /// None, two, one past `BOUNDARY_BYTES_MAX` or one of other characters.
    boundary_malformed;
    /// Where in the body it broke, and what had to stand there.
    malformed: text.Unexpected;
    /// Past `PARTS_MAX`.
    too_many_parts;
};

pub const Part := struct {
    name: String;
    /// As the client wrote it: a label to show, never a path to open.
    file_name: ?String = .none;
    media_type: ?message.MediaType = .none;
    #secret
    body: Slice(*u8) = .{};
};

/// The parts of a body in order: `while let .some(part) := parts.next()! limit iterations multipart.PARTS_MAX { }`.
@opaque
pub const Multipart := struct {
    #secret
    body: Slice(*u8);
    boundary: String;
    position: u64 = 0;
    parts: u64 = 0;
    stage: enum { opening; parts; done; } = .opening;
};

const is_boundary_byte := fn(byte: u8) -> b8 {
    return switch byte {
        case '\'', '(', ')', '+', '_', ',', '-', '.', '/', ':', '=', '?', ' ': { true };
        case _: { text.is_letter_or_digit(byte) };
    };
};

/// `content_type` is the request's header. The body stays the caller's.
pub const Multipart.create := fn(content_type: String, body: Slice(*u8)) -> Result(Multipart, MultipartError) {
    if message.MediaType.of_header(content_type) != .multipart {
        return .error(.not_multipart);
    }
    let mut parameters := Parameters.{ source = content_type };
    parameters.value_skip();
    let mut boundary: ?String = .none;
    loop limit iterations content_type.count + 1 {
        let .value(next) := parameters.next() else {
            return .error(.boundary_malformed);
        };
        let .some(parameter) := next else {
            break;
        };
        if text.equal_ignore_ascii_case(parameter.name, "boundary") {
            if boundary is .some {
                return .error(.boundary_malformed);
            }
            boundary = .some(parameter.value);
        }
    }
    let .some(chosen) := boundary else {
        return .error(.boundary_malformed);
    };
    let bytes := chosen.bytes();
    if bytes.count == 0 or bytes.count > BOUNDARY_BYTES_MAX or bytes[bytes.count - 1] == ' ' {
        return .error(.boundary_malformed);
    }
    for byte in bytes {
        if not is_boundary_byte(*byte) {
            return .error(.boundary_malformed);
        }
    }
    return Multipart.{ body, boundary = chosen };
};

/// What follows a delimiter.
const Delimiter := struct {
    /// Where the line that holds it starts, its line break before it counted in.
    start: u64;
    /// Past its line.
    end: u64;
    is_last: b8;
};

/// The next delimiter at or after `from`, which stands alone on its line, so a body that only mentions the boundary is
/// not cut there.
const Multipart.delimiter_find := fn(parts: *Multipart, from: u64) -> ?Delimiter {
    let body := parts.body;
    let boundary := parts.boundary.bytes();
    let mut at := from;
    while let .some(dashes) := text.find_with(body, "--".bytes(), .{ from = at }) limit iterations body.count {
        at = dashes + 1;
        let is_line_start := dashes == 0 or (dashes >= 2 and body[dashes - 2] == '\r' and body[dashes - 1] == '\n');
        let mut end := dashes + 2;
        if not is_line_start or not text.starts_with(body[end..], boundary) {
            continue;
        }
        end += boundary.count;
        let is_last := text.starts_with(body[end..], "--".bytes());
        if is_last {
            end += 2;
        }
        // RFC 2046 lets a gateway pad the line.
        while end < body.count and (body[end] == ' ' or body[end] == '\t') limit iterations body.count {
            end += 1;
        }
        let is_line_end := text.starts_with(body[end..], "\r\n".bytes());
        if not is_line_end and not (is_last and end == body.count) {
            continue;
        }
        let start := if dashes == 0 { 0 } else { dashes - 2 };
        // A part with nothing in it shares its line break with the delimiter.
        return .some(.{ start = math.max(start, from), end = if is_line_end { end + 2 } else { end }, is_last });
    }
    return .none;
};

/// The next part, `.none` after the last. After an error the walk stays where it was.
pub const Multipart.next := fn(parts: *mut Multipart) -> Result(?Part, MultipartError) {
    if parts.stage == .opening {
        let .some(opening) := parts.delimiter_find(0) else {
            return .error(.malformed(.{ offset = 0, expected = "the first boundary, alone on its line" }));
        };
        parts.position = opening.end;
        parts.stage = if opening.is_last { .done } else { .parts };
    }
    if parts.stage == .done {
        return .value(.none);
    }
    if parts.parts == PARTS_MAX {
        return .error(.too_many_parts);
    }
    let mut part: Part = .{ name = "" };
    let body_start := parts.head_read(&mut part)!;
    // The line break before the next delimiter belongs to it, and an empty body's is the head's own last one.
    let .some(delimiter) := parts.delimiter_find(body_start) else {
        return .error(.malformed(.{ offset = parts.body.count, expected = "the boundary that ends the part" }));
    };
    part.body = parts.body[body_start .. delimiter.start];
    parts.position = delimiter.end;
    parts.parts += 1;
    if delimiter.is_last {
        parts.stage = .done;
    }
    return .value(.some(part));
};

/// Reads the headers at the walk's position into `part` and returns where its body starts.
const Multipart.head_read := fn(parts: *Multipart, part: *mut Part) -> Result(u64, MultipartError) {
    let body := parts.body;
    let head_start := parts.position;
    let mut line_start := head_start;
    let mut has_disposition := false;
    loop limit iterations PART_HEAD_BYTES_MAX {
        let window_end := math.min(body.count, head_start + PART_HEAD_BYTES_MAX);
        let window := body[..window_end];
        let .some(line_end) := text.find_with(window, "\r\n".bytes(), .{ from = line_start }) else {
            return .error(
                .malformed(.{ offset = window_end, expected = "a part's headers and a blank line, in 1024 bytes" }),
            );
        };
        let line := body[line_start .. line_end];
        let line_offset := line_start;
        line_start = line_end + 2;
        if line.count == 0 {
            break;
        }
        let .some(colon) := text.find(line, ":".bytes()) else {
            return .error(.malformed(.{ offset = line_end, expected = "a colon after the header's name" }));
        };
        if let .some(offset) := headers.token_unexpected(line[..colon]) {
            return .error(.malformed(.{ offset = line_offset + offset, expected = "a header's name" }));
        }
        let value_bytes := line[(colon + 1)..];
        let value_offset := line_offset + colon + 1;
        if let .some(offset) := headers.value_unexpected(value_bytes) {
            return .error(.malformed(.{ offset = value_offset + offset, expected = "no control character" }));
        }
        let .value(value) := text.from_utf8(value_bytes) else {
            return .error(.malformed(.{ offset = value_offset, expected = "a header in UTF-8" }));
        };
        let name := message.ascii(line[..colon]);
        if text.equal_ignore_ascii_case(name, "content-disposition") {
            if has_disposition {
                return .error(.malformed(.{ offset = line_offset, expected = "one Content-Disposition" }));
            }
            has_disposition = true;
            disposition_read(value, value_offset, part)!;
        } else if text.equal_ignore_ascii_case(name, "content-type") {
            if part.media_type is .some {
                return .error(.malformed(.{ offset = line_offset, expected = "one Content-Type" }));
            }
            part.media_type = .some(message.MediaType.of_header(value));
        }
        // Any other is passed over, as RFC 7578 has it.
    }
    if not has_disposition {
        return .error(.malformed(.{ offset = head_start, expected = "a Content-Disposition" }));
    }
    return .value(line_start);
};

/// Reads `form-data; name="photo"; filename="cat.png"`.
const disposition_read := fn(value: String, offset: u64, part: *mut Part) -> Result(void, MultipartError) {
    let mut parameters := Parameters.{ source = value };
    if not text.equal_ignore_ascii_case(parameters.value_skip(), "form-data") {
        return .error(.malformed(.{ offset, expected = "form-data" }));
    }
    let mut name: ?String = .none;
    loop limit iterations value.count + 1 {
        let next := switch parameters.next() {
            case .value(next): { next };
            case .error(.malformed(at)): {
                return .error(.malformed(.{ offset = offset + at, expected = "name=\"value\"" }));
            };
        };
        let .some(parameter) := next else {
            break;
        };
        let is_name := text.equal_ignore_ascii_case(parameter.name, "name");
        if not is_name and not text.equal_ignore_ascii_case(parameter.name, "filename") {
            continue;
        }
        let held := if is_name { &mut name } else { &mut part.file_name };
        if *held is .some {
            return .error(.malformed(.{ offset = offset + parameter.offset, expected = "each parameter once" }));
        }
        *held = .some(parameter.value);
    }
    let .some(chosen) := name else {
        return .error(.malformed(.{ offset, expected = "the name of the field" }));
    };
    if chosen.count == 0 {
        return .error(.malformed(.{ offset, expected = "the name of the field" }));
    }
    part.name = chosen;
};

/// The `; name=value` parts behind a header's value, a quoted one without its quotes. Its text stays as it was written:
/// browsers escape a quote as `%22`, so a backslash is only that, but for one before a quote, which no browser writes
/// and is refused.
const Parameters := struct {
    source: String;
    position: u64 = 0;
};

const Parameter := struct {
    name: String;
    value: String;
    offset: u64;
};

/// Passes what stands before the first parameter and returns it.
const Parameters.value_skip := fn(parameters: *mut Parameters) -> String {
    let end := text.find(parameters.source, ";").or(parameters.source.count);
    parameters.position = end;
    return text.trim(parameters.source[..end]);
};

const Parameters.space_skip := fn(parameters: *mut Parameters) {
    let bytes := parameters.source.bytes();
    while parameters.position < bytes.count and text.is_space(bytes[parameters.position]) limit iterations bytes.count {
        parameters.position += 1;
    }
};

const Parameters.next := fn(parameters: *mut Parameters) -> Result(?Parameter, union { malformed: u64; }) {
    let bytes := parameters.source.bytes();
    parameters.space_skip();
    if parameters.position == bytes.count {
        return .value(.none);
    }
    if bytes[parameters.position] != ';' {
        return .error(.malformed(parameters.position));
    }
    parameters.position += 1;
    parameters.space_skip();
    // A `;` with nothing behind it is what some clients end with.
    if parameters.position == bytes.count {
        return .value(.none);
    }
    let offset := parameters.position;
    while parameters.position < bytes.count and headers.is_token_byte(
        bytes[parameters.position],
    ) limit iterations bytes.count {
        parameters.position += 1;
    }
    let name := parameters.source[offset .. parameters.position];
    if name.count == 0 or parameters.position == bytes.count or bytes[parameters.position] != '=' {
        return .error(.malformed(parameters.position));
    }
    parameters.position += 1;
    let is_quoted := parameters.position < bytes.count and bytes[parameters.position] == '"';
    if is_quoted {
        parameters.position += 1;
    }
    let value_start := parameters.position;
    while parameters.position < bytes.count limit iterations bytes.count {
        let byte := bytes[parameters.position];
        if byte == '"' {
            break;
        }
        if not is_quoted and (byte == ';' or text.is_space(byte)) {
            break;
        }
        if byte == '\\' and parameters.position + 1 < bytes.count and bytes[parameters.position + 1] == '"' {
            return .error(.malformed(parameters.position));
        }
        parameters.position += 1;
    }
    let value := parameters.source[value_start .. parameters.position];
    let ends_quoted := parameters.position < bytes.count and bytes[parameters.position] == '"';
    if ends_quoted != is_quoted {
        return .error(.malformed(parameters.position));
    }
    if is_quoted {
        parameters.position += 1;
    }
    return .value(.some(.{ name, value, offset }));
};
