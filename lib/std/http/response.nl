//! Answers: a body, headers held to what a header may be, and the head as it goes on the wire. The framing is written
//! here alone, so no handler can state a length that is not the body's.
scope response;

const arena := scope "std/arena";
const cookie := scope "std/http/cookie";
const error := scope "std/error";
const headers := scope "std/http/headers";
const html := scope "std/html";
const io := scope "std/io";
const message := scope "std/http/message";
const meta := scope "std/meta";
const serde := scope "std/serde";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const time := scope "std/time";

/// The bytes a body may have. More is a handler's bug, which pages what it lists.
pub const BODY_BYTES_MAX: u64 = 16777216;

/// What a handler answers with. The status is the handler's own result, so it is not here.
pub const Response := struct {
    memory: *mut arena.Arena;
    /// `.none` without a body.
    media_type: ?message.MediaType = .none;
    headers: headers.Headers = .{};
    /// It may hold a token, so it never prints.
    #secret
    body: Slice(*u8) = .{};
    body_bytes_max: u64 = BODY_BYTES_MAX;
};

pub const ResponseError := union {
    too_large: struct {
        /// For a document the bytes at which writing stopped, not all it would have had.
        size: u64;
        size_max: u64;
    };
    serialize: serde.Error;
    out_of_memory;
};

pub const Response.create := fn(memory: *mut arena.Arena) -> Response {
    return .{ memory };
};

/// Empties it, headers and all, for what answers in a handler's place.
pub const Response.reset := fn(response: *mut Response) {
    response.media_type = .none;
    response.headers = .{};
    response.body = .{};
};

/// A `T` with a `#secret` does not compile without a word on it: `exchange.response.json(&opened, .write)` hands a token
/// to its owner, and `.redact` answers `<redacted>` in its place. The log and `context.live` have the size and the type
/// of a body and nothing else of it.
pub const Response.json := fn(
    response: *mut Response,
    value: *$T,
    $secrets: serde.Secrets = .refused,
) -> Result(void, ResponseError) {
    return response.document(value, .json, secrets);
};

/// `json` as `.ns`.
pub const Response.nya := fn(
    response: *mut Response,
    value: *$T,
    $secrets: serde.Secrets = .refused,
) -> Result(void, ResponseError) {
    return response.document(value, .nya, secrets);
};

/// `value` as JSON or as `.ns`, by `request.accepts_document()` for one that serves both. Writing stops at
/// `body_bytes_max`, so a list nobody paged does not fill the memory first.
pub const Response.document := fn(
    response: *mut Response,
    value: *$T,
    media_type: message.MediaType,
    $secrets: serde.Secrets = .refused,
) -> Result(void, ResponseError)
requires (media_type == .json or media_type == .nya)
{
    @trace("http.serialize") {
        let mut out := text.Buffer.create_capped(response.memory, response.body_bytes_max);
        let written := if media_type == .json {
            serde.json_write(&mut out, value, .{}, secrets)
        } else {
            serde.ns_write(&mut out, value, .{}, secrets)
        };
        // The writer knows a refused write only as memory that ran out.
        if let .some(size) := out.refused_bytes() {
            return .error(.too_large(.{ size, size_max = response.body_bytes_max }));
        }
        if let .error(failure) := written {
            return .error(.serialize(failure));
        }
        return response.view(out.view().bytes(), media_type);
    }
};

/// Only `std/html` makes a `html.Safe`, so a page cannot hold a text nobody escaped.
pub const Response.html := fn(response: *mut Response, page: html.Safe) -> Result(void, ResponseError) {
    return response.bytes(page.view().bytes(), .html);
};

pub const Response.text := fn(response: *mut Response, content: String) -> Result(void, ResponseError) {
    return response.bytes(content.bytes(), .text);
};

/// Copies `content` into the response's memory.
pub const Response.bytes := fn(
    response: *mut Response,
    content: Slice(*u8),
    media_type: message.MediaType,
) -> Result(void, ResponseError) {
    response.size_check(content.count)!;
    return response.view(response.memory.copy(content)!, media_type);
};

/// Takes `content` as it stands. It has to stay until the answer is sent, as a mounted file does.
pub const Response.view := fn(
    response: *mut Response,
    content: Slice(*u8),
    media_type: message.MediaType,
) -> Result(void, ResponseError) {
    response.size_check(content.count)!;
    response.body = content;
    response.media_type = .some(media_type);
};

const Response.size_check := fn(response: *Response, size: u64) -> Result(void, ResponseError) {
    if size > response.body_bytes_max {
        return .error(.too_large(.{ size, size_max = response.body_bytes_max }));
    }
};

/// Puts the header in place of every other of its name.
pub const Response.header_set := fn(
    response: *mut Response,
    name: String,
    value: String,
) -> Result(void, headers.HeaderError) {
    return response.headers.set(response.memory, name, value);
};

/// Puts the header beside those of its name.
pub const Response.header_add := fn(
    response: *mut Response,
    name: String,
    value: String,
) -> Result(void, headers.HeaderError) {
    return response.headers.add(response.memory, name, value);
};

pub const Response.cookie_set := fn(response: *mut Response, set: cookie.Cookie) -> Result(void, cookie.CookieError) {
    let header := set.header(response.memory)!;
    if let .error(failure) := response.headers.push(headers.Header.create("Set-Cookie", header.reveal())) {
        return .error(.header(failure));
    }
};

/// Makes the browser drop a cookie, given with the attributes it was set with.
pub const Response.cookie_clear := fn(response: *mut Response, set: cookie.Cookie) -> Result(void, cookie.CookieError) {
    return response.cookie_set(set.cleared());
};

/// `text/html 1204 bytes`.
pub const Response.format := fn(
    response: *Response,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    if let .some(media_type) := response.media_type {
        out.write(media_type.essence())!;
        out.write(" ")!;
    }
    out.write(f"{response.body.count} bytes")!;
};

/// The headers that tell a browser to be careful, which every answer carries unless the handler set its own. A field is
/// `false` for one that a proxy in front writes, since of two copies a browser picks as it likes.
pub const SecurityHeaders := struct {
    content_security_policy: b8 = true;
    content_type_options: b8 = true;
    referrer_policy: b8 = true;
    opener_policy: b8 = true;
    embedder_policy: b8 = true;
    resource_policy: b8 = true;
    permissions_policy: b8 = true;
    frame_options: b8 = true;
    strict_transport_security: b8 = true;
};

const SecurityHeader := struct {
    field: meta.Field(SecurityHeaders);
    name: String;
    value: String;
};

/// The strictest of each. A page that needs more says so by setting its own.
const SECURITY_HEADERS: SecurityHeader[9] = .{
    .{
        field = .content_security_policy,
        name = "Content-Security-Policy",
        value = "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
    },
    .{ field = .content_type_options, name = "X-Content-Type-Options", value = "nosniff" },
    .{ field = .referrer_policy, name = "Referrer-Policy", value = "no-referrer" },
    .{ field = .opener_policy, name = "Cross-Origin-Opener-Policy", value = "same-origin" },
    .{ field = .embedder_policy, name = "Cross-Origin-Embedder-Policy", value = "require-corp" },
    .{ field = .resource_policy, name = "Cross-Origin-Resource-Policy", value = "same-origin" },
    .{ field = .permissions_policy, name = "Permissions-Policy", value = "geolocation=(), camera=(), microphone=()" },
    .{ field = .frame_options, name = "X-Frame-Options", value = "DENY" },
    .{ field = .strict_transport_security, name = "Strict-Transport-Security", value = "max-age=31536000" },
};

const SecurityHeaders.is_written := fn(security: *SecurityHeaders, field: meta.Field(SecurityHeaders)) -> b8 {
    return switch field {
        case .content_security_policy: { security.content_security_policy };
        case .content_type_options: { security.content_type_options };
        case .referrer_policy: { security.referrer_policy };
        case .opener_policy: { security.opener_policy };
        case .embedder_policy: { security.embedder_policy };
        case .resource_policy: { security.resource_policy };
        case .permissions_policy: { security.permissions_policy };
        case .frame_options: { security.frame_options };
        case .strict_transport_security: { security.strict_transport_security };
    };
};

/// All but those of a comma separated list, `Strict-Transport-Security, X-Frame-Options`, as a configuration names what
/// the proxy writes. A name that is none of them is an error, so a typo cannot leave a header unwritten or doubled.
pub const SecurityHeaders.without := fn(proxy_headers: String) -> Result(SecurityHeaders, union { unknown: String; }) {
    let mut security: SecurityHeaders = .{};
    for part in text.split(proxy_headers, ',') {
        let name := text.trim(part);
        if name.count == 0 {
            continue;
        }
        let mut is_known := false;
        unroll for field in meta.fields(SecurityHeaders) {
            const HEADER := security_header(field.name);
            if text.equal_ignore_ascii_case(HEADER.name, name) {
                meta.field_set(&mut security, field, false);
                is_known = true;
            }
        }
        if not is_known {
            return .error(.unknown(name));
        }
    }
    return .value(security);
};

const security_header := fn(field_name: String) -> SecurityHeader {
    for header in SECURITY_HEADERS {
        if f"{header.field:?}"[1..] == field_name {
            return *header;
        }
    }
    unreachable("each field has its header");
};

pub const HeadOptions := struct {
    status: message.Status;
    /// Whether the server leaves the connection open.
    keeps_alive: b8;
    date: time.Instant;
    /// Sent as `X-Request-Id`, so a user can say which request went wrong.
    id: ?message.RequestId = .none;
    security: SecurityHeaders = .{};
    /// What a 101 switches to and a 426 asks for, `websocket`.
    upgrade: ?String = .none;
};

/// The status line and the headers with the blank line behind them. The body follows unless the request was a HEAD or
/// `Status.has_body` says no.
pub const Response.head := fn(
    response: *Response,
    memory: *mut arena.Arena,
    options: HeadOptions,
) -> Result(String, arena.OutOfMemory)
requires (options.upgrade is .none or options.status == .switching_protocols or options.status == .upgrade_required)
{
    let status := options.status;
    let mut out := text.Buffer.create(memory);
    out.reserve(1024)!;
    // The space stands there even before no reason.
    out.write("HTTP/1.1 ")!;
    number_write(&mut out, status.code(), 10, 1)!;
    out.write(" ")!;
    out.write(status.reason())!;
    out.write("\r\n")!;
    if status.has_body() {
        out.write("Content-Length: ")!;
        number_write(&mut out, response.body.count, 10, 1)!;
        out.write("\r\n")!;
    }
    if let .some(media_type) := response.media_type and media_type != .other {
        field_write(&mut out, "Content-Type", media_type.header())!;
    }
    if let .some(protocol) := options.upgrade {
        let connection := if status == .switching_protocols or options.keeps_alive { "Upgrade" } else { "Upgrade, close" };
        field_write(&mut out, "Connection", connection)!;
        field_write(&mut out, "Upgrade", protocol)!;
    } else {
        field_write(&mut out, "Connection", if options.keeps_alive { "keep-alive" } else { "close" })!;
    }
    field_write(&mut out, "Date", options.date.http_date())!;
    if let .some(id) := options.id {
        out.write("X-Request-Id: ")!;
        number_write(&mut out, id.value, 16, 16)!;
        out.write("\r\n")!;
    }
    for header in SECURITY_HEADERS {
        // A browser takes a 304's headers over the page it kept, whose own policy this would replace.
        let is_kept_page := status == .not_modified and header.field == .content_security_policy;
        // The handler's headers are searched only for a header that would be written.
        if not options.security.is_written(header.field) or is_kept_page {
            continue;
        }
        if response.headers.count_of(header.name) == 0 {
            field_write(&mut out, header.name, header.value)!;
        }
    }
    for header in response.headers {
        field_write(&mut out, header.name, header.reveal())!;
    }
    out.write("\r\n")!;
    return .value(out.view());
};

const DIGITS: String = "0123456789abcdef";

/// `value` in `radix`, at least `width` digits, as `f"{value:0>{width}x}"` writes it but with no string made: the digits
/// are found from the last, then written from the first.
const number_write := fn(out: *mut text.Buffer, value: u64, radix: u64, width: u64) -> Result(void, arena.OutOfMemory) {
    let mut places: u64[20] = .{};
    let mut count: u64 = 0;
    let mut rest := value;
    while rest > 0 or count < width limit iterations 20 {
        places[count] = rest % radix;
        rest /= radix;
        count += 1;
    }
    while count > 0 limit iterations 20 {
        count -= 1;
        out.write(DIGITS[places[count] .. places[count] + 1])!;
    }
};

const field_write := fn(out: *mut text.Buffer, name: String, value: String) -> Result(void, arena.OutOfMemory) {
    out.write(name)!;
    out.write(": ")!;
    out.write(value)!;
    out.write("\r\n")!;
};
