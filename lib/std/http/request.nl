//! Requests and the parser that is their only way in from the wire. It is strict wherever two servers could read the
//! same bytes differently, since that difference is request smuggling: a request is refused when its length is stated
//! twice or in two ways, when a line ends in anything but CR LF, when a header is folded or its name is followed by a
//! space, when its path climbs or hides a slash. Nothing is repaired.
scope request;

const arena := scope "std/arena";
const convert := scope "std/convert";
const cookie := scope "std/http/cookie";
const error := scope "std/error";
const io := scope "std/io";
const log := scope "std/log";
const math := scope "std/math";
const message := scope "std/http/message";
const meta := scope "std/meta";
const multipart := scope "std/http/multipart";
const headers := scope "std/http/headers";
const serde := scope "std/serde";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const url := scope "std/url";
const wire := scope "std/http/wire";

const ParseError := wire.ParseError;
const refused := wire.refused;

pub const Version := enum {
    http_1_0;
    http_1_1;
};

/// The answer to a client that waits before it sends its body, `RequestParser.awaits_continue`.
pub const CONTINUE: String = "HTTP/1.1 100 Continue\r\n\r\n";

/// Bounds on what one client may send, each checked before work is spent on what it bounds.
pub const RequestLimits := struct {
    /// The request line and the headers together, 431.
    head_bytes_max: u64 = 16384;
    /// `HEADERS_MAX` at most, 431.
    headers_max: u64 = headers.HEADERS_MAX;
    /// Without the chunks around it, 413. `RequestParser.body_bytes_max_set` changes it for one request.
    body_bytes_max: u64 = 65536;
    /// How many chunks a body may come in, 413: each costs its reader more than its bytes.
    chunks_max: u64 = 1024;
};

/// The most bytes one request can take on the wire, which is what the buffer of a connection has to hold.
pub const RequestLimits.request_bytes_max := fn(limits: RequestLimits) -> u64 {
    let chunk_bytes := (limits.chunks_max + 1) * (wire.CHUNK_LINE_BYTES_MAX + wire.LINE_END.count);
    return limits.head_bytes_max + limits.body_bytes_max + chunk_bytes + wire.TRAILERS_MAX * wire.TRAILER_BYTES_MAX;
};

/// A request. One that came from the wire passed `RequestParser`, so each field is inside its bound and is what its
/// type says. Its texts are views into the bytes that were parsed and into the parser's memory.
pub const Request := struct {
    method: message.Method;
    /// Decoded: it starts with one `/` and holds no `.` or `..` segment, no escaped `/` and no control character.
    path: String;
    /// As it came, for its query.
    target: url.Target;
    version: Version = .http_1_1;
    /// In lower case, empty for HTTP/1.0 without one.
    host: String = "";
    host_port: ?u16 = .none;
    headers: headers.Headers = .{};
    /// `.none` without a body.
    media_type: ?message.MediaType = .none;
    /// Whether the client lets the connection stay open.
    keeps_alive: b8 = true;
    /// Without its chunks. A login's holds a password, so it never prints.
    #secret
    body: Slice(*u8) = .{};
};

/// A request for a test or for a call within the process. `path_and_query` is escaped, as a client writes it.
pub const Request.create := fn(
    memory: *mut arena.Arena,
    method: message.Method,
    path_and_query: String,
) -> Result(Request, union { target: url.ParseError; not_utf8; out_of_memory; }) {
    let target := switch url.parse_target(path_and_query.copy(memory)!) {
        case .value(target): { target };
        case .error(failure): { return .error(.target(failure)); };
    };
    return .value(.{ method, path = path_decode(memory, target)!, target });
};

/// The request of a connection between two requests: `GET /`, its texts literals, so that nothing is made in an arena.
pub const Request.blank := fn() -> Request {
    let .value(target) := url.parse_target("/") else {
        unreachable("`/` is a target");
    };
    return .{ method = .get, path = "/", target };
};

const path_decode := fn(
    memory: *mut arena.Arena,
    target: url.Target,
) -> Result(String, union { not_utf8; out_of_memory; }) {
    return switch url.component_decode(memory, target.path()) {
        case .value(path): { .value(path) };
        case .error(.out_of_memory): { .error(.out_of_memory) };
        case .error(_): { .error(.not_utf8) };
    };
};

pub const Request.header_add := fn(
    request: *mut Request,
    memory: *mut arena.Arena,
    name: String,
    value: String,
) -> Result(void, headers.HeaderError) {
    return request.headers.add(memory, name, value);
};

/// The body stays the caller's.
pub const Request.body_set := fn(request: *mut Request, media_type: message.MediaType, body: Slice(*u8))
requires request.method.takes_body()
{
    request.media_type = .some(media_type);
    request.body = body;
};

pub const Request.header := fn(request: *Request, name: String) -> ?String {
    return request.headers.find(name);
};

/// The decoded value of a query's parameter, `.none` without one. A name given twice is an error.
pub const Request.query := fn(
    request: *Request,
    memory: *mut arena.Arena,
    name: String,
) -> Result(?String, url.QueryError) {
    let .some(query) := request.target.query() else {
        return .value(.none);
    };
    return url.query_find(memory, query, name);
};

/// The cookie called `name`. Two of one name are an error, whether they stand in one header or in two.
pub const Request.cookie := fn(request: *Request, name: String) -> Result(?cookie.CookieValue, cookie.CookieError) {
    let mut found: ?cookie.CookieValue = .none;
    for header in request.headers {
        if not text.equal_ignore_ascii_case(header.name, "cookie") {
            continue;
        }
        if let .some(value) := cookie.find(header.reveal(), name)! {
            if found is .some {
                return .error(.repeated);
            }
            found = .some(value);
        }
    }
    return .value(found);
};

/// The parts of a multipart body, as a form with a file in it comes.
pub const Request.multipart := fn(request: *Request) -> Result(multipart.Multipart, multipart.MultipartError) {
    let .some(content_type) := request.header("content-type") else {
        return .error(.not_multipart);
    };
    return multipart.Multipart.create(content_type, request.body);
};

/// What a client gets a document as: `.nya` where its `Accept` names that, and JSON for a wildcard and for none, since
/// a wildcard does not say that the client reads this format.
pub const Request.accepts_document := fn(request: *Request) -> message.MediaType {
    return if request.accepts(.nya) { .nya } else { .json };
};

/// Whether `Accept` names `text/html`, as a person's browser does, who gets a problem as a page.
pub const Request.accepts_html := fn(request: *Request) -> b8 {
    return request.accepts(.html);
};

const Request.accepts := fn(request: *Request, media_type: message.MediaType) -> b8 {
    let .some(accept) := request.header("accept") else {
        return false;
    };
    return message.accept_weight(accept, media_type.essence(), "") > 0;
};

/// `GET /todos 0 bytes`. The query is left out, since a token may stand in it.
pub const Request.format := fn(request: *Request, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(request.method.name())!;
    out.write(" ")!;
    out.write(request.target.path())!;
    out.write(f" {request.body.count} bytes")!;
};

// Ranges.

pub const ByteRange := struct {
    offset: u64;
    size: u64;
};

pub const RangeAnswer := union {
    /// None was asked for, or one that is passed over: another unit, several ranges, a stale `If-Range`.
    whole;
    partial: ByteRange;
    unsatisfiable;
};

/// What a GET asks of `size` bytes whose strong ETag is `etag`, empty for none.
pub const Request.range := fn(request: *Request, size: u64, etag: String) -> RangeAnswer {
    if request.method != .get {
        return .whole;
    }
    // RFC 9110 compares it strongly, so a date, a weak tag or an old one gets everything.
    if let .some(condition) := request.header("if-range") and (etag.count == 0 or condition != etag) {
        return .whole;
    }
    return switch request.header("range") {
        case .some(header): { range_parse(header, size) };
        case .none: { .whole };
    };
};

pub const range_parse := fn(header: String, size: u64) -> RangeAnswer {
    let .some((unit, ranges)) := text.cut(header, '=') else {
        return .whole;
    };
    if not text.equal_ignore_ascii_case(text.trim(unit), "bytes") {
        return .whole;
    }
    let .some((first_digits, last_digits)) := text.cut(text.trim(ranges), '-') else {
        return .whole;
    };
    let last := wire.digits_parse(last_digits, 10, u64.maximum);
    if first_digits.count == 0 {
        // `-500` asks for the last 500.
        let .some(suffix) := last else {
            return .whole;
        };
        if suffix == 0 or size == 0 {
            return .unsatisfiable;
        }
        let taken := math.min(suffix, size);
        return .partial(.{ offset = size - taken, size = taken });
    }
    // A second range, a parameter or a number past 64 bits is among what is no digit.
    let .some(first) := wire.digits_parse(first_digits, 10, u64.maximum) else {
        return .whole;
    };
    if last_digits.count > 0 and (last is .none or last.or(0) < first) {
        return .whole;
    }
    if first >= size {
        return .unsatisfiable;
    }
    let end := math.min(last.or(size - 1), size - 1);
    return .partial(.{ offset = first, size = end - first + 1 });
};

// Bodies as values.

pub const FormField := struct {
    name: String;
    #secret
    value: String;
};

pub const FormError := union {
    not_a_form;
    /// Where in the body, and what had to stand there.
    malformed: text.Unexpected;
    out_of_memory;
};

pub const BodyError := union {
    missing;
    /// `.other` for one this module does not know.
    unsupported: message.MediaType;
    /// It came compressed, which nobody asked for: `Accept-Encoding` speaks of answers.
    coded;
    /// The field, empty for the body as a whole, and what was wrong with it.
    malformed: message.ProblemField;
    out_of_memory;
};

/// The fields one form may have. Each costs its reader many times the two bytes it takes on the wire.
pub const FORM_FIELDS_MAX: u64 = 1024;

/// Every field of a form in order, those of one name as often as they came. An empty form has none, and one with more
/// than `FORM_FIELDS_MAX` is malformed.
pub const Request.form_fields := fn(
    request: *Request,
    memory: *mut arena.Arena,
) -> Result(Slice(*FormField), FormError) {
    let source := form_source(request)!;
    let count := count_check(source)!;
    return fields_parse(memory, source, count);
};

/// The body of a form as text.
const form_source := fn(request: *Request) -> Result(String, FormError) {
    if request.media_type != .some(.form) {
        return .error(.not_a_form);
    }
    let .value(source) := text.from_utf8(request.body) else {
        return .error(.malformed(.{ offset = 0, expected = "a form in ASCII" }));
    };
    return .value(source);
};

/// How many fields the form has, an error where they are more than `FORM_FIELDS_MAX`.
const count_check := fn(source: String) -> Result(u64, FormError) {
    let mut count: u64 = 0;
    for pair in url.query_pairs(source) {
        if count == FORM_FIELDS_MAX {
            return .error(.malformed(.{ offset = pair.offset, expected = f"no more than {FORM_FIELDS_MAX} fields" }));
        }
        count += 1;
    }
    return .value(count);
};

/// The first `count_max` pairs of a form's body or of a query, decoded. What follows them is not looked at.
const fields_parse := fn(
    memory: *mut arena.Arena,
    source: String,
    count_max: u64,
) -> Result(Slice(*FormField), FormError) {
    let mut count: u64 = 0;
    for _ in url.query_pairs(source) {
        if count == count_max {
            break;
        }
        count += 1;
    }
    let fields := memory.push_uninitialized(FormField, count)!;
    let mut used: u64 = 0;
    for pair in url.query_pairs(source) {
        if used == count {
            break;
        }
        let name := field_decode(memory, pair.name, pair.offset)!;
        let value := field_decode(memory, pair.value, pair.offset + pair.name.count + 1)!;
        fields[used] = .{ name, value };
        used += 1;
    }
    return .value(fields[..used]);
};

const field_decode := fn(memory: *mut arena.Arena, source: String, offset: u64) -> Result(String, FormError) {
    return switch url.form_decode(memory, source) {
        case .value(decoded): { .value(decoded) };
        case .error(.out_of_memory): { .error(.out_of_memory) };
        case .error(.escape_malformed(at)), .error(.zero_byte(at)), .error(.invalid_utf8(at)): {
            .error(.malformed(.{ offset = offset + at.offset, expected = at.expected }))
        };
    };
};

/// The decoded field of a form, the first where there are several, `.none` without one. A form is checked whole, as
/// `form_fields` checks it, but nothing of it stays in `memory` but the field that is returned: the names and values
/// that are compared are decoded in a scope that ends with the search, so k calls make no k copies of the form.
pub const Request.form := fn(request: *Request, memory: *mut arena.Arena, name: String) -> Result(?String, FormError) {
    let source := form_source(request)!;
    if let .error(failure) := count_check(source) {
        return .error(failure);
    }
    let .some(found) := form_find(memory, source, name)! else {
        return .value(.none);
    };
    return .value(.some(field_decode(memory, found.value, found.offset)!));
};

/// Where the value of a field stands in the form, undecoded.
const RawField := struct {
    value: String;
    offset: u64;
};

/// Decodes every field in a scope of `memory`, which is how a malformed one is found wherever it stands, and gives back
/// the first called `name`.
const form_find := fn(memory: *mut arena.Arena, source: String, name: String) -> Result(?RawField, FormError) {
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut found: ?RawField = .none;
    for pair in url.query_pairs(source) {
        let decoded := field_decode(memory, pair.name, pair.offset)!;
        let value_offset := pair.offset + pair.name.count + 1;
        _ = field_decode(memory, pair.value, value_offset)!;
        if found is .none and decoded == name {
            found = .some(.{ value = pair.value, offset = value_offset });
        }
    }
    return .value(found);
};

/// The body as a `T` by its `Content-Type`: JSON, `.nc` or a form. A field missing, unknown, given twice or of another
/// type is an error, so nothing a client sent is dropped unseen.
pub const Request.read := fn(request: *Request, memory: *mut arena.Arena, T: type) -> Result(T, BodyError) {
    if not text.equal_ignore_ascii_case(request.header("content-encoding").or("identity"), "identity") {
        return .error(.coded);
    }
    return body_read(request.media_type, request.body, memory, T);
};

/// What `Request.read` does, for an answer's body too.
pub const body_read := fn(
    media_type: ?message.MediaType,
    body: Slice(*u8),
    memory: *mut arena.Arena,
    T: type,
) -> Result(T, BodyError) {
    let .some(known) := media_type else {
        return .error(.missing);
    };
    return switch known {
        case .json: { document_answer(serde.json_parse(T, body, memory)) };
        case .nya: { document_answer(serde.ns_parse(T, body, memory)) };
        case .form: {
            let .value(source) := text.from_utf8(body) else {
                return .error(.malformed(.{ field = "", message = "a form is written in ASCII" }));
            };
            pairs_read(source, memory, T)
        };
        case _: { .error(.unsupported(known)) };
    };
};

const document_answer := fn(answer: Result($T, serde.Error)) -> Result(T, BodyError) {
    return switch answer {
        case .value(value): { .value(value) };
        // It says which field, where and what was expected there, and none of what was sent.
        case .error(failure): { .error(.malformed(.{ field = "", message = f"{failure}" })) };
    };
};

/// A form's body or a query as a `T`, each field by its name: a `String`, a `b8`, an enum by its value's name, or any
/// type with a `parse`. A field without a default is required unless it is a `?T`, for which an empty value is `.none`.
/// Fields that together break the `requires` of `T` are malformed too.
pub const pairs_read := fn(source: String, memory: *mut arena.Arena, T: type) -> Result(T, BodyError)
requires meta.kind(T) is .struct
{
    // Of one pair more than `T` has fields, one is unknown or given twice, and that is refused below. So whoever sends
    // a million pairs chooses neither the memory nor the comparisons.
    let fields := switch fields_parse(memory, source, meta.fields(T).count + 1) {
        case .value(fields): { fields };
        case .error(.out_of_memory): { return .error(.out_of_memory); };
        case .error(.not_a_form): { unreachable("the media type is not looked at here"); };
        case .error(.malformed(at)): { return .error(.malformed(.{ field = "", message = f"{at}" })); };
    };
    for index in 0 .. fields.count {
        for earlier in fields[..index] {
            if earlier.name == fields[index].name {
                return .error(.malformed(.{ field = earlier.name, message = "is given twice" }));
            }
        }
    }
    // Not into a `T`, whose `requires` would trap over a field that is not read yet.
    let mut parts := meta.unwritten(convert.Parts(T));
    let mut used: u64 = 0;
    unroll for field in meta.fields(convert.Parts(T)) {
        const INNER := inner_type(field.type);
        const IS_OPTIONAL := meta.generic(field.type) == Option;
        let mut sent: ?String = .none;
        for one in fields {
            if one.name == field.name {
                sent = .some(one.value);
                used += 1;
            }
        }
        if let .some(value) := sent {
            if IS_OPTIONAL and value.count == 0 {
                meta.field_set(&mut parts, field, meta.default(field.type));
            } else {
                let .some(parsed) := field_parse(INNER, value) else {
                    let expected := meta.type_info(INNER).name;
                    return .error(.malformed(.{ field = field.name, message = f"is not a {expected}" }));
                };
                meta.field_set(&mut parts, field, parsed);
            }
        } else if let .some(value) := meta.field_default(field) {
            meta.field_set(&mut parts, field, value);
        } else if IS_OPTIONAL {
            meta.field_set(&mut parts, field, meta.default(field.type));
        } else {
            return .error(.malformed(.{ field = field.name, message = "is missing" }));
        }
    }
    if used < fields.count {
        for one in fields {
            let mut is_known := false;
            unroll for field in meta.fields(T) {
                is_known = is_known or field.name == one.name;
            }
            if not is_known {
                return .error(.malformed(.{ field = one.name, message = "is not known here" }));
            }
        }
    }
    let .some(read) := convert.checked(T, parts) else {
        return .error(.malformed(.{ field = "", message = "the fields do not go together" }));
    };
    return .value(read);
};

/// `T` of a `?T`, and any other type itself.
const inner_type := fn(F: type) -> type {
    return if meta.generic(F) == Option { meta.argument_types(F)[0] } else { F };
};

const field_parse := fn(F: type, value: String) -> ?F
requires F == String
{
    return .some(value);
};

/// A checkbox without a value of its own sends `on`, and nothing at all while it is clear.
const field_parse := fn(F: type, value: String) -> ?F
requires F == b8
{
    return switch value {
        case "true", "on": { .some(true) };
        case "false": { .some(false) };
        case _: { .none };
    };
};

const field_parse := fn(F: type, value: String) -> ?F
requires meta.kind(F) is .enum
{
    // The names are made while compiling, one constant for each value: a field that is read formats nothing.
    unroll for one in meta.values(F) {
        // `{:?}` writes it as code does, `.name`.
        const NAME := f"{*one:?}"[1..];
        if NAME == value {
            return .some(*one);
        }
    }
    return .none;
};

const field_parse := fn(F: type, value: String) -> ?F
requires F != String and F != b8 and not (meta.kind(F) is .enum)
{
    return switch F.parse(value) {
        case .value(parsed): { .some(parsed) };
        case .error(_): { .none };
    };
};

// The parser.

pub const Stage := enum {
    /// Waiting for the rest of the request line and the headers.
    head;
    body;
    done;
    refused;
};

const Framing := union {
    /// The body's bytes as they are, none without a body.
    length: u64;
    chunked: wire.Chunks;
};

/// Reads one request out of a connection's bytes, resuming where the last call stopped, so a client that sends a byte
/// at a time costs each byte once.
///
/// ```nya
/// let mut parser := http.RequestParser.create(memory, limits);
/// // After each receive, with every byte of the connection not yet consumed, in the same place and only more of them:
/// if let .some(parsed) := parser.parse(received)! {
///     answer(&parsed.request);     // its views end when the bytes move or the memory is reset
///     consumed += parsed.consumed; // what follows is the next request
///     parser.reset();
/// }
/// ```
pub const RequestParser := struct {
    memory: *mut arena.Arena;
    limits: RequestLimits;
    stage: Stage = .head;
    /// Everything before it was looked at.
    position: u64 = 0;
    head_bytes: u64 = 0;
    /// What stands from `head` on.
    request: ?Request = .none;
    framing: Framing = .length(0);
    awaits: b8 = false;
    refusal: ?ParseError = .none;
};

pub const ParsedRequest := struct {
    request: Request;
    /// The bytes it took, chunks and trailers included.
    consumed: u64;
};

pub const RequestParser.create := fn(memory: *mut arena.Arena, limits: RequestLimits) -> RequestParser
requires limits.headers_max <= headers.HEADERS_MAX and limits.head_bytes_max >= wire.HEAD_END.count
{
    return .{ memory, limits };
};

/// Begins the next request of the connection. The memory is the caller's to reset.
pub const RequestParser.reset := fn(parser: *mut RequestParser) {
    *parser = RequestParser.create(parser.memory, parser.limits);
};

/// The head once it is in, the body still empty, or `.none`.
pub const RequestParser.head := fn(parser: *RequestParser) -> ?*Request {
    return switch &parser.request {
        case .some(request): { .some(request) };
        case .none: { .none };
    };
};

/// What the client is waited for, for a live entry and a timeout's log line.
pub const RequestParser.waits_for := fn(parser: *RequestParser) -> Stage {
    return parser.stage;
};

/// Whether the client holds its body back until it reads `CONTINUE`.
pub const RequestParser.awaits_continue := fn(parser: *RequestParser) -> b8 {
    return parser.awaits and parser.stage == .body;
};

/// Sets this request's own bound, once `head_parse` told which route it is for.
pub const RequestParser.body_bytes_max_set := fn(parser: *mut RequestParser, bytes_max: u64) {
    parser.limits.body_bytes_max = bytes_max;
};

/// Reads the head alone, `.none` until it is whole. A server calls it before `parse` to choose the route's bound on the
/// body, to answer `Expect: 100-continue`, or to say 401 before a large body comes.
pub const RequestParser.head_parse := fn(
    parser: *mut RequestParser,
    bytes: Slice(*u8),
) -> Result(?*Request, ParseError) {
    if let .some(failure) := parser.refusal {
        return .error(failure);
    }
    if parser.stage == .head {
        @trace("http.parse_head") {
            let .some(head_bytes) := parser.kept(
                wire.head_find(bytes, &mut parser.position, parser.limits.head_bytes_max),
            )! else {
                return .value(.none);
            };
            parser.request = .some(parser.kept(parser.head_read(bytes[..head_bytes]))!);
            parser.head_bytes = head_bytes;
            parser.position = head_bytes;
            parser.stage = .body;
        }
    }
    return .value(parser.head());
};

/// The request once it is whole, `.none` until then. After a refusal every call gives the same one.
pub const RequestParser.parse := fn(
    parser: *mut RequestParser,
    bytes: Slice(*u8),
) -> Result(?ParsedRequest, ParseError) {
    let .some(_) := parser.head_parse(bytes)! else {
        return .value(.none);
    };
    // The head stands in `parser.request`, and the body is written to it there: no copy of the request is made for it.
    @trace("http.parse_body") {
        let .some(body) := parser.kept(parser.body_parse(bytes))! else {
            return .value(.none);
        };
        let .some(request) := &mut parser.request else {
            unreachable("`head_parse` kept the head");
        };
        request.body = body;
        // An empty body is no document whatever it says it is, but an empty form is what a page with a lone button sends.
        if request.body.count == 0 and request.media_type.or(.other) != .form {
            request.media_type = .none;
        }
    }
    parser.stage = .done;
    let .some(request) := parser.request else {
        unreachable("`head_parse` kept the head");
    };
    log.count("http.requests_parsed", 1);
    return .value(.some(.{ request, consumed = parser.position }));
};

/// Passes a step's result on and keeps its failure, which is final.
const RequestParser.kept := fn(parser: *mut RequestParser, result: Result($T, ParseError)) -> Result(T, ParseError) {
    if let .error(failure) := result {
        parser.refusal = .some(failure);
        parser.stage = .refused;
        if let .refused(refusal) := failure {
            log.count("http.requests_refused", 1);
            log.debug(
                "http request refused",
                .{
                    rule = refusal.rule,
                    reason = refusal.rule.text(),
                    offset = refusal.offset,
                    status = refusal.status,
                },
            );
        }
    }
    return result;
};

const RequestParser.head_read := fn(parser: *mut RequestParser, head: Slice(*u8)) -> Result(Request, ParseError) {
    // Without its blank line, so every line in it ends in CR LF.
    let lines := head[..head.count - wire.LINE_END.count];
    let first_end := wire.line_end_find(lines, 0);
    let mut request := parser.request_line_read(lines[..first_end])!;
    let mut framed: wire.Framed = .{};
    let mut start := first_end + wire.LINE_END.count;
    while start < lines.count limit iterations lines.count {
        let end := wire.line_end_find(lines, start);
        parser.header_read(lines[start .. end], start, &mut request, &mut framed)!;
        start = end + wire.LINE_END.count;
    }

    // A front end that routes by the second Host and a server that reads the first disagree about whom it is for.
    if request.headers.count_of("host") == 0 and request.version == .http_1_1 {
        return .error(refused(.host_missing, start));
    }
    if framed.is_chunked and framed.length is .some {
        return .error(refused(.length_and_chunked, start));
    }
    // A 1.0 front end takes the chunks for what follows the request.
    if framed.is_chunked and request.version == .http_1_0 {
        return .error(refused(.chunked_in_1_0, start));
    }
    let has_body := framed.is_chunked or framed.length.or(0) > 0;
    if has_body and not request.method.takes_body() {
        return .error(refused(.body_not_allowed, start));
    }
    if let .some(expectation) := request.header("expect") {
        if not text.equal_ignore_ascii_case(expectation, "100-continue") {
            return .error(refused(.expectation_unknown, start));
        }
        // RFC 9110: one from a 1.0 client is passed over.
        parser.awaits = has_body and request.version == .http_1_1;
    }
    let keeps := request.version == .http_1_1 or request.headers.lists("connection", "keep-alive");
    // `close` wins where both stand, since closing is what cannot go wrong.
    request.keeps_alive = keeps and not request.headers.lists("connection", "close");
    parser.framing = if framed.is_chunked {
        .chunked(wire.Chunks.create(head.count, parser.limits.body_bytes_max, parser.limits.chunks_max))
    } else {
        .length(framed.length.or(0))
    };
    return .value(request);
};

/// `GET /todos?page=2 HTTP/1.1`, with one space between each two and none elsewhere.
const RequestParser.request_line_read := fn(
    parser: *mut RequestParser,
    line: Slice(*u8),
) -> Result(Request, ParseError) {
    let space: Slice(*u8) = " ".bytes();
    let .some(first) := text.find(line, space) else {
        return .error(refused(.request_line_malformed, line.count));
    };
    let .some(second) := text.find_with(line, space, .{ from = first + 1 }) else {
        return .error(refused(.request_line_malformed, line.count));
    };
    if first == 0 or second == first + 1 {
        return .error(refused(.request_line_malformed, first));
    }
    let version_start := second + 1;
    let version: Version = if line[version_start..] == "HTTP/1.1".bytes() {
        .http_1_1
    } else if line[version_start..] == "HTTP/1.0".bytes() {
        .http_1_0
    } else {
        return .error(refused(.version_unknown, version_start));
    };
    if headers.token_unexpected(line[..first]) is .some {
        return .error(refused(.method_unknown, 0));
    }
    let .value(method) := message.Method.parse(message.ascii(line[..first])) else {
        return .error(refused(.method_unknown, 0));
    };
    let target_start := first + 1;
    let .value(source) := text.from_utf8(line[target_start .. second]) else {
        return .error(refused(.target_malformed, target_start));
    };
    let target := switch url.parse_target(source) {
        case .value(target): { target };
        case .error(.too_long(_)): { return .error(refused(.target_too_long, target_start)); };
        case .error(failure): {
            return .error(refused(.target_malformed, target_start + failure.unexpected().offset));
        };
    };
    let path := switch path_decode(parser.memory, target) {
        case .value(path): { path };
        case .error(.not_utf8): { return .error(refused(.path_not_text, target_start)); };
        case .error(.out_of_memory): { return .error(.out_of_memory); };
    };
    return .value(.{ method, path, target, version });
};

const RequestParser.header_read := fn(
    parser: *mut RequestParser,
    line: Slice(*u8),
    offset: u64,
    request: *mut Request,
    framed: *mut wire.Framed,
) -> Result(void, ParseError) {
    let header := wire.header_read(parser.memory, line, offset)!;
    framed.header_take(&header, offset)!;
    switch header.name {
        case "content-type": {
            if request.media_type is .some {
                return .error(refused(.content_type_repeated, offset));
            }
            request.media_type = .some(message.MediaType.of_header(header.reveal()));
        };
        case "host": {
            if request.headers.count_of("host") > 0 {
                return .error(refused(.host_repeated, offset));
            }
            parser.host_read(header.reveal(), offset, request)!;
        };
        case _: {};
    }
    let is_full := request.headers.count() == parser.limits.headers_max;
    if is_full or request.headers.push(header) is .error(_) {
        return .error(refused(.too_many_headers, offset));
    }
};

/// Reads `example.com:8080` by the rules every URL's host is held to, since a server builds links from it.
const RequestParser.host_read := fn(
    parser: *mut RequestParser,
    value: String,
    offset: u64,
    request: *mut Request,
) -> Result(void, ParseError) {
    let lowered := text.to_ascii_lower(parser.memory, value)!;
    let source := arena.print(parser.memory, f"http://{lowered}/")!;
    let .value(parsed) := url.parse(source) else {
        return .error(refused(.host_malformed, offset));
    };
    let parts := parsed.parts();
    let is_alone := parts.path == "/" and parts.query is .none and parts.fragment is .none;
    if parts.has_userinfo or not is_alone {
        return .error(refused(.host_malformed, offset));
    }
    request.host = parts.host;
    request.host_port = parts.port;
};

/// The body once it is whole. Chunks are put together only then, so a client that never ends its body costs no memory
/// but the connection's buffer.
const RequestParser.body_parse := fn(parser: *mut RequestParser, bytes: Slice(*u8)) -> Result(?Slice(*u8), ParseError) {
    switch &mut parser.framing {
        case .length(length): {
            if *length > parser.limits.body_bytes_max {
                return .error(refused(.body_too_large, parser.head_bytes));
            }
            if bytes.count - parser.head_bytes < *length {
                return .value(.none);
            }
            parser.position = parser.head_bytes + *length;
            return .value(.some(bytes[parser.head_bytes .. parser.position]));
        };
        case .chunked(chunks): {
            chunks.body_bytes_max = parser.limits.body_bytes_max;
            if not chunks.scan(bytes)! {
                return .value(.none);
            }
            parser.position = chunks.position;
            return .value(.some(chunks.join(parser.memory, bytes)!));
        };
    }
};
