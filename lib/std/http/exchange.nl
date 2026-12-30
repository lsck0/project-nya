//! One request and its answer, what a handler is given.
//!
//! ```nya
//! #http.Route.{ method = .get, path = "/todos/{id}", response = Todo, statuses = .{ .ok, .not_found } }
//! const todo_get := fn(exchange: *mut http.Exchange, id: TodoId) -> Result(http.Status, error.Error) {
//!     let .some(row) := todo_store().todos.find(exchange.memory, id)! else {
//!         return exchange.problem(.not_found, "no todo has that id");
//!     };
//!     let answered := row.as_todo();
//!     exchange.response.json(&answered)!;
//!     return .ok;
//! };
//! ```
scope exchange;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const guard := scope "std/http/guard";
const html := scope "std/html";
const io := scope "std/io";
const live := scope "std/live";
const log := scope "std/log";
const message := scope "std/http/message";
const meta := scope "std/meta";
const net := scope "std/net";
const requests := scope "std/http/request";
const responses := scope "std/http/response";
const text := scope "std/text";
const time := scope "std/time";
const tracing := scope "std/trace";

/// How many wrong fields one answer names, and the bytes kept of a detail.
pub const PROBLEM_FIELDS_MAX: u64 = 16;
pub const PROBLEM_DETAIL_BYTES_MAX: u64 = 256;

/// The exit code of an error that passes by itself, R-242: a lock was held, a disk was full, a service was away.
const TRY_AGAIN_EXIT_CODE: u8 = 75;

/// It lives until its answer is sent.
pub const Exchange := struct {
    request: *requests.Request;
    response: responses.Response;
    /// Reset when the exchange ends.
    memory: *mut arena.Arena;
    id: message.RequestId;
    /// The time of day, read once, so every expiry within one exchange is judged by one time.
    now: time.Instant;
    /// `context.clock.elapsed()` when the request began.
    started: time.Duration;
    /// The path of the route that answers, with its parameters' names, empty before there is one.
    route: String = "";
    /// This request's own span, in the client's trace where it sent a `traceparent`. The server runs the handler `with
    /// context.tracing.parent = .some(exchange.trace)`, so every log record and every call of `std/http`'s client made
    /// for it stands in that trace.
    trace: tracing.Parent;
    /// Who connected, `.none` for a call within the process.
    peer: ?net.Host = .none;
    /// Who asks: the peer, or whom a proxy that is trusted names.
    client: ?net.Host = .none;
    /// Whether the peer is such a proxy.
    is_from_trusted_proxy: b8 = false;
    /// Whether `client` is a trusted proxy too, since none named whom it asks for. It stands for everybody behind it, so
    /// connections and websockets are not counted for it.
    is_client_proxy: b8 = false;
    /// Whether the client spoke TLS, to this server or to such a proxy.
    is_encrypted: b8 = false;
    /// Who is calling, as an id and never a secret, empty while nobody knows.
    subject: String = "";
    /// The number of the session the caller came in by, where there is one. A websocket it opens ends with it.
    session: ?s64 = .none;
    /// Its entry in `context.live`, the default where the server lists none.
    object: live.Object = .{};
    /// The server holds the answer back until this time of `context.clock.elapsed()`.
    release_at: ?time.Duration = .none;
    fields: Slice(*message.ProblemField) = .{};
    /// The room of `PROBLEM_FIELDS_MAX` fields that `field_note` takes at its first call, `fields` its first part.
    fields_room: Slice(*mut message.ProblemField) = .{};
    refusal: ?Refusal = .none;
    attachments: ?*mut Attachment = .none;
    /// What `Services` was attached, which the server sets where it attaches them, so that no call of `guard` walks the
    /// attachments for it. `.none` where a test attached its own, which `attached` then finds.
    services: ?*mut guard.Services = .none;
};

/// The answer `refuse` noted.
const Refusal := struct {
    status: message.Status;
    detail: String;
};

const Attachment := struct {
    value: meta.Any;
    next: ?*mut Attachment;
};

pub const ExchangeOptions := struct {
    request: *requests.Request;
    memory: *mut arena.Arena;
    /// `.none` draws one.
    id: ?message.RequestId = .none;
    peer: ?net.Host = .none;
    client: ?net.Host = .none;
    is_from_trusted_proxy: b8 = false;
    is_client_proxy: b8 = false;
    is_encrypted: b8 = false;
    object: live.Object = .{};
};

pub const Exchange.create := fn(options: ExchangeOptions) -> Exchange {
    // One that is malformed or repeated begins a new trace, as the standard has it.
    let trace := if let .some(header) := options.request.header("traceparent")
        and let .value(caller) := tracing.Parent.parse(header) {
            caller.child()
        } else {
            tracing.Parent.create()
        };
    let id := switch options.id {
        case .some(given): { given };
        case .none: { message.RequestId.create() };
    };
    return .{
        request = options.request,
        response = responses.Response.create(options.memory),
        memory = options.memory,
        id,
        now = context.clock.now(),
        started = context.clock.elapsed(),
        trace,
        peer = options.peer,
        client = options.client,
        is_from_trusted_proxy = options.is_from_trusted_proxy,
        is_client_proxy = options.is_client_proxy,
        is_encrypted = options.is_encrypted,
        object = options.object,
    };
};

pub const Exchange.elapsed := fn(exchange: *Exchange) -> time.Duration {
    return context.clock.elapsed() - exchange.started;
};

/// `GET /todos/{id} 3f2a91c07be4d518`. The route stands for the path, which may hold somebody's id.
pub const Exchange.format := fn(
    exchange: *Exchange,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    out.write(exchange.request.method.name())!;
    out.write(f" {exchange.route} {exchange.id}")!;
};

/// Keeps `value` for the rest of the exchange, in place of one of the same type: who is calling, a session, what a
/// permission was decided from.
pub const Exchange.attach := fn(exchange: *mut Exchange, value: $T) -> Result(*mut T, arena.OutOfMemory) {
    if let .some(held) := exchange.attached(T) {
        *held = value;
        return .value(held);
    }
    let held := exchange.memory.push(T)!;
    *held = value;
    let attachment := exchange.memory.push_uninitialized(Attachment, 1)!;
    attachment[0] = .{ value = meta.any(held), next = exchange.attachments };
    exchange.attachments = .some(&mut attachment[0]);
    return .value(held);
};

/// The value of type `T` that `attach` kept, `.none` where nobody did.
pub const Exchange.attached := fn(exchange: *Exchange, T: type) -> ?*mut T {
    let mut next := exchange.attachments;
    while let .some(attachment) := next limit none {
        // Checked by the first cast, and `attach` made it, so it may be written through.
        if let .some(held) := meta.cast(T, attachment.value) {
            return .some(meta.cast(*mut T, held));
        }
        next = attachment.next;
    }
    return .none;
};

pub const Refused := struct {
    status: message.Status;
};

/// Notes the answer to give and fails with the error that leads to it, for a handler and for a function below one, whose
/// callers pass it on with `!`: `return exchange.refuse(.conflict, "that name is taken");`.
pub const Exchange.refuse := fn(
    exchange: *mut Exchange,
    status: message.Status,
    detail: String,
) -> Result($T, error.Error) {
    return .error(exchange.refusal_note(status, detail));
};

const Exchange.refusal_note := fn(exchange: *mut Exchange, status: message.Status, detail: String) -> union {
    refused: Refused;
} {
    // Cut here and not where it is answered, since it is logged too and may name what the client sent.
    exchange.refusal = .some(.{ status, detail = text.truncate(detail, PROBLEM_DETAIL_BYTES_MAX) });
    return .refused(.{ status });
};

/// The body as a `T`. On failure the answer is noted, so `exchange.body(TodoNew)!` in a handler answers 415 for a type
/// nobody reads and 400 with the field and what was wrong with it for the rest.
pub const Exchange.body := fn(
    exchange: *mut Exchange,
    T: type,
) -> Result(T, union { refused: Refused; out_of_memory; }) {
    @trace("http.decode") {
        return switch exchange.request.read(exchange.memory, T) {
            case .value(value): { .value(value) };
            case .error(.out_of_memory): { .error(.out_of_memory) };
            case .error(.missing): { .error(exchange.refusal_note(.bad_request, "this route needs a body")) };
            case .error(.coded): {
                .error(
                    exchange.refusal_note(.unsupported_media_type, "the body has to come without a Content-Encoding"),
                )
            };
            case .error(.unsupported(_)): {
                .error(
                    exchange.refusal_note(
                        .unsupported_media_type,
                        "the body has to be application/json, application/nya or a form",
                    ),
                )
            };
            case .error(.malformed(wrong)): {
                if wrong.field.count == 0 {
                    .error(exchange.refusal_note(.bad_request, wrong.message))
                } else {
                    exchange.field_note(wrong.field, wrong.message);
                    .error(exchange.refusal_note(.bad_request, f"'{wrong.field}' {wrong.message}"))
                }
            };
        };
    }
};

/// Notes one field as wrong, by its path. What a client sent may stand in neither text.
pub const Exchange.field_note := fn(exchange: *mut Exchange, field: String, message_text: String) {
    if exchange.fields.count == PROBLEM_FIELDS_MAX {
        return;
    }
    // Without memory the field goes unnamed and the refusal stands.
    if exchange.fields_room.count == 0 {
        let .value(room) := exchange.memory.push_uninitialized(message.ProblemField, PROBLEM_FIELDS_MAX) else {
            return;
        };
        exchange.fields_room = room;
    }
    let .value(kept_field) := message.kept(exchange.memory, field, PROBLEM_DETAIL_BYTES_MAX) else {
        return;
    };
    let .value(kept_message) := message.kept(exchange.memory, message_text, PROBLEM_DETAIL_BYTES_MAX) else {
        return;
    };
    exchange.fields_room[exchange.fields.count] = .{ field = kept_field, message = kept_message };
    exchange.fields = exchange.fields_room[0 .. exchange.fields.count + 1];
};

/// Notes `field` as wrong and answers 422 with every field noted so far.
pub const Exchange.invalid := fn(exchange: *mut Exchange, field: String, message_text: String) -> message.Status {
    exchange.field_note(field, message_text);
    // One field stands in the detail too, for a client that reads no further.
    let detail := if exchange.fields.count == 1 {
        f"'{field}' {message_text}"
    } else {
        f"{exchange.fields.count} fields are wrong"
    };
    return exchange.problem(.unprocessable_content, detail);
};

/// Empties the answer for what takes its place. The cookies stay: what the browser was told to keep or to forget holds
/// for the next answer too.
pub const Exchange.restart := fn(exchange: *mut Exchange) {
    let response := &mut exchange.response;
    response.headers.keep_only("set-cookie");
    response.media_type = .none;
    response.body = .{};
};

/// Answers `status` with a problem, as a page where the client is a browser and as JSON otherwise. `detail` is for the
/// client to read. It cannot fail: without memory the status goes out alone.
pub const Exchange.problem := fn(exchange: *mut Exchange, status: message.Status, detail: String) -> message.Status {
    exchange.restart();
    if exchange.problem_write(status, text.truncate(detail, PROBLEM_DETAIL_BYTES_MAX)) is .error(_) {
        exchange.restart();
        log.error("http problem could not be written", .{ status, route = exchange.route, id = exchange.id });
    }
    return status;
};

const Exchange.problem_write := fn(
    exchange: *mut Exchange,
    status: message.Status,
    detail: String,
) -> Result(void, responses.ResponseError) {
    let fields := exchange.fields;
    if not exchange.request.accepts_html() {
        let problem: message.Problem = .{ status = status.code(), error = status.reason(), detail, fields };
        return exchange.response.json(&problem);
    }
    let code := status.code();
    let reason := status.reason();
    let list := html.each(
        fields,
        fn(wrong: *message.ProblemField) -> html.Safe {
            return html"<li><code>{wrong.field}</code> {wrong.message}</li>\n";
        },
    );
    return exchange.response.html(
        html"<!doctype html>\n<meta charset=\"utf-8\">\n<title>{code} {reason}</title>\n<h1>{code} {reason}</h1>\n<p>{detail}</p>\n<ul>\n{list}</ul>\n",
    );
};

/// The answer to a handler's error, for the server: what `refuse` noted, 503 for what passes by itself, 500 for all
/// else. The client is told the status of a 5xx and nothing of what broke, which is in the log.
pub const Exchange.failed := fn(exchange: *mut Exchange, failure: error.Error) -> message.Status {
    if let .some(refusal) := exchange.refusal and failure.name == "refused" {
        log.info(
            "http request refused",
            .{ id = exchange.id, route = exchange.route, status = refusal.status, reason = refusal.detail },
        );
        return exchange.problem(refusal.status, refusal.detail);
    }
    let passes := failure.exit_code == TRY_AGAIN_EXIT_CODE or failure.name == "out_of_memory";
    let status: message.Status = if passes { .service_unavailable } else { .internal_error };
    // What the client sent may still be named among the fields, and none of it caused this.
    exchange.fields = .{};
    context.live.failed(exchange.object, failure.name);
    log.error("http handler failed", .{ id = exchange.id, route = exchange.route, status, reason = failure });
    // The cookies stay here too: the sign-in above may have renewed a session, whose old cookie holds no more. One the
    // broken handler set names at worst what it undid, which nobody knows.
    let answered := exchange.problem(status, status.reason());
    if passes and exchange.response.header_set("Retry-After", "1") is .error(_) {
        log.warn("http answer lacks its Retry-After", .{ id = exchange.id });
    }
    return answered;
};

/// Whether a redirect to `path` stays on this site: one `/` at its start, not two and no `/\`, and no byte that a
/// browser drops or turns before it reads the rest.
pub const path_is_local := fn(path: String) -> b8 {
    let bytes := path.bytes();
    if bytes.count == 0 or bytes[0] != '/' or (bytes.count > 1 and bytes[1] == '/') {
        return false;
    }
    for byte in bytes {
        if *byte <= ' ' or *byte >= 0x7F or *byte == '\\' {
            return false;
        }
    }
    return true;
};

/// Sends the client to a path of this site with a 303, cookies and headers set before going along. One that leads
/// elsewhere is a 400, since a program that redirects to what a request named was handed it by the client.
pub const Exchange.redirect := fn(exchange: *mut Exchange, path: String) -> message.Status {
    if not path_is_local(path) {
        return exchange.problem(.bad_request, "that redirect would leave this site");
    }
    exchange.response.body = .{};
    exchange.response.media_type = .none;
    if let .error(failure) := exchange.response.header_set("Location", path) {
        return exchange.failed(failure);
    }
    return .see_other;
};

/// 200, 206 or 416, as the request's `Range` asks. `content` has to stay until the answer is sent. The `etag` is a
/// strong one, quotes and all, or empty.
pub const Exchange.ranged := fn(
    exchange: *mut Exchange,
    content: Slice(*u8),
    media_type: message.MediaType,
    etag: String,
) -> message.Status {
    return switch exchange.ranged_write(content, media_type, etag) {
        case .value(status): { status };
        case .error(failure): { exchange.failed(failure) };
    };
};

const Exchange.ranged_write := fn(
    exchange: *mut Exchange,
    content: Slice(*u8),
    media_type: message.MediaType,
    etag: String,
) -> Result(message.Status, error.Error) {
    let status: message.Status = switch exchange.request.range(content.count, etag) {
        case .whole: {
            exchange.response.view(content, media_type)!;
            .ok
        };
        case .partial(range): {
            exchange.partial_write(
                content[range.offset .. range.offset + range.size],
                range,
                content.count,
                media_type,
            )!
        };
        case .unsatisfiable: { exchange.range_refuse(content.count)! };
    };
    exchange.response.header_set("Accept-Ranges", "bytes")!;
    return .value(status);
};

/// 206 for `range` of a content of `size` bytes, for a handler that read only `window`, the bytes of the range, once
/// `request.range(size, etag)` said `.partial(range)`. `window` has to stay until the answer is sent.
pub const Exchange.partial := fn(
    exchange: *mut Exchange,
    window: Slice(*u8),
    range: requests.ByteRange,
    size: u64,
    media_type: message.MediaType,
) -> message.Status
requires window.count == range.size and range.offset + range.size <= size
{
    let status := switch exchange.partial_write(window, range, size, media_type) {
        case .value(status): { status };
        case .error(failure): { return exchange.failed(failure); };
    };
    if let .error(failure) := exchange.response.header_set("Accept-Ranges", "bytes") {
        return exchange.failed(failure);
    }
    return status;
};

const Exchange.partial_write := fn(
    exchange: *mut Exchange,
    window: Slice(*u8),
    range: requests.ByteRange,
    size: u64,
    media_type: message.MediaType,
) -> Result(message.Status, error.Error) {
    exchange.response.view(window, media_type)!;
    let end := range.offset + range.size;
    exchange.response.header_set("Content-Range", f"bytes {range.offset}-{end - 1}/{size}")!;
    return .value(.partial_content);
};

/// 416 for a range that starts past the end of `size` bytes. For a handler that knows the size before it has the bytes.
pub const Exchange.range_refuse := fn(exchange: *mut Exchange, size: u64) -> Result(message.Status, error.Error) {
    // The problem empties the answer, so the headers follow it.
    let refused := exchange.problem(.range_not_satisfiable, "the range starts past the end");
    exchange.response.header_set("Content-Range", f"bytes */{size}")!;
    exchange.response.header_set("Accept-Ranges", "bytes")!;
    return .value(refused);
};

/// Holds the answer until `floor` and a random part of `jitter` after the request began, so how long it took tells
/// nobody whether an account exists.
pub const Exchange.pad := fn(exchange: *mut Exchange, floor: time.Duration, jitter: time.Duration) {
    let mut part: time.Duration = .{};
    if jitter.nanoseconds() > 0 {
        // From the system's entropy: whoever can guess the part can take it off again. Without any the floor still
        // hides every branch.
        let mut drawn: u64 = 0;
        if context.entropy.fill(meta.bytes_mut(&mut drawn)) is .value(_) {
            let span := convert.exact(u64, jitter.nanoseconds());
            part = time.nanoseconds(convert.exact(s64, drawn % span));
        }
    }
    let release := exchange.started + floor + part;
    if release > exchange.release_at.or(.{}) {
        exchange.release_at = .some(release);
    }
};
