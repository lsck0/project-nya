//! How the client's requests travel: one request to one address and its answer, no redirect and no second try, both of
//! which `std/http/client` decides. `context.http` is the table every one crosses. The program's own is curl, which
//! brings TLS and checks the server's certificate, R-407, and HTTP/2 once it is built with it. `std/http/plain` has the
//! one over `context.network`, for a simulation: curl opens its own sockets, out of a simulated network's sight.
scope transport;

const arena := scope "std/arena";
const c := scope "std/c";
const convert := scope "std/convert";
const curl := scope "curl";
const headers := scope "std/http/headers";
const log := scope "std/log";
const math := scope "std/math";
const message := scope "std/http/message";
const meta := scope "std/meta";
const net := scope "std/net";
const network := scope "std/http/network";
const record := scope "std/sim/record";
const socket := scope "std/os/socket";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const time := scope "std/time";
const url := scope "std/url";
const wire := scope "std/http/wire";

/// The bytes of an answer's headers together. A header past it, or past `HEADERS_MAX`, is dropped and counted: a server
/// that says too much still has a body worth reading.
pub const REPLY_HEAD_BYTES_MAX: u64 = 16384;
/// How many heads of 1xx may stand before the answer. Each is kept until the transfer ends, so without a bound a server
/// that sends nothing else fills the memory.
pub const INFORMATIONAL_MAX: u64 = 8;

/// Which addresses a request may connect to, judged by the address and not by the name, so a name that resolves to
/// another one the second time gains nothing.
pub const Destination := enum {
    /// Public ones alone, for every URL that came from outside the program: a webhook, a link to preview. Else whoever
    /// names the URL reaches what only this machine can reach, the metadata service of its cloud for one.
    public;
    /// Every one, for a URL that the program or its operator wrote.
    any;
};

/// One request, every part of it checked by the client.
pub const Transfer := struct {
    method: message.Method;
    target: url.Url;
    /// The URL as text without its fragment. Its query may hold a token.
    #secret
    target_text: String;
    headers: *headers.Headers;
    /// `.none` sends none. An empty one is sent with the length 0.
    #secret
    body: ?Slice(*u8) = .none;
    /// For all of it, from the lookup to the last byte.
    timeout: time.Duration;
    body_bytes_max: u64;
    destination: Destination;
    /// The PEM certificates to trust instead of the system's.
    authority: ?String = .none;
};

/// How long after its start a transfer reached each point, zero for one it did not pass.
pub const Timing := struct {
    name_found: time.Duration = .{};
    connected: time.Duration = .{};
    /// TLS is through.
    secured: time.Duration = .{};
    first_byte: time.Duration = .{};
    finished: time.Duration = .{};
};

pub const Reply := struct {
    status: message.Status;
    headers: headers.Headers = .{};
    #secret
    body: Slice(*u8) = .{};
    timing: Timing = .{};
    headers_dropped: u64 = 0;
};

pub const Failure := struct {
    /// curl's own code.
    code: s32;
};

pub const Failure.exit_code: u8 = 75;

pub const TransferError := union {
    /// The name has no address.
    unresolved;
    /// Nobody answers there. No byte of the request was sent.
    unreachable;
    timed_out;
    /// The server is not who it says it is, or TLS did not come to stand.
    certificate_refused;
    /// The machine has no certificates to check a server by.
    certificates_missing;
    /// The address is not public.
    destination_refused;
    /// The body is larger than the call takes.
    too_large;
    /// The connection ended before the answer did.
    cut_short;
    /// The answer is no HTTP.
    malformed: wire.Refusal;
    /// This table does not carry the scheme, or the target has no transport.
    unsupported;
    /// The program is replayed, and HTTP is not recorded yet.
    not_recorded;
    failed: Failure;
    out_of_memory;
};

/// What `context.http` holds. `transfer` waits until the answer is whole; the reply is in `memory`. One that injects
/// faults or records forwards to `inner`.
#context.Field.{ name = "http" }
@synchronizes
pub const Transport := struct {
    inner: ?*mut Transport = .none;
    state: ?meta.Any = .none;
    transfer: fn(
        transport: *mut Transport,
        wanted: *Transfer,
        memory: *mut arena.Arena,
    ) -> Result(Reply, TransferError) = curl_transfer;
};

// curl.

/// curl fills its tables without a lock, so it does before `main` starts a second thread.
#program.Startup
const curl_begin := fn() {
    let answer := curl.curl_global_init(curl.CURL_GLOBAL_DEFAULT);
    meta.check(answer == .CURLE_OK, .assert, "curl could not begin");
};

#program.Shutdown
const curl_end := fn() {
    curl.curl_global_cleanup();
};

/// What curl's callbacks fill while a transfer runs.
const Sink := struct {
    memory: *mut arena.Arena;
    body: text.Buffer;
    body_bytes_max: u64;
    /// The answer to a HEAD has the length of a body it does not send.
    is_head: b8;
    reply_headers: headers.Headers = .{};
    heads: u64 = 0;
    head_bytes: u64 = 0;
    headers_dropped: u64 = 0;
    /// Between a status line and the blank line that ends its headers. What comes outside is a trailer.
    in_head: b8 = false;
    is_too_large: b8 = false;
    is_out_of_memory: b8 = false;
    has_too_many_heads: b8 = false;
    /// An address was not public, and no socket was opened for it.
    is_refused: b8 = false;
};

/// `size * count` bytes of the body. Any answer but that number ends the transfer.
@c_export("nya_http_body_receive")
const body_receive := fn(data: *u8, size: u64, count: u64, sink: *mut Sink) -> u64 {
    let bytes: Slice(*u8) = .{ start = data, count = size * count };
    if bytes.count > sink.body_bytes_max - sink.body.count {
        sink.is_too_large = true;
        return 0;
    }
    // The buffer holds bytes here, whatever they spell; nothing reads it as text before it is checked.
    if sink.body.write(message.ascii(bytes)) is .error(_) {
        sink.is_out_of_memory = true;
        return 0;
    }
    return bytes.count;
};

/// One line of a head, its CR LF with it.
@c_export("nya_http_header_receive")
const header_receive := fn(data: *u8, size: u64, count: u64, sink: *mut Sink) -> u64 {
    let bytes: Slice(*u8) = .{ start = data, count = size * count };
    let line := text.strip_suffix(bytes, wire.LINE_END.bytes()).or(bytes);
    if text.starts_with(line, "HTTP/".bytes()) {
        // One before belongs to a 100 or a 103, and only the last head describes the body.
        sink.heads += 1;
        if sink.heads > INFORMATIONAL_MAX + 1 {
            sink.has_too_many_heads = true;
            return 0;
        }
        sink.reply_headers = .{};
        sink.head_bytes = 0;
        sink.in_head = true;
        return bytes.count;
    }
    if line.count == 0 {
        sink.in_head = false;
    }
    if not sink.in_head {
        return bytes.count;
    }
    sink.head_bytes += bytes.count;
    if sink.head_bytes > REPLY_HEAD_BYTES_MAX {
        sink.headers_dropped += 1;
        return bytes.count;
    }
    // curl's own memory ends with the call.
    let .value(kept) := sink.memory.copy(line) else {
        sink.is_out_of_memory = true;
        return 0;
    };
    // A line that is no header is dropped, since what it says cannot be told.
    let is_kept := if let .value(header) := wire.header_read(sink.memory, kept, 0) {
        Sink.length_reserve(sink, &header);
        sink.reply_headers.push(header) is .value(_)
    } else {
        false
    };
    if not is_kept {
        sink.headers_dropped += 1;
    }
    return bytes.count;
};

/// A `Content-Length` within the bound makes the room for the body once, so it does not grow with every 16 KiB curl
/// hands over. A length that is wrong costs nothing: the writes still stop at what arrives, and a refusal here only
/// leaves the body to grow as it would have.
const Sink.length_reserve := fn(sink: *mut Sink, header: *headers.Header) {
    if sink.is_head or not text.equal_ignore_ascii_case(header.name, "content-length") {
        return;
    }
    let .some(length) := wire.digits_parse(header.reveal(), 10, sink.body_bytes_max) else {
        return;
    };
    _ = sink.body.reserve(length);
};

/// Opens the socket for one address of the name, and none for an address that is not public. It is judged here, before
/// the connection: one that was made and then dropped has told whoever chose the URL which ports of the inside are
/// open. curl then tries the name's next address, which comes through here too.
@c_export("nya_http_socket_open")
const socket_open := fn(sink: *mut Sink, _: curl.curlsocktype, address: *mut curl.curl_sockaddr) -> curl.curl_socket_t {
    let encoded := meta.cast(*socket.SocketAddress, &address.addr);
    let peer := socket.address_read(encoded);
    let is_allowed := if let .some(found) := peer { network.is_public(found.host) } else { false };
    if not is_allowed {
        log.warn("http destination refused", .{ address = peer });
        sink.is_refused = true;
        return curl.CURL_SOCKET_BAD;
    }
    return switch socket.stream_open(encoded) {
        case .value(handle): { convert.exact(curl.curl_socket_t, handle) };
        case .error(failure): {
            log.warn("http socket could not be opened", .{ reason = failure });
            curl.CURL_SOCKET_BAD
        };
    };
};

const curl_transfer := fn(
    _: *mut Transport,
    wanted: *Transfer,
    memory: *mut arena.Arena,
) -> Result(Reply, TransferError) {
    if not record.http_allowed() {
        return .error(.not_recorded);
    }
    @trace("http.transfer") {
        let .some(handle) := curl.curl_easy_init() else {
            return .error(.out_of_memory);
        };
        defer curl.curl_easy_cleanup(handle);
        let scratch := arena.scratch(memory);
        let mark := scratch.scope_begin();
        defer scratch.scope_end(mark);

        let mut sink: Sink = .{
            memory,
            body = text.Buffer.create(memory),
            body_bytes_max = wanted.body_bytes_max,
            is_head = wanted.method == .head,
        };
        // A literal is judged before any socket is opened, a name by the address it leads to.
        if wanted.destination == .public and not literal_is_public(wanted.target) {
            return .error(.destination_refused);
        }

        option_set(curl.curl_easy_setopt(handle, .CURLOPT_URL, text.c_string(scratch, wanted.target_text)!))!;
        option_set(curl.curl_easy_setopt(handle, .CURLOPT_PROTOCOLS_STR, text.c_string(scratch, "http,https")!))!;
        // Otherwise `http_proxy` in the environment moves every request, and what is judged is the proxy's address.
        option_set(curl.curl_easy_setopt(handle, .CURLOPT_PROXY, text.c_string(scratch, "")!))!;
        option_set(curl.curl_easy_setopt(handle, .CURLOPT_NOSIGNAL, c_long.(1)))!;
        option_set(curl.curl_easy_setopt(handle, .CURLOPT_TIMEOUT_MS, milliseconds_of(wanted.timeout)))!;

        let body_callback := c.callback(body_receive, context);
        let header_callback := c.callback(header_receive, context);
        let socket_callback := c.callback(socket_open, context);
        option_set(curl.curl_easy_setopt(handle, .CURLOPT_WRITEFUNCTION, body_callback))!;
        option_set(curl.curl_easy_setopt(handle, .CURLOPT_WRITEDATA, &mut sink))!;
        option_set(curl.curl_easy_setopt(handle, .CURLOPT_HEADERFUNCTION, header_callback))!;
        option_set(curl.curl_easy_setopt(handle, .CURLOPT_HEADERDATA, &mut sink))!;
        if wanted.destination == .public {
            option_set(curl.curl_easy_setopt(handle, .CURLOPT_OPENSOCKETFUNCTION, socket_callback))!;
            option_set(curl.curl_easy_setopt(handle, .CURLOPT_OPENSOCKETDATA, &mut sink))!;
        }

        // Nothing here turns the check of a certificate off. A test's server brings its own authority.
        if let .some(authority) := wanted.authority {
            let certificates: curl.curl_blob = .{
                data = authority.bytes().start,
                len = authority.count,
                flags = convert.exact(u32, curl.CURL_BLOB_COPY),
            };
            option_set(curl.curl_easy_setopt(handle, .CURLOPT_CAINFO_BLOB, &certificates))!;
        }

        method_set(handle, wanted, scratch)!;
        let mut lines: ?*mut curl.curl_slist = .none;
        defer curl.curl_slist_free_all(lines);
        let mut has_content_type := false;
        for header in wanted.headers {
            line_add(&mut lines, header_line(scratch, header)!)!;
            has_content_type = has_content_type or text.equal_ignore_ascii_case(header.name, "content-type");
        }
        if wanted.body is .some and not has_content_type {
            // Else curl calls it a form.
            line_add(&mut lines, "Content-Type:")!;
        }
        option_set(curl.curl_easy_setopt(handle, .CURLOPT_HTTPHEADER, lines))!;

        let answer := curl.curl_easy_perform(handle);
        if sink.is_out_of_memory {
            return .error(.out_of_memory);
        }
        if sink.is_too_large {
            return .error(.too_large);
        }
        if sink.has_too_many_heads {
            return .error(.malformed(.{ status = .bad_gateway, rule = .head_too_long, offset = 0 }));
        }
        // Another address of the name may have been public and have answered.
        if sink.is_refused and answer == .CURLE_COULDNT_CONNECT {
            return .error(.destination_refused);
        }
        if answer != .CURLE_OK {
            return .error(curl_failure(answer));
        }
        let mut code: c_long = 0;
        option_set(curl.curl_easy_getinfo(handle, .CURLINFO_RESPONSE_CODE, &mut code))!;
        let .some(status) := convert.checked(u16, code) else {
            return .error(failure_of(.CURLE_WEIRD_SERVER_REPLY));
        };
        return .value(
            .{
                status = message.Status.from_value(status).or(.bad_gateway),
                headers = sink.reply_headers,
                body = sink.body.view().bytes(),
                timing = .{
                    name_found = time_of(handle, .CURLINFO_NAMELOOKUP_TIME_T),
                    connected = time_of(handle, .CURLINFO_CONNECT_TIME_T),
                    secured = time_of(handle, .CURLINFO_APPCONNECT_TIME_T),
                    first_byte = time_of(handle, .CURLINFO_STARTTRANSFER_TIME_T),
                    finished = time_of(handle, .CURLINFO_TOTAL_TIME_T),
                },
                headers_dropped = sink.headers_dropped,
            },
        );
    }
};

/// A name passes: it is judged by the address it leads to.
pub const literal_is_public := fn(target: url.Url) -> b8 {
    let parts := target.parts();
    if parts.host_kind == .name {
        return true;
    }
    return if let .value(host) := net.Host.parse(parts.host) { network.is_public(host) } else { false };
};

/// An option that was refused would leave its default, and curl's defaults follow the environment, so the transfer
/// ends.
const option_set := fn(answer: curl.CURLcode) -> Result(void, TransferError) {
    if answer != .CURLE_OK {
        return .error(curl_failure(answer));
    }
};

/// Zero would be no timeout at all to curl.
const milliseconds_of := fn(duration: time.Duration) -> c_long {
    let milliseconds := math.max(duration.nanoseconds() / 1000000, 1);
    return convert.saturate(c_long, milliseconds);
};

const method_set := fn(
    handle: *mut curl.CURL,
    wanted: *Transfer,
    scratch: *mut arena.Arena,
) -> Result(void, TransferError) {
    if let .some(body) := wanted.body {
        let size := convert.exact(s64, body.count);
        option_set(curl.curl_easy_setopt(handle, .CURLOPT_POSTFIELDSIZE_LARGE, size))!;
        // curl reads none of an empty one, whose address it must not take for a missing body.
        let data := if body.count > 0 { body.start } else { text.c_string(scratch, "")! };
        option_set(curl.curl_easy_setopt(handle, .CURLOPT_POSTFIELDS, data))!;
    }
    if wanted.method == .head {
        // With the name alone curl waits for the body that the length speaks of.
        return option_set(curl.curl_easy_setopt(handle, .CURLOPT_NOBODY, c_long.(1)));
    }
    let name := text.c_string(scratch, wanted.method.name())!;
    return option_set(curl.curl_easy_setopt(handle, .CURLOPT_CUSTOMREQUEST, name));
};

/// `Name: value`. curl takes `Name:` for a wish to leave the header out, and `Name;` for one that is empty.
const header_line := fn(scratch: *mut arena.Arena, header: *headers.Header) -> Result(String, arena.OutOfMemory) {
    let value := header.reveal();
    if value.count == 0 {
        return arena.print(scratch, f"{header.name};");
    }
    return text.join_array(scratch, .{ header.name, value }, ": ");
};

const line_add := fn(lines: *mut ?*mut curl.curl_slist, line: String) -> Result(void, TransferError) {
    let scratch := context.temporary;
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    // curl copies it. On failure the old list stands and is still the caller's to free.
    let .some(grown) := curl.curl_slist_append(*lines, text.c_string(scratch, line)!) else {
        return .error(.out_of_memory);
    };
    *lines = .some(grown);
};

/// curl's times are microseconds since the start.
const time_of := fn(handle: *mut curl.CURL, which: curl.CURLINFO) -> time.Duration {
    let mut microseconds: s64 = 0;
    if curl.curl_easy_getinfo(handle, which, &mut microseconds) != .CURLE_OK {
        return .{};
    }
    return time.microseconds(microseconds);
};

const failure_of := fn(answer: curl.CURLcode) -> TransferError {
    return .failed(.{ code = convert.exact(s32, meta.enum_value(answer)) });
};

const curl_failure := fn(answer: curl.CURLcode) -> TransferError {
    return switch answer {
        case .CURLE_OPERATION_TIMEDOUT: { .timed_out };
        case .CURLE_COULDNT_RESOLVE_HOST: { .unresolved };
        case .CURLE_COULDNT_CONNECT: { .unreachable };
        case .CURLE_OUT_OF_MEMORY: { .out_of_memory };
        case .CURLE_PEER_FAILED_VERIFICATION, .CURLE_SSL_CONNECT_ERROR: { .certificate_refused };
        case .CURLE_SSL_CACERT_BADFILE: { .certificates_missing };
        case .CURLE_UNSUPPORTED_PROTOCOL, .CURLE_NOT_BUILT_IN: { .unsupported };
        case .CURLE_PARTIAL_FILE, .CURLE_GOT_NOTHING, .CURLE_RECV_ERROR, .CURLE_SEND_ERROR: { .cut_short };
        case _: {
            // What curl says of it names no URL.
            let reason := text.from_c(curl.curl_easy_strerror(answer)).or("no text");
            log.warn("curl failed", .{ code = answer, reason });
            failure_of(answer)
        };
    };
};
