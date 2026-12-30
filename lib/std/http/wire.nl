//! What requests and answers share on the wire: their lines, their headers, the chunks a body comes in, and the rule a
//! peer broke when it is refused. The server's parser and the client's read by the same rules.
scope wire;

const arena := scope "std/arena";
const error := scope "std/error";
const headers := scope "std/http/headers";
const io := scope "std/io";
const math := scope "std/math";
const memories := scope "std/memory";
const message := scope "std/http/message";
const text := scope "std/text";

pub const LINE_END: String = "\r\n";
pub const HEAD_END: String = "\r\n\r\n";

/// The bytes of a chunk's size and its extensions, and the bounds on what follows the last chunk.
pub const CHUNK_LINE_BYTES_MAX: u64 = 32;
pub const TRAILERS_MAX: u64 = 4;
pub const TRAILER_BYTES_MAX: u64 = 256;

/// The rule a refused request broke, for the log. The client is told the status alone.
pub const Rule := enum {
    head_too_long;
    request_line_malformed;
    method_unknown;
    version_unknown;
    target_malformed;
    target_too_long;
    path_not_text;
    header_folded;
    header_without_colon;
    header_name_malformed;
    header_value_malformed;
    header_value_not_text;
    too_many_headers;
    host_missing;
    host_repeated;
    host_malformed;
    length_malformed;
    length_repeated;
    length_and_chunked;
    transfer_coding_unknown;
    transfer_coding_repeated;
    chunked_in_1_0;
    body_not_allowed;
    content_type_repeated;
    expectation_unknown;
    body_too_large;
    chunk_line_too_long;
    chunk_size_malformed;
    chunk_extension_malformed;
    chunk_end_missing;
    too_many_chunks;
    trailer_too_long;
    trailer_malformed;
    too_many_trailers;
};

pub const Rule.text := fn(rule: Rule) -> String {
    return switch rule {
        case .head_too_long: { "the head is longer than the server takes" };
        case .request_line_malformed: { "the request line is not a method, a target and a version" };
        case .method_unknown: { "the method is unknown" };
        case .version_unknown: { "the version is neither HTTP/1.1 nor HTTP/1.0" };
        case .target_malformed: { "the target is not a plain path and query" };
        case .target_too_long: { "the target is longer than a URL may be" };
        case .path_not_text: { "the decoded path is not UTF-8 or holds a zero byte" };
        case .header_folded: { "a header is folded over two lines" };
        case .header_without_colon: { "a header has no colon" };
        case .header_name_malformed: { "a header's name is not a token" };
        case .header_value_malformed: { "a header's value holds a control character, a bare CR or LF among them" };
        case .header_value_not_text: { "a header's value is not UTF-8" };
        case .too_many_headers: { "there are more headers than the server takes" };
        case .host_missing: { "HTTP/1.1 needs a Host" };
        case .host_repeated: { "Host stands there twice" };
        case .host_malformed: { "Host is not a host and maybe a port" };
        case .length_malformed: { "Content-Length is not a plain number" };
        case .length_repeated: { "Content-Length stands there twice" };
        case .length_and_chunked: { "Content-Length and Transfer-Encoding both state the length" };
        case .transfer_coding_unknown: { "Transfer-Encoding is not chunked alone" };
        case .transfer_coding_repeated: { "Transfer-Encoding stands there twice" };
        case .chunked_in_1_0: { "HTTP/1.0 has no Transfer-Encoding" };
        case .body_not_allowed: { "the method takes no body" };
        case .content_type_repeated: { "Content-Type stands there twice" };
        case .expectation_unknown: { "Expect asks for something other than 100-continue" };
        case .body_too_large: { "the body is larger than the route takes" };
        case .chunk_line_too_long: { "a chunk's first line is too long" };
        case .chunk_size_malformed: { "a chunk's size is not a hexadecimal number" };
        case .chunk_extension_malformed: { "a chunk's extension holds a control character" };
        case .chunk_end_missing: { "a chunk does not end where its size says" };
        case .too_many_chunks: { "the body comes in more chunks than the server takes" };
        case .trailer_too_long: { "a trailer is too long" };
        case .trailer_malformed: { "a trailer is not a header" };
        case .too_many_trailers: { "there are more trailers than the server takes" };
    };
};

/// Every 4xx: the request is what is wrong. An unknown method or version is a 400 too, since a 5xx would say that this
/// server broke.
pub const Rule.status := fn(rule: Rule) -> message.Status {
    return switch rule {
        case .head_too_long, .too_many_headers, .trailer_too_long, .too_many_trailers: { .headers_too_large };
        case .target_too_long: { .uri_too_long };
        case .body_too_large, .too_many_chunks: { .payload_too_large };
        case .expectation_unknown: { .expectation_failed };
        case _: { .bad_request };
    };
};

/// Why a request was refused. The connection closes after the answer, since where the next request starts is unknown.
pub const Refusal := struct {
    status: message.Status;
    rule: Rule;
    /// The byte of the request that broke the rule, or where the line that did starts.
    offset: u64;
};

pub const Refusal.format := fn(refusal: *Refusal, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{refusal.status} at byte {refusal.offset}: ")!;
    out.write(refusal.rule.text())!;
};

pub const ParseError := union {
    refused: Refusal;
    out_of_memory;
};

pub const refused := fn(rule: Rule, offset: u64) -> ParseError {
    return .refused(.{ status = rule.status(), rule, offset });
};

/// A number of nothing but digits, `.none` for anything else and past `value_max`. No sign, no space and no `_`, all of
/// which some parser of a length takes and another does not.
pub const digits_parse := fn(source: String, base: u64, value_max: u64) -> ?u64 {
    if source.count == 0 {
        return .none;
    }
    let mut value: u64 = 0;
    for byte in source.bytes() {
        let digit: u64 = text.hex_digit_value(*byte)?;
        if digit >= base or digit > value_max or value > (value_max - digit) / base {
            return .none;
        }
        value = value * base + digit;
    }
    return .some(value);
};

/// Where the line at `start` ends. Every line of a head has an end, since the head has.
pub const line_end_find := fn(lines: Slice(*u8), start: u64) -> u64 {
    return text.find_with(lines, LINE_END.bytes(), .{ from = start }).or(lines.count);
};

/// Where the line at `start` ends, `.none` while its end is not in, an error where it is longer than it may be.
const line_find := fn(bytes: Slice(*u8), start: u64, bytes_max: u64, rule: Rule) -> Result(?u64, ParseError) {
    let window := bytes[..math.min(bytes.count, start + bytes_max)];
    if let .some(end) := text.find_with(window, LINE_END.bytes(), .{ from = start }) {
        return .value(.some(end));
    }
    if window.count == start + bytes_max {
        return .error(refused(rule, start));
    }
    return .value(.none);
};

/// How many bytes a head takes, its blank line included, `.none` while its end is not in. Everything before `*position`
/// was looked at by an earlier call.
pub const head_find := fn(bytes: Slice(*u8), position: *mut u64, bytes_max: u64) -> Result(?u64, ParseError) {
    let window := bytes[..math.min(bytes.count, bytes_max)];
    if let .some(at) := text.find_with(window, HEAD_END.bytes(), .{ from = *position }) {
        return .value(.some(at + HEAD_END.count));
    }
    // A peer that sent this much without a blank line will not send one.
    if window.count == bytes_max {
        return .error(refused(.head_too_long, window.count));
    }
    // The end may stand half in.
    *position = window.count - math.min(window.count, HEAD_END.count - 1);
    return .value(.none);
};

/// One header, its name in lower case in `memory`, its value a view. `offset` is where the line starts.
pub const header_read := fn(
    memory: *mut arena.Arena,
    line: Slice(*u8),
    offset: u64,
) -> Result(headers.Header, ParseError) {
    if line.count > 0 and (line[0] == ' ' or line[0] == '\t') {
        return .error(refused(.header_folded, offset));
    }
    let .some(colon) := text.find(line, ":".bytes()) else {
        return .error(refused(.header_without_colon, offset));
    };
    // A space before the colon is no token byte either, which some servers strip and others keep in the name.
    if let .some(at) := headers.token_unexpected(line[..colon]) {
        return .error(refused(.header_name_malformed, offset + at));
    }
    let written := line[(colon + 1)..];
    if let .some(at) := headers.value_unexpected(written) {
        return .error(refused(.header_value_malformed, offset + colon + 1 + at));
    }
    let .value(untrimmed) := text.from_utf8(written) else {
        return .error(refused(.header_value_not_text, offset + colon + 1));
    };
    let name := text.to_ascii_lower(memory, message.ascii(line[..colon]))!;
    return .value(headers.Header.create(name, text.trim(untrimmed)));
};

/// How a message says where its body ends, read strictly: of two servers that read a length in two ways, one takes the
/// rest of a body for the next request.
pub const Framed := struct {
    length: ?u64 = .none;
    is_chunked: b8 = false;
};

/// Takes in a header if it is one of the two that frame a body.
pub const Framed.header_take := fn(
    framed: *mut Framed,
    header: *headers.Header,
    offset: u64,
) -> Result(void, ParseError) {
    switch header.name {
        case "content-length": {
            // Even two equal ones: whoever sends two leaves it to luck which one the reader believes.
            if framed.length is .some {
                return .error(refused(.length_repeated, offset));
            }
            let .some(length) := digits_parse(header.reveal(), 10, u64.maximum / 2) else {
                return .error(refused(.length_malformed, offset));
            };
            framed.length = .some(length);
        };
        case "transfer-encoding": {
            if framed.is_chunked {
                return .error(refused(.transfer_coding_repeated, offset));
            }
            if not text.equal_ignore_ascii_case(header.reveal(), "chunked") {
                return .error(refused(.transfer_coding_unknown, offset));
            }
            framed.is_chunked = true;
        };
        case _: {};
    }
};

/// A body that comes in chunks, checked as it arrives and put together once it is whole.
pub const Chunks := struct {
    /// Where the first chunk stands.
    start: u64;
    body_bytes_max: u64;
    chunks_max: u64;
    /// Everything before it was checked.
    position: u64;
    body_bytes: u64 = 0;
    count: u64 = 0;
    trailers: u64 = 0;
    in_trailers: b8 = false;
};

pub const Chunks.create := fn(start: u64, body_bytes_max: u64, chunks_max: u64) -> Chunks {
    return .{ start, body_bytes_max, chunks_max, position = start };
};

/// Checks every chunk that is in, and says whether the last one and the trailers are. Nothing is copied before that, so
/// a client that never ends its body costs no memory but the connection's buffer.
pub const Chunks.scan := fn(chunks: *mut Chunks, bytes: Slice(*u8)) -> Result(b8, ParseError) {
    while not chunks.in_trailers limit iterations chunks.chunks_max + 2 {
        let start := chunks.position;
        let .some(end) := line_find(bytes, start, CHUNK_LINE_BYTES_MAX, .chunk_line_too_long)! else {
            return .value(false);
        };
        let line := bytes[start .. end];
        // Extensions are passed over, but held to a header's bytes: a bare LF is a line's end to somebody.
        let digits_end := text.find(line, ";".bytes()).or(line.count);
        if let .some(at) := headers.value_unexpected(line[digits_end..]) {
            return .error(refused(.chunk_extension_malformed, start + digits_end + at));
        }
        for at in 0 .. digits_end {
            if text.hex_digit_value(line[at]) is .none {
                return .error(refused(.chunk_size_malformed, start + at));
            }
        }
        if digits_end == 0 {
            return .error(refused(.chunk_size_malformed, start));
        }
        // The bound may have been lowered while chunks came in.
        let room := math.max(chunks.body_bytes_max, chunks.body_bytes) - chunks.body_bytes;
        let .some(size) := digits_parse(message.ascii(line[..digits_end]), 16, room) else {
            return .error(refused(.body_too_large, start));
        };
        let data_start := end + LINE_END.count;
        if size == 0 {
            chunks.position = data_start;
            chunks.in_trailers = true;
            break;
        }
        if chunks.count == chunks.chunks_max {
            return .error(refused(.too_many_chunks, start));
        }
        // `size` is at most the bound on a body, so the sum stands.
        if bytes.count - data_start < size + LINE_END.count {
            return .value(false);
        }
        if not text.starts_with(bytes[(data_start + size)..], LINE_END.bytes()) {
            return .error(refused(.chunk_end_missing, data_start + size));
        }
        chunks.body_bytes += size;
        chunks.count += 1;
        chunks.position = data_start + size + LINE_END.count;
    }

    // Trailers are checked and dropped: none may pass for a header that was judged.
    loop limit iterations TRAILERS_MAX + 2 {
        let start := chunks.position;
        let .some(end) := line_find(bytes, start, TRAILER_BYTES_MAX, .trailer_too_long)! else {
            return .value(false);
        };
        chunks.position = end + LINE_END.count;
        let line := bytes[start .. end];
        if line.count == 0 {
            return .value(true);
        }
        if chunks.trailers == TRAILERS_MAX {
            return .error(refused(.too_many_trailers, start));
        }
        chunks.trailers += 1;
        let colon := text.find(line, ":".bytes()).or(0);
        let is_header := headers.token_unexpected(line[..colon]) is .none
            and headers.value_unexpected(line[colon..]) is .none;
        if not is_header {
            return .error(refused(.trailer_malformed, start));
        }
    }
};

/// The data of the chunks that were checked, one behind the other.
pub const Chunks.join := fn(
    chunks: *Chunks,
    memory: *mut arena.Arena,
    bytes: Slice(*u8),
) -> Result(Slice(*u8), ParseError) {
    let body := memory.push_uninitialized(u8, chunks.body_bytes)!;
    let mut from := chunks.start;
    let mut written: u64 = 0;
    for _ in 0 .. chunks.count {
        let line_end := line_end_find(bytes, from);
        let line := bytes[from .. line_end];
        let digits_end := text.find(line, ";".bytes()).or(line.count);
        let size := digits_parse(message.ascii(line[..digits_end]), 16, chunks.body_bytes).or(0);
        let data := bytes[line_end + LINE_END.count .. line_end + LINE_END.count + size];
        memories.copy(body[written .. written + size], data);
        written += size;
        from = line_end + 2 * LINE_END.count + size;
    }
    return .value(body);
};
