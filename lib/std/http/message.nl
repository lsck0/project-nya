//! What a request and an answer are both made of: methods, statuses, media types, codings, and the names one request
//! goes by in a log and in a trace.
scope message;

const arena := scope "std/arena";
const crypto := scope "std/crypto";
const error := scope "std/error";
const io := scope "std/io";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";

pub const Method := enum {
    get;
    head;
    /// A read whose parameters are a body, safe as GET is.
    query;
    post;
    put;
    patch;
    delete;
    options;
};

/// `GET`, as it stands on the wire.
pub const Method.name := fn(method: Method) -> String {
    return switch method {
        case .get: { "GET" };
        case .head: { "HEAD" };
        case .query: { "QUERY" };
        case .post: { "POST" };
        case .put: { "PUT" };
        case .patch: { "PATCH" };
        case .delete: { "DELETE" };
        case .options: { "OPTIONS" };
    };
};

/// Case sensitive, as RFC 9110 has it.
pub const Method.parse := fn(source: String) -> Result(Method, union { unknown; }) {
    for method in meta.values(Method) {
        if method.name() == source {
            return *method;
        }
    }
    return .error(.unknown);
};

/// The methods that change nothing.
pub const Method.is_safe := fn(method: Method) -> b8 {
    return switch method {
        case .get, .head, .query, .options: { true };
        case .post, .put, .patch, .delete: { false };
    };
};

/// Whether sending the request twice is sending it once.
pub const Method.is_idempotent := fn(method: Method) -> b8 {
    return method.is_safe() or method == .put or method == .delete;
};

/// Whether a request may carry a body. The parser refuses one on any other method, since servers disagree about it.
pub const Method.takes_body := fn(method: Method) -> b8 {
    return switch method {
        case .query, .post, .put, .patch, .delete: { true };
        case .get, .head, .options: { false };
    };
};

/// Open, since a client hears codes this list does not name.
pub const Status := enum open u16 {
    continue_reading = 100;
    switching_protocols = 101;
    ok = 200;
    created = 201;
    accepted = 202;
    no_content = 204;
    partial_content = 206;
    moved_permanently = 301;
    found = 302;
    see_other = 303;
    not_modified = 304;
    temporary_redirect = 307;
    permanent_redirect = 308;
    bad_request = 400;
    unauthorized = 401;
    forbidden = 403;
    not_found = 404;
    method_not_allowed = 405;
    not_acceptable = 406;
    request_timeout = 408;
    conflict = 409;
    gone = 410;
    length_required = 411;
    precondition_failed = 412;
    payload_too_large = 413;
    uri_too_long = 414;
    unsupported_media_type = 415;
    range_not_satisfiable = 416;
    expectation_failed = 417;
    misdirected_request = 421;
    unprocessable_content = 422;
    too_early = 425;
    upgrade_required = 426;
    precondition_required = 428;
    too_many_requests = 429;
    headers_too_large = 431;
    internal_error = 500;
    not_implemented = 501;
    bad_gateway = 502;
    service_unavailable = 503;
    gateway_timeout = 504;
    version_not_supported = 505;
};

pub const Status.code := fn(status: Status) -> u16 {
    return meta.enum_value(status);
};

/// `Not Found`, and nothing for a code without a name here.
pub const Status.reason := fn(status: Status) -> String {
    return switch status {
        case .continue_reading: { "Continue" };
        case .switching_protocols: { "Switching Protocols" };
        case .ok: { "OK" };
        case .created: { "Created" };
        case .accepted: { "Accepted" };
        case .no_content: { "No Content" };
        case .partial_content: { "Partial Content" };
        case .moved_permanently: { "Moved Permanently" };
        case .found: { "Found" };
        case .see_other: { "See Other" };
        case .not_modified: { "Not Modified" };
        case .temporary_redirect: { "Temporary Redirect" };
        case .permanent_redirect: { "Permanent Redirect" };
        case .bad_request: { "Bad Request" };
        case .unauthorized: { "Unauthorized" };
        case .forbidden: { "Forbidden" };
        case .not_found: { "Not Found" };
        case .method_not_allowed: { "Method Not Allowed" };
        case .not_acceptable: { "Not Acceptable" };
        case .request_timeout: { "Request Timeout" };
        case .conflict: { "Conflict" };
        case .gone: { "Gone" };
        case .length_required: { "Length Required" };
        case .precondition_failed: { "Precondition Failed" };
        case .payload_too_large: { "Content Too Large" };
        case .uri_too_long: { "URI Too Long" };
        case .unsupported_media_type: { "Unsupported Media Type" };
        case .range_not_satisfiable: { "Range Not Satisfiable" };
        case .expectation_failed: { "Expectation Failed" };
        case .misdirected_request: { "Misdirected Request" };
        case .unprocessable_content: { "Unprocessable Content" };
        case .too_early: { "Too Early" };
        case .upgrade_required: { "Upgrade Required" };
        case .precondition_required: { "Precondition Required" };
        case .too_many_requests: { "Too Many Requests" };
        case .headers_too_large: { "Request Header Fields Too Large" };
        case .internal_error: { "Internal Server Error" };
        case .not_implemented: { "Not Implemented" };
        case .bad_gateway: { "Bad Gateway" };
        case .service_unavailable: { "Service Unavailable" };
        case .gateway_timeout: { "Gateway Timeout" };
        case .version_not_supported: { "HTTP Version Not Supported" };
        case _: { "" };
    };
};

const Status.is_between := fn(status: Status, first: u16, last: u16) -> b8 {
    return first <= status.code() and status.code() <= last;
};

pub const Status.is_informational := fn(status: Status) -> b8 {
    return status.is_between(100, 199);
};

pub const Status.is_success := fn(status: Status) -> b8 {
    return status.is_between(200, 299);
};

/// One that sends the client to its `Location`; 304 sends it nowhere.
pub const Status.is_redirect := fn(status: Status) -> b8 {
    return switch status {
        case .moved_permanently, .found, .see_other, .temporary_redirect, .permanent_redirect: { true };
        case _: { false };
    };
};

/// Every 5xx but 503: this program broke, where 503 says something it needs is away.
pub const Status.is_bug := fn(status: Status) -> b8 {
    return status.is_between(500, 599) and status != .service_unavailable;
};

/// Whether an answer with this status has a body, and so a `Content-Length`. One to HEAD never has a body either.
pub const Status.has_body := fn(status: Status) -> b8 {
    return not status.is_informational() and status != .no_content and status != .not_modified;
};

/// `404 Not Found`.
pub const Status.format := fn(status: *Status, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{status.code()}")!;
    let reason := status.reason();
    if reason.count > 0 {
        out.write(" ")!;
        out.write(reason)!;
    }
};

/// What a body is, as a closed set.
pub const MediaType := enum {
    json;
    /// An `.nc` document.
    nya;
    text;
    html;
    css;
    javascript;
    svg;
    png;
    icon;
    woff2;
    ttf;
    manifest;
    xml;
    rss;
    atom;
    markdown;
    form;
    multipart;
    event_stream;
    wasm;
    bytes;
    /// Anything else a peer announced. It is never written.
    other;
};

/// `text/html`.
pub const MediaType.essence := fn(media_type: MediaType) -> String {
    return switch media_type {
        case .json: { "application/json" };
        case .nya: { "application/nya" };
        case .text: { "text/plain" };
        case .html: { "text/html" };
        case .css: { "text/css" };
        case .javascript: { "text/javascript" };
        case .svg: { "image/svg+xml" };
        case .png: { "image/png" };
        case .icon: { "image/vnd.microsoft.icon" };
        case .woff2: { "font/woff2" };
        case .ttf: { "font/ttf" };
        case .manifest: { "application/manifest+json" };
        case .xml: { "application/xml" };
        case .rss: { "application/rss+xml" };
        case .atom: { "application/atom+xml" };
        case .markdown: { "text/markdown" };
        case .form: { "application/x-www-form-urlencoded" };
        case .multipart: { "multipart/form-data" };
        case .event_stream: { "text/event-stream" };
        case .wasm: { "application/wasm" };
        case .bytes, .other: { "application/octet-stream" };
    };
};

/// `text/html; charset=utf-8`, the header as it is written.
pub const MediaType.header := fn(media_type: MediaType) -> String {
    return switch media_type {
        case .nya: { "application/nya; charset=utf-8" };
        case .text: { "text/plain; charset=utf-8" };
        case .html: { "text/html; charset=utf-8" };
        case .css: { "text/css; charset=utf-8" };
        case .javascript: { "text/javascript; charset=utf-8" };
        case .svg: { "image/svg+xml; charset=utf-8" };
        case .xml: { "application/xml; charset=utf-8" };
        case .rss: { "application/rss+xml; charset=utf-8" };
        case .atom: { "application/atom+xml; charset=utf-8" };
        case .markdown: { "text/markdown; charset=utf-8" };
        case _: { media_type.essence() };
    };
};

/// Reads a `Content-Type`, its parameters passed over.
pub const MediaType.of_header := fn(header: String) -> MediaType {
    let (before, _) := text.cut(header, ';').or((header, ""));
    let essence := text.trim(before);
    for media_type in meta.values(MediaType) {
        if text.equal_ignore_ascii_case(media_type.essence(), essence) {
            return *media_type;
        }
    }
    return .other;
};

/// From the end of a file's name, `.none` for one that is not in the list.
pub const MediaType.of_file_name := fn(name: String) -> ?MediaType {
    let dot := text.find_last(name, ".")?;
    return switch name[dot + 1..] {
        case "json", "map": { .json };
        case "nc", "ns": { .nya };
        case "txt": { .text };
        case "html", "htm": { .html };
        case "css": { .css };
        case "js", "mjs": { .javascript };
        case "svg": { .svg };
        case "png": { .png };
        case "ico": { .icon };
        case "woff2": { .woff2 };
        case "ttf": { .ttf };
        case "webmanifest": { .manifest };
        case "xml": { .xml };
        case "rss": { .rss };
        case "atom": { .atom };
        case "md": { .markdown };
        case "wasm": { .wasm };
        case _: { .none };
    };
};

/// Whether compressing it gains anything. An event stream is left out, since a coder holds events back.
pub const MediaType.is_compressible := fn(media_type: MediaType) -> b8 {
    return switch media_type {
        case .png, .woff2, .multipart, .event_stream, .bytes, .other: { false };
        case _: { true };
    };
};

/// How a body may be coded. This module codes none itself: it picks among those a server holds ready.
pub const Encoding := enum {
    identity;
    gzip;
    deflate;
    brotli;
};

pub const Encoding.name := fn(encoding: Encoding) -> String {
    return switch encoding {
        case .identity: { "identity" };
        case .gzip: { "gzip" };
        case .deflate: { "deflate" };
        case .brotli: { "br" };
    };
};

const ENCODINGS_BY_PREFERENCE: Encoding[3] = .{ .brotli, .gzip, .deflate };

/// The one of `available` that `accept`, an `Accept-Encoding`, weighs highest, and `.identity` where it wants none of
/// them.
pub const Encoding.negotiate := fn(accept: ?String, available: Slice(*Encoding)) -> Encoding {
    let .some(header) := accept else {
        return .identity;
    };
    let mut best: Encoding = .identity;
    let mut best_weight: u32 = 0;
    for encoding in ENCODINGS_BY_PREFERENCE {
        let mut is_available := false;
        for one in available {
            is_available = is_available or *one == *encoding;
        }
        let weight := accept_weight(header, encoding.name(), "*");
        if is_available and weight > best_weight {
            best = *encoding;
            best_weight = weight;
        }
    }
    return best;
};

/// How much an `Accept` or `Accept-Encoding` wants `name`, in thousandths. Its own entry counts before `wildcard`'s,
/// and 0 stands for a refusal and for no entry alike.
pub const accept_weight := fn(header: String, name: String, wildcard: String) -> u32 {
    let mut wildcard_weight: u32 = 0;
    for entry in text.split(header, ',') {
        let (before, parameters) := text.cut(entry, ';').or((entry, ""));
        let entry_name := text.trim(before);
        if text.equal_ignore_ascii_case(entry_name, name) {
            return quality_parse(parameters);
        }
        if entry_name == wildcard {
            wildcard_weight = quality_parse(parameters);
        }
    }
    return wildcard_weight;
};

/// The `q` of an entry's parameters in thousandths, 1000 without one and 0 for one that is malformed.
const quality_parse := fn(parameters: String) -> u32 {
    for parameter in text.split(parameters, ';') {
        let .some((name, value)) := text.cut(parameter, '=') else {
            continue;
        };
        if not text.equal_ignore_ascii_case(text.trim(name), "q") {
            continue;
        }
        let digits := text.trim(value).bytes();
        if digits.count == 0 or digits.count > 5 or (digits[0] != '0' and digits[0] != '1') {
            return 0;
        }
        let mut weight: u32 = (digits[0] - '0') * 1000;
        if digits.count > 1 and digits[1] != '.' {
            return 0;
        }
        let mut place: u32 = 100;
        for digit in digits[math.min(2, digits.count)..] {
            if not text.is_digit(*digit) {
                return 0;
            }
            weight += (*digit - '0') * place;
            place /= 10;
        }
        return if weight > 1000 { 0 } else { weight };
    }
    return 1000;
};

/// What a log, a span and `X-Request-Id` call one request, 16 hexadecimal digits. It is a name and never a secret.
pub const RequestId := struct {
    value: u64;
};

/// Drawn from `context.random`, so a simulation repeats it.
pub const RequestId.create := fn() -> RequestId {
    return .{ value = context.random.next(u64) };
};

pub const RequestId.format := fn(id: *RequestId, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{id.value:016x}")!;
};

/// An `Authorization`, a `Cookie`, a token: text nothing prints.
pub const SecretText := crypto.Text;

/// One field of a request found wrong, by its path, `address.city`.
pub const ProblemField := struct {
    field: String;
    message: String;
};

/// The body of every refusal.
pub const Problem := struct {
    status: u16;
    /// The status's name.
    error: String;
    detail: String;
    fields: Slice(*ProblemField) = .{};
};

/// Bytes as text without the check of R-044's `String`, for bytes that were held to ASCII one by one.
pub const ascii := fn(bytes: Slice(*u8)) -> String {
    return String.{ start = bytes.start, count = bytes.count };
};

/// The first `count` bytes of a text that may hold less, on a character's boundary, in `memory`.
pub const kept := fn(memory: *mut arena.Arena, source: String, count: u64) -> Result(String, arena.OutOfMemory) {
    return text.truncate(source, count).copy(memory);
};
