//! The client's transport over `context.network`, HTTP/1.1 without TLS. A simulation puts it into `context.http`, and a
//! server and its clients then run in one process over one simulated network, clock and seed: whatever `net.Fault` has
//! strikes them, a lookup that fails, a connection refused, reset or cut in the middle of a body, bytes that come one
//! at a time or late.
//!
//! ```nya
//! let mut options: plain.Options = .{ https_in_clear = true };
//! with context.http = plain.transport_create(&options) {
//!     shop_run(testing.source());
//! }
//! ```
scope plain;

const arena := scope "std/arena";
const log := scope "std/log";
const math := scope "std/math";
const message := scope "std/http/message";
const meta := scope "std/meta";
const net := scope "std/net";
const network := scope "std/http/network";
const text := scope "std/text";
const time := scope "std/time";
const transport := scope "std/http/transport";
const wire := scope "std/http/wire";

/// How soon a lookup is first asked whether it is done, and the longest it waits between two questions: the pause doubles
/// each time, so a quick answer is met quickly and a slow one is not asked for a thousand times.
const LOOKUP_PAUSE: time.Duration = time.milliseconds(1);
const LOOKUP_PAUSE_MAX: time.Duration = time.milliseconds(20);
const ADDRESSES_MAX := net.LOOKUP_HOSTS_MAX;
/// How long one address has to itself before the next is tried beside it, RFC 8305's connection attempt delay.
const ATTEMPT_PAUSE: time.Duration = time.milliseconds(250);
const RECEIVE_BYTES_MIN: u64 = 4096;
const INFORMATIONAL_MAX := transport.INFORMATIONAL_MAX;
/// A chunk of an answer may be as small as this on average.
const CHUNK_BYTES_AVERAGE_MIN: u64 = 16;

const TransferError := transport.TransferError;

pub const Options := struct {
    /// Whether an `https` URL travels without its TLS, for a simulated network, whose bytes never leave the process. On
    /// a real one every password goes out readable. Off, such a request fails with `unsupported`.
    https_in_clear: b8 = false;
};

/// The options stay the caller's and outlive the table.
pub const transport_create := fn(options: *Options) -> transport.Transport {
    return .{ state = .some(meta.any(options)), transfer = plain_transfer };
};

/// One transfer under way.
const Exchange := struct {
    wanted: *transport.Transfer;
    memory: *mut arena.Arena;
    started: time.Duration;
    timing: transport.Timing = .{};
};

const Exchange.passed := fn(exchange: *Exchange) -> time.Duration {
    return context.clock.elapsed() - exchange.started;
};

/// What is left of the timeout.
const Exchange.rest := fn(exchange: *Exchange) -> Result(time.Duration, TransferError) {
    let rest := exchange.wanted.timeout - exchange.passed();
    if rest <= time.Duration.{} {
        return .error(.timed_out);
    }
    return .value(rest);
};

const plain_transfer := fn(
    table: *mut transport.Transport,
    wanted: *transport.Transfer,
    memory: *mut arena.Arena,
) -> Result(transport.Reply, TransferError) {
    @trace("http.transfer") {
        let parts := wanted.target.parts();
        if parts.scheme != .http {
            let allows := if let .some(state) := table.state and let .some(options) := meta.cast(Options, state) {
                options.https_in_clear
            } else {
                false
            };
            if parts.scheme != .https or not allows {
                return .error(.unsupported);
            }
        }
        if wanted.destination == .public and not transport.literal_is_public(wanted.target) {
            return .error(.destination_refused);
        }
        let mut exchange: Exchange = .{ wanted, memory, started = context.clock.elapsed() };
        let port := parts.port.or(if parts.scheme == .https { 443 } else { 80 });
        let mut found := meta.zero(net.Address[ADDRESSES_MAX]);
        let found_count := exchange.look_up(parts.host, port, found[..])!;
        exchange.timing.name_found = exchange.passed();
        // Judged before any connection, so not even a port of the inside can be told open from shut.
        let allowed_count := if wanted.destination == .public { public_keep(
            found[..found_count],
        ) } else { found_count };
        if allowed_count == 0 {
            return .error(.destination_refused);
        }
        let mut stream := switch exchange.connect(found[..allowed_count]) {
            case .value(stream): { stream };
            // As with curl: what kept the call from its server may be the address that was not tried.
            case .error(.unreachable): {
                return .error(if allowed_count < found_count { .destination_refused } else { .unreachable });
            };
            case .error(failure): { return .error(failure); };
        };
        defer stream.close();
        exchange.timing.connected = exchange.passed();
        return exchange.talk(&stream);
    }
};

const connect_failure := fn(failure: net.Error) -> TransferError {
    return switch failure {
        case .out_of_memory: { .out_of_memory };
        case .unresolved, .name_invalid: { .unresolved };
        case .unsupported: { .unsupported };
        case .closed, .reset, .refused, .in_use, .denied, .unreachable, .full, .exhausted, .failed(_): { .unreachable };
    };
};

const talk_failure := fn(failure: net.Error) -> TransferError {
    return switch failure {
        case .out_of_memory: { .out_of_memory };
        case .closed,
            .reset,
            .refused,
            .in_use,
            .denied,
            .unreachable,
            .unresolved,
            .name_invalid,
            .full,
            .exhausted,
            .unsupported,
            .failed(_): { .cut_short };
    };
};

/// Writes the addresses of `host` into `found` and returns how many there are, one at least.
const Exchange.look_up := fn(
    exchange: *mut Exchange,
    host: String,
    port: u16,
    found: Slice(*mut net.Address),
) -> Result(u64, TransferError) {
    let mut lookup := net.Lookup.start(host, port).map_error(connect_failure)!;
    defer lookup.close();
    let mut pause := LOOKUP_PAUSE;
    loop limit none {
        if let .some(count) := lookup.poll_all(found).map_error(connect_failure)! {
            return if count > 0 { .value(count) } else { .error(.unresolved) };
        }
        let rest := exchange.rest()!;
        context.clock.sleep(if rest < pause { rest } else { pause });
        pause = if pause + pause < LOOKUP_PAUSE_MAX { pause + pause } else { LOOKUP_PAUSE_MAX };
    }
};

/// Moves the public addresses to the front, their order kept, and returns how many there are.
const public_keep := fn(addresses: Slice(*mut net.Address)) -> u64 {
    let mut public_count: u64 = 0;
    for index in 0 .. addresses.count {
        let address := addresses[index];
        if network.is_public(address.host) {
            addresses[public_count] = address;
            public_count += 1;
        } else {
            log.warn("http destination refused", .{ address });
        }
    }
    return public_count;
};

/// The order to try `addresses` in: the system's, but IPv6 and IPv4 in turn, so that a family without a route costs one
/// try and not one for each of its addresses.
const families_alternate := fn(addresses: Slice(*net.Address)) -> net.Address[ADDRESSES_MAX]
requires addresses.count > 0 and addresses.count <= ADDRESSES_MAX
{
    let first := addresses[0].host.family();
    let mut ordered := meta.zero(net.Address[ADDRESSES_MAX]);
    let mut is_taken: b8[ADDRESSES_MAX] = .{};
    for place in 0 .. addresses.count {
        let wants_first := place % 2 == 0;
        let mut chosen: ?u64 = .none;
        for index in 0 .. addresses.count {
            if is_taken[index] {
                continue;
            }
            if (addresses[index].host.family() == first) == wants_first {
                chosen = .some(index);
                break;
            }
            // Once a family has no more, the other goes on alone.
            chosen = .some(chosen.or(index));
        }
        let .some(index) := chosen else {
            unreachable("there are as many places as addresses");
        };
        is_taken[index] = true;
        ordered[place] = addresses[index];
    }
    return ordered;
};

/// A connection under way, `.none` before it began and after it failed.
const Attempt := struct {
    stream: ?net.Stream = .none;
};

/// The first connection that comes to stand. Each address begins `ATTEMPT_PAUSE` after the one before it, or as soon as
/// one fails, and all of them share what is left of the timeout.
const Exchange.connect := fn(
    exchange: *mut Exchange,
    addresses: Slice(*net.Address),
) -> Result(net.Stream, TransferError) {
    @trace("http.connect") {
        let ordered := families_alternate(addresses);
        let mut attempts: Attempt[ADDRESSES_MAX] = .{};
        // The one that won is taken out before.
        defer attempts_close(attempts[..]);
        let mut begun: u64 = 0;
        let mut under_way: u64 = 0;
        let mut next_at := context.clock.elapsed();
        let mut last_failure: TransferError = .unreachable;
        loop limit none {
            let rest := switch exchange.rest() {
                case .value(rest): { rest };
                case .error(failure): {
                    for index in 0 .. begun {
                        if attempts[index].stream is .some(_) {
                            attempt_log(ordered[index], "no answer in time");
                        }
                    }
                    return .error(failure);
                };
            };
            let now := context.clock.elapsed();
            if begun < addresses.count and (under_way == 0 or now >= next_at) {
                switch net.Stream.connect(ordered[begun], .{ name = "http client" }) {
                    case .value(stream): {
                        attempts[begun].stream = .some(stream);
                        under_way += 1;
                        next_at = now + ATTEMPT_PAUSE;
                    };
                    case .error(failure): {
                        attempt_log(ordered[begun], f"{failure}");
                        last_failure = connect_failure(failure);
                        next_at = now;
                    };
                }
                begun += 1;
                continue;
            }
            if under_way == 0 {
                return .error(last_failure);
            }

            let mut watches := meta.zero(net.Watch[ADDRESSES_MAX]);
            let mut watched: u64 = 0;
            for index in 0 .. begun {
                if let .some(stream) := &attempts[index].stream {
                    watches[watched] = .{ socket = stream.socket, interest = .{ writable = true } };
                    watched += 1;
                }
            }
            let has_next := begun < addresses.count;
            let pause := if has_next and next_at - now < rest { next_at - now } else { rest };
            net.wait(watches[..watched], .some(pause)).map_error(connect_failure)!;

            for index in 0 .. begun {
                let .some(stream) := attempts[index].stream else {
                    continue;
                };
                switch stream.connected() {
                    case .value(true): {
                        attempts[index].stream = .none;
                        return .value(stream);
                    };
                    case .value(false): {};
                    case .error(failure): {
                        attempt_log(ordered[index], f"{failure}");
                        last_failure = connect_failure(failure);
                        let mut failed := stream;
                        failed.close();
                        attempts[index].stream = .none;
                        under_way -= 1;
                        next_at = now;
                    };
                }
            }
        }
    }
};

const attempts_close := fn(attempts: Slice(*mut Attempt)) {
    for index in 0 .. attempts.count {
        if let .some(stream) := &mut attempts[index].stream {
            stream.close();
        }
    }
};

const attempt_log := fn(address: net.Address, reason: String) {
    log.count("http.client.addresses_failed", 1);
    log.warn("http address failed", .{ address, reason });
};

/// The request's head. The connection carries this request alone, so nothing has to be told apart on it afterwards.
const Exchange.head := fn(exchange: *mut Exchange) -> Result(String, arena.OutOfMemory) {
    let wanted := exchange.wanted;
    let parts := wanted.target.parts();
    let mut out := text.Buffer.create(exchange.memory);
    out.write(wanted.method.name())!;
    out.write(" ")!;
    out.write(if parts.path.count > 0 { parts.path } else { "/" })!;
    if let .some(query) := parts.query {
        out.write("?")!;
        out.write(query)!;
    }
    out.write(" HTTP/1.1\r\nHost: ")!;
    out.write(if parts.host_kind == .ipv6 { f"[{parts.host}]" } else { parts.host })!;
    if let .some(port) := parts.port {
        out.write(f":{port}")!;
    }
    out.write("\r\nConnection: close\r\n")!;
    if let .some(body) := wanted.body {
        out.write(f"Content-Length: {body.count}\r\n")!;
    }
    for header in wanted.headers {
        out.write(header.name)!;
        out.write(": ")!;
        out.write(header.reveal())!;
        out.write("\r\n")!;
    }
    out.write("\r\n")!;
    return .value(out.view());
};

/// What has come in, in memory that moves as it grows.
const Received := struct {
    storage: Slice(*mut u8) = .{};
    count: u64 = 0;
};

const Received.room := fn(
    received: *mut Received,
    memory: *mut arena.Arena,
    bytes_max: u64,
) -> Result(Slice(*mut u8), TransferError) {
    if received.count == received.storage.count {
        if received.count >= bytes_max {
            return .error(.too_large);
        }
        received.reserve(memory, math.max(received.count * 2, RECEIVE_BYTES_MIN), bytes_max)!;
    }
    return .value(received.storage[received.count..]);
};

/// Makes room for `total` bytes, no more than `bytes_max`, in one growth. The storage is extended where it stands when it
/// is the last thing the arena gave, and else moved once.
const Received.reserve := fn(
    received: *mut Received,
    memory: *mut arena.Arena,
    total: u64,
    bytes_max: u64,
) -> Result(void, TransferError) {
    let wanted := math.min(total, bytes_max);
    if wanted <= received.storage.count {
        return;
    }
    received.storage = memory.grow(received.storage, received.count, wanted)!;
};

/// Sends the request and reads the answer, both at once: a server may answer, and stop reading, before it has the body.
const Exchange.talk := fn(exchange: *mut Exchange, stream: *net.Stream) -> Result(transport.Reply, TransferError) {
    let wanted := exchange.wanted;
    let head := exchange.head()!.bytes();
    let body := wanted.body.or(.{});
    let sent_max := head.count + body.count;
    let chunks_max := wanted.body_bytes_max / CHUNK_BYTES_AVERAGE_MIN + 1;
    let framing_bytes := chunks_max * (wire.CHUNK_LINE_BYTES_MAX + wire.LINE_END.count);
    let heads_bytes := (INFORMATIONAL_MAX + 1) * transport.REPLY_HEAD_BYTES_MAX;
    let received_max := heads_bytes + wanted.body_bytes_max + framing_bytes;

    let mut sent: u64 = 0;
    let mut is_sending := true;
    let mut received: Received = .{};
    let mut parser: ReplyParser = .{ memory = exchange.memory, method = wanted.method, chunks_max, wanted };
    loop limit none {
        let mut watches: net.Watch[1] = .{
            .{ socket = stream.socket, interest = .{ readable = true, writable = is_sending } },
        };
        net.wait(watches[..], .some(exchange.rest()!)).map_error(talk_failure)!;
        let ready := watches[0].ready;

        if is_sending and ready.writable {
            let part := if sent < head.count { head[sent..] } else { body[(sent - head.count)..] };
            switch stream.send(part) {
                case .value(taken): { sent += taken.or(0); };
                // It may have answered before it closed, so the answer is still read.
                case .error(_): { is_sending = false; };
            }
            is_sending = is_sending and sent < sent_max;
        }
        if not (ready.readable or ready.closed) {
            continue;
        }

        let room := received.room(exchange.memory, received_max)!;
        let mut has_ended := false;
        switch stream.receive(room) {
            case .value(.some(count)): {
                if received.count == 0 {
                    exchange.timing.first_byte = exchange.passed();
                }
                received.count += count;
            };
            case .value(.none): { continue; };
            case .error(.closed): { has_ended = true; };
            case .error(_): { return .error(.cut_short); };
        }
        if let .some(reply) := parser.parse(received.storage[..received.count], has_ended)! {
            exchange.timing.finished = exchange.passed();
            let mut finished := reply;
            finished.timing = exchange.timing;
            return .value(finished);
        }
        if has_ended {
            return .error(.cut_short);
        }
        // Once the head says how long the body is, the room is made in fewer and larger steps than doublings, but never
        // for more than the bytes that came and one growth step: a server that only claims a length costs no more.
        if let .some(total) := parser.reply_bytes_known() {
            let step := math.max(received.count * 2, RECEIVE_BYTES_MIN);
            received.reserve(exchange.memory, math.min(total, received.count + step), received_max)!;
        }
    }
};

/// The bytes the whole answer takes, head and body, where the head says how long the body is.
const ReplyParser.reply_bytes_known := fn(parser: *ReplyParser) -> ?u64 {
    if parser.reply is .none {
        return .none;
    }
    let .length(length) := parser.framing else {
        return .none;
    };
    return .some(parser.start + length);
};

const ReplyFraming := union {
    length: u64;
    chunked: wire.Chunks;
    /// Until the connection ends, as HTTP/1.0 has it.
    connection;
};

/// Reads an answer by the rules that hold for a request.
const ReplyParser := struct {
    memory: *mut arena.Arena;
    wanted: *transport.Transfer;
    method: message.Method;
    chunks_max: u64;
    /// Where the head under way starts, past every 1xx.
    start: u64 = 0;
    position: u64 = 0;
    informational: u64 = 0;
    reply: ?transport.Reply = .none;
    framing: ReplyFraming = .length(0);
};

const kept := fn(result: Result($T, wire.ParseError)) -> Result(T, TransferError) {
    return switch result {
        case .value(value): { .value(value) };
        case .error(.out_of_memory): { .error(.out_of_memory) };
        case .error(.refused(refusal)): {
            log.warn("http answer refused", .{ reason = refusal.rule.text(), offset = refusal.offset });
            .error(if refusal.rule == .body_too_large { .too_large } else { .malformed(refusal) })
        };
    };
};

/// The answer once it is whole, `.none` until then. `bytes` may have moved since the last call.
const ReplyParser.parse := fn(
    parser: *mut ReplyParser,
    bytes: Slice(*u8),
    has_ended: b8,
) -> Result(?transport.Reply, TransferError) {
    while parser.reply is .none limit iterations INFORMATIONAL_MAX + 2 {
        let unread := bytes[parser.start..];
        let found := wire.head_find(unread, &mut parser.position, transport.REPLY_HEAD_BYTES_MAX);
        let .some(head_bytes) := kept(found)! else {
            return .value(.none);
        };
        // Copied, since the headers are views and the buffer moves.
        let head := parser.memory.copy(unread[..head_bytes])!;
        let reply := kept(parser.head_read(head))!;
        parser.start += head_bytes;
        parser.position = 0;
        if reply.status.is_informational() and reply.status != .switching_protocols {
            parser.informational += 1;
            if parser.informational > INFORMATIONAL_MAX {
                return .error(.malformed(.{ status = .bad_gateway, rule = .head_too_long, offset = parser.start }));
            }
            continue;
        }
        parser.reply = .some(reply);
    }
    let .some(reply) := parser.reply else {
        return .value(.none);
    };
    let .some(body) := parser.body_read(bytes, has_ended)! else {
        return .value(.none);
    };
    let mut whole := reply;
    whole.body = body;
    return .value(.some(whole));
};

const ReplyParser.head_read := fn(
    parser: *mut ReplyParser,
    head: Slice(*u8),
) -> Result(transport.Reply, wire.ParseError) {
    let lines := head[..head.count - wire.LINE_END.count];
    let first_end := wire.line_end_find(lines, 0);
    let mut reply: transport.Reply = .{ status = status_read(lines[..first_end])! };
    let mut framed: wire.Framed = .{};
    let mut start := first_end + wire.LINE_END.count;
    while start < lines.count limit iterations lines.count {
        let end := wire.line_end_find(lines, start);
        let header := wire.header_read(parser.memory, lines[start .. end], start)!;
        framed.header_take(&header, start)!;
        if reply.headers.push(header) is .error(_) {
            reply.headers_dropped += 1;
        }
        start = end + wire.LINE_END.count;
    }
    if framed.is_chunked and framed.length is .some {
        return .error(wire.refused(.length_and_chunked, start));
    }
    let body_bytes_max := parser.wanted.body_bytes_max;
    parser.framing = if parser.method == .head or not reply.status.has_body() {
        .length(0)
    } else if framed.is_chunked {
        .chunked(wire.Chunks.create(0, body_bytes_max, parser.chunks_max))
    } else if let .some(length) := framed.length {
        .length(length)
    } else {
        .connection
    };
    return .value(reply);
};

/// `HTTP/1.1 200 OK`. The reason may hold anything or be missing.
const status_read := fn(line: Slice(*u8)) -> Result(message.Status, wire.ParseError) {
    let is_known := text.starts_with(line, "HTTP/1.1 ".bytes()) or text.starts_with(line, "HTTP/1.0 ".bytes());
    let is_ended := line.count == 12 or (line.count > 12 and line[12] == ' ');
    if not is_known or not is_ended {
        return .error(wire.refused(.request_line_malformed, 0));
    }
    let mut code: u16 = 0;
    for digit in line[9 .. 12] {
        if not text.is_digit(*digit) {
            return .error(wire.refused(.request_line_malformed, 9));
        }
        code = code * 10 + (*digit - '0');
    }
    if code < 100 {
        return .error(wire.refused(.request_line_malformed, 9));
    }
    return .value(message.Status.from_value(code).or(.bad_gateway));
};

const ReplyParser.body_read := fn(
    parser: *mut ReplyParser,
    bytes: Slice(*u8),
    has_ended: b8,
) -> Result(?Slice(*u8), TransferError) {
    let unread := bytes[parser.start..];
    switch &mut parser.framing {
        case .length(length): {
            if *length > parser.wanted.body_bytes_max {
                return .error(.too_large);
            }
            return .value(if unread.count >= *length { .some(unread[..*length]) } else { .none });
        };
        case .chunked(chunks): {
            if not kept(chunks.scan(unread))! {
                return .value(.none);
            }
            return .value(.some(kept(chunks.join(parser.memory, unread))!));
        };
        case .connection: {
            if unread.count > parser.wanted.body_bytes_max {
                return .error(.too_large);
            }
            return .value(if has_ended { .some(unread) } else { .none });
        };
    }
};
