//! RFC 6455 without a socket: bytes in, messages out, and the bytes to send back. `std/http/sockets` carries it over a
//! server's connections, and a client or a test drives it by hand.
//!
//! ```nya
//! let mut protocol := websocket.Protocol.create(memory, .{ role = .client })!;
//! protocol.send_text("hello")!;
//! send(protocol.pending());
//! let received := protocol.receive(bytes); // `received.consumed` bytes are done with
//! ```
//!
//! A peer that breaks a rule is told which by the close frame, and the connection ends.
scope websocket;

const arena := scope "std/arena";
const convert := scope "std/convert";
const encoding := scope "std/encoding";
const hash := scope "std/crypto/hash";
const memories := scope "std/memory";
const meta := scope "std/meta";
const text := scope "std/text";

/// The only version there is, `Sec-WebSocket-Version`.
pub const VERSION := "13";

const KEY_BYTES: u64 = 24;
const ACCEPT_SUFFIX := "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// The longest frame header, and the longest payload of a close, a ping or a pong.
pub const HEADER_BYTES_MAX: u64 = 14;
pub const CONTROL_BYTES_MAX: u64 = 125;

/// Kept free of messages at the end of the queue, so that a pong, and after it a close, always finds room.
const CONTROL_FRAME_BYTES: u64 = HEADER_BYTES_MAX + CONTROL_BYTES_MAX;
const QUEUE_RESERVE_BYTES: u64 = CONTROL_FRAME_BYTES * 2;

/// The frames one `receive` reads before it returns, so a peer that sends nothing but pings cannot hold its caller.
const FRAMES_MAX: u64 = 64;

pub const Role := enum {
    /// Masks what it sends and refuses what comes masked.
    client;
    /// The reverse.
    server;
};

pub const Opcode := enum open u8 {
    continuation = 0;
    text = 1;
    binary = 2;
    close = 8;
    ping = 9;
    pong = 10;
};

const Opcode.is_control := fn(opcode: Opcode) -> b8 {
    return meta.enum_value(opcode) >= 8;
};

const Opcode.is_known := fn(opcode: Opcode) -> b8 {
    return switch opcode {
        case .continuation, .text, .binary, .close, .ping, .pong: { true };
        case _: { false };
    };
};

/// Why a connection ended. Open, since a program has 4000 to 4999 for itself.
pub const CloseCode := enum open u16 {
    normal = 1000;
    going_away = 1001;
    protocol_error = 1002;
    /// A kind of message this end does not take.
    unsupported = 1003;
    /// The peer's close frame named none. Never sent.
    unstated = 1005;
    /// No close frame came at all. Never sent.
    abnormal = 1006;
    /// Text that is no UTF-8.
    invalid_text = 1007;
    policy = 1008;
    too_big = 1009;
    extension_missing = 1010;
    internal_error = 1011;
    restarting = 1012;
    try_later = 1013;
    bad_gateway = 1014;
};

/// Whether the code may stand in a close frame.
pub const CloseCode.is_sendable := fn(code: CloseCode) -> b8 {
    let number := meta.enum_value(code);
    let is_named := number >= 1000 and number <= 1014 and number != 1004 and number != 1005 and number != 1006;
    return is_named or (number >= 3000 and number <= 4999);
};

pub const Limits := struct {
    /// One message, its fragments together. Text and bytes past it end the connection with `.too_big`.
    message_bytes_max: u64 = 65536;
    /// Each fragment costs a frame of work whatever it holds.
    fragments_max: u64 = 64;
    /// What waits to be sent, frame headers included.
    queue_bytes_max: u64 = 262144;
};

pub const Message := union {
    text: String;
    bytes: Slice(*u8);
};

pub const Event := union {
    /// It stands until the next `receive`.
    message: Message;
    /// The connection is over once `pending` is sent.
    closed: CloseCode;
};

pub const Received := struct {
    /// How many of the bytes are done with. The rest come again, with more behind them.
    consumed: u64;
    event: ?Event;
};

pub const SendError := union {
    /// A close was sent or received.
    closed;
    too_long;
    /// The peer reads slower than it is sent to.
    full;
};

@opaque
pub const Protocol := struct {
    role: Role;
    limits: Limits;
    /// The fragments of the message that is coming in.
    message: Slice(*mut u8);
    message_bytes: u64 = 0;
    message_opcode: Opcode = .continuation;
    fragments: u64 = 0;
    queue: Slice(*mut u8);
    queue_start: u64 = 0;
    queue_end: u64 = 0;
    is_close_sent: b8 = false;
    closed: ?CloseCode = .none;
};

pub const Protocol.create := fn(
    memory: *mut arena.Arena,
    options: struct { role: Role; limits: Limits = .{}; },
    site: meta.Location = meta.caller(),
) -> Result(Protocol, arena.OutOfMemory)
requires options.limits.queue_bytes_max >= options.limits.message_bytes_max + HEADER_BYTES_MAX + QUEUE_RESERVE_BYTES
{
    let limits := options.limits;
    let message := memory.push_uninitialized(u8, limits.message_bytes_max, site)!;
    // Twice the bound, so that what waits moves to the front once in as many bytes and not for each frame.
    let queue := memory.push_uninitialized(u8, limits.queue_bytes_max * 2, site)!;
    return .value(.{ role = options.role, limits, message, queue });
};

/// The bytes a buffer in front of `receive` has to hold so that every allowed frame fits.
pub const Limits.frame_bytes_max := fn(limits: Limits) -> u64 {
    return limits.message_bytes_max + HEADER_BYTES_MAX;
};

pub const Protocol.is_closed := fn(protocol: *Protocol) -> b8 {
    return protocol.closed is .some(_);
};

/// Why it ended, `.none` while it has not.
pub const Protocol.close_code := fn(protocol: *Protocol) -> ?CloseCode {
    return protocol.closed;
};

// Receiving.

const Frame := struct {
    is_final: b8;
    opcode: Opcode;
    mask: ?u8[4];
    header_bytes: u64;
    payload_bytes: u64;
};

const FrameRefusal := struct {
    code: CloseCode;
    reason: String;
};

/// Reads frames until a message or the end is there, answering pings and the peer's close on the way.
pub const Protocol.receive := fn(protocol: *mut Protocol, bytes: Slice(*u8)) -> Received {
    let mut consumed: u64 = 0;
    for _ in 0 .. FRAMES_MAX {
        if protocol.is_closed() {
            // Whatever follows a close is nobody's.
            return .{ consumed = bytes.count, event = .none };
        }
        let rest := bytes[consumed..];
        let frame := switch protocol.frame_read(rest) {
            case .value(.some(frame)): { frame };
            case .value(.none): {
                return .{ consumed, event = .none };
            };
            case .error(refusal): {
                return .{ consumed = bytes.count, event = .some(protocol.fail(refusal.code, refusal.reason)) };
            };
        };
        let payload := rest[frame.header_bytes .. frame.header_bytes + frame.payload_bytes];
        consumed += frame.header_bytes + frame.payload_bytes;
        let event := if frame.opcode.is_control() {
            protocol.control_take(&frame, payload)
        } else {
            protocol.data_take(&frame, payload)
        };
        if event is .some(_) {
            return .{ consumed, event };
        }
    }
    return .{ consumed, event = .none };
};

/// The frame `bytes` starts with, `.none` until all of it is in. What its first bytes already forbid is refused before
/// the rest is waited for.
const Protocol.frame_read := fn(protocol: *Protocol, bytes: Slice(*u8)) -> Result(?Frame, FrameRefusal) {
    if bytes.count < 2 {
        return .value(.none);
    }
    let is_final := (bytes[0] & 0x80) != 0;
    let opcode := Opcode.from_value(bytes[0] & 0x0F).or(.continuation);
    let is_masked := (bytes[1] & 0x80) != 0;
    let short := convert.exact(u64, bytes[1] & 0x7F);
    if (bytes[0] & 0x70) != 0 {
        return refused("a reserved bit is set and no extension was agreed on");
    }
    if not opcode.is_known() {
        return refused("the frame is of no known kind");
    }
    if is_masked != (protocol.role == .server) {
        return refused(if is_masked { "a server masks nothing" } else { "a client masks every frame" });
    }
    if opcode.is_control() and (not is_final or short > CONTROL_BYTES_MAX) {
        return refused("a control frame is whole and has at most 125 bytes");
    }

    let length_bytes: u64 = switch short {
        case 126: { 2 };
        case 127: { 8 };
        case _: { 0 };
    };
    if bytes.count < 2 + length_bytes {
        return .value(.none);
    }
    let mut payload_bytes: u64 = if length_bytes == 0 { short } else { 0 };
    for byte in bytes[2 .. 2 + length_bytes] {
        payload_bytes = (payload_bytes << 8) | convert.exact(u64, *byte);
    }
    if (length_bytes == 2 and payload_bytes < 126) or (length_bytes == 8 and payload_bytes < 65536) {
        return refused("a length is written in its shortest form");
    }
    if payload_bytes >> 63 != 0 {
        return refused("a length has its highest bit clear");
    }
    if not opcode.is_control() and payload_bytes > protocol.limits.message_bytes_max - protocol.message_bytes {
        return .error(.{ code = .too_big, reason = "the message is too long" });
    }

    let header_bytes := 2 + length_bytes + (if is_masked { 4 } else { 0 });
    if bytes.count < header_bytes or bytes.count - header_bytes < payload_bytes {
        return .value(.none);
    }
    let mask: ?u8[4] = if is_masked {
        let start := 2 + length_bytes;
        .some(.{ bytes[start], bytes[start + 1], bytes[start + 2], bytes[start + 3] })
    } else {
        .none
    };
    return .value(.some(.{ is_final, opcode, mask, header_bytes, payload_bytes }));
};

const refused := fn(reason: String) -> Result(?Frame, FrameRefusal) {
    return .error(.{ code = .protocol_error, reason });
};

const unmask := fn(target: Slice(*mut u8), payload: Slice(*u8), mask: ?u8[4]) {
    let .some(key) := mask else {
        memories.copy(target, payload);
        return;
    };
    // The key written twice makes a word that meets eight bytes of payload at a time: each word starts at a multiple of
    // eight bytes into the payload, where the key begins again.
    let key_twice: u8[8] = .{ key[0], key[1], key[2], key[3], key[0], key[1], key[2], key[3] };
    let mut key_word: u64 = 0;
    memories.copy(meta.bytes_mut(&mut key_word)[0 .. 8], key_twice[..]);
    let mut done: u64 = 0;
    while payload.count - done >= 8 limit none {
        let mut word: u64 = 0;
        memories.copy(meta.bytes_mut(&mut word)[0 .. 8], payload[done .. done + 8]);
        word ^= key_word;
        memories.copy(target[done .. done + 8], meta.bytes(&word)[0 .. 8]);
        done += 8;
    }
    for index in done .. payload.count {
        target[index] = payload[index] ^ key[index % 4];
    }
};

const Protocol.data_take := fn(protocol: *mut Protocol, frame: *Frame, payload: Slice(*u8)) -> ?Event {
    let continues := frame.opcode == .continuation;
    if continues != (protocol.fragments > 0) {
        let reason := if continues { "nothing is there to continue" } else { "the message before it is not over" };
        return .some(protocol.fail(.protocol_error, reason));
    }
    if not continues {
        protocol.message_opcode = frame.opcode;
    }
    protocol.fragments += 1;
    if protocol.fragments > protocol.limits.fragments_max {
        return .some(protocol.fail(.policy, "the message comes in too many fragments"));
    }
    let end := protocol.message_bytes + payload.count;
    unmask(protocol.message[protocol.message_bytes .. end], payload, frame.mask);
    protocol.message_bytes = end;
    if not frame.is_final {
        return .none;
    }

    let whole := protocol.message[0 .. end];
    protocol.message_bytes = 0;
    protocol.fragments = 0;
    if protocol.message_opcode == .binary {
        return .some(.message(.bytes(whole)));
    }
    return switch text.from_utf8(whole) {
        case .value(words): { .some(.message(.text(words))) };
        case .error(_): { .some(protocol.fail(.invalid_text, "the text is no UTF-8")) };
    };
};

const Protocol.control_take := fn(protocol: *mut Protocol, frame: *Frame, payload: Slice(*u8)) -> ?Event {
    let mut storage: u8[CONTROL_BYTES_MAX] = .{};
    let plain := storage[0 .. payload.count];
    unmask(plain, payload, frame.mask);
    if frame.opcode == .ping {
        // Without room the peer reads nothing, and what it reads next need not be this.
        if protocol.queue_room() >= CONTROL_FRAME_BYTES * 2 {
            protocol.frame_write(.pong, plain);
        }
        return .none;
    }
    if frame.opcode == .pong {
        return .none;
    }

    if plain.count == 0 {
        return .some(protocol.closed_by_peer(.unstated));
    }
    if plain.count == 1 {
        return .some(protocol.fail(.protocol_error, "a close code has two bytes"));
    }
    let code := CloseCode.from_value((convert.exact(u16, plain[0]) << 8) | convert.exact(u16, plain[1])).or(
        .protocol_error,
    );
    if not code.is_sendable() {
        return .some(protocol.fail(.protocol_error, "that close code is never sent"));
    }
    if text.from_utf8(plain[2..]) is .error(_) {
        return .some(protocol.fail(.invalid_text, "the reason is no UTF-8"));
    }
    return .some(protocol.closed_by_peer(code));
};

/// Answers the peer's close with its own code, once.
const Protocol.closed_by_peer := fn(protocol: *mut Protocol, code: CloseCode) -> Event {
    if not protocol.is_close_sent {
        protocol.close_write(if code.is_sendable() { code } else { .normal }, "");
    }
    protocol.closed = .some(code);
    return .closed(code);
};

const Protocol.fail := fn(protocol: *mut Protocol, code: CloseCode, reason: String) -> Event {
    if not protocol.is_close_sent {
        protocol.close_write(code, reason);
    }
    protocol.closed = .some(code);
    return .closed(code);
};

// Sending.

/// The bytes to send next. `sent` says how many of them went.
pub const Protocol.pending := fn(protocol: *Protocol) -> Slice(*u8) {
    return protocol.queue[protocol.queue_start .. protocol.queue_end];
};

pub const Protocol.sent := fn(protocol: *mut Protocol, count: u64)
requires count <= protocol.queue_end - protocol.queue_start
{
    protocol.queue_start += count;
    if protocol.queue_start == protocol.queue_end {
        protocol.queue_start = 0;
        protocol.queue_end = 0;
    }
};

/// Queues one message whole or not at all.
pub const Protocol.send := fn(protocol: *mut Protocol, message: Message) -> Result(void, SendError) {
    return switch message {
        case .text(words): { protocol.data_write(.text, words.bytes()) };
        case .bytes(bytes): { protocol.data_write(.binary, bytes) };
    };
};

pub const Protocol.send_text := fn(protocol: *mut Protocol, words: String) -> Result(void, SendError) {
    return protocol.send(.text(words));
};

/// `prefix` and `words` as one text message, written into the frame one after the other: no string is made of the two.
pub const Protocol.send_text_prefixed := fn(
    protocol: *mut Protocol,
    prefix: String,
    words: String,
) -> Result(void, SendError) {
    return protocol.data_parts_write(.text, prefix.bytes(), words.bytes());
};

/// Asks the peer for a pong, which a quiet connection does to find out whether anyone is there.
pub const Protocol.ping := fn(protocol: *mut Protocol) {
    if not protocol.is_close_sent and protocol.queue_room() >= CONTROL_FRAME_BYTES * 2 {
        protocol.frame_write(.ping, .{});
    }
};

/// Says goodbye after what is queued. It is over when the peer's own close comes. A reason is cut to what a frame holds.
pub const Protocol.close := fn(protocol: *mut Protocol, code: CloseCode, reason: String = "")
requires code.is_sendable()
{
    if not protocol.is_close_sent and not protocol.is_closed() {
        protocol.close_write(code, reason);
    }
};

/// Every other frame leaves room for this one, so it always fits.
const Protocol.close_write := fn(protocol: *mut Protocol, code: CloseCode, reason: String) {
    let number := meta.enum_value(code);
    let words := text.truncate(reason, CONTROL_BYTES_MAX - 2).bytes();
    let mut payload: u8[CONTROL_BYTES_MAX] = .{};
    payload[0] = convert.truncate(u8, number >> 8);
    payload[1] = convert.truncate(u8, number);
    memories.copy(payload[2 .. 2 + words.count], words);
    protocol.frame_write(.close, payload[0 .. 2 + words.count]);
    protocol.is_close_sent = true;
};

const Protocol.data_write := fn(
    protocol: *mut Protocol,
    opcode: Opcode,
    payload: Slice(*u8),
) -> Result(void, SendError) {
    return protocol.data_parts_write(opcode, .{}, payload);
};

/// The payload is `prefix` and then `payload`.
const Protocol.data_parts_write := fn(
    protocol: *mut Protocol,
    opcode: Opcode,
    prefix: Slice(*u8),
    payload: Slice(*u8),
) -> Result(void, SendError) {
    if protocol.is_close_sent or protocol.is_closed() {
        return .error(.closed);
    }
    let bytes := prefix.count + payload.count;
    if bytes > protocol.limits.message_bytes_max {
        return .error(.too_long);
    }
    if protocol.queue_room() < HEADER_BYTES_MAX + bytes + QUEUE_RESERVE_BYTES {
        return .error(.full);
    }
    protocol.frame_parts_write(opcode, prefix, payload);
};

const Protocol.queue_room := fn(protocol: *Protocol) -> u64 {
    return protocol.limits.queue_bytes_max - (protocol.queue_end - protocol.queue_start);
};

/// Writes one whole frame, for which the caller found the room.
const Protocol.frame_write := fn(protocol: *mut Protocol, opcode: Opcode, payload: Slice(*u8)) {
    protocol.frame_parts_write(opcode, .{}, payload);
};

/// The same for a payload that is two pieces, the second masked as the continuation of the first.
const Protocol.frame_parts_write := fn(
    protocol: *mut Protocol,
    opcode: Opcode,
    prefix: Slice(*u8),
    payload: Slice(*u8),
) {
    let bytes := prefix.count + payload.count;
    if protocol.queue.count - protocol.queue_end < HEADER_BYTES_MAX + bytes {
        memories.move(protocol.queue, protocol.queue_start .. protocol.queue_end, 0);
        protocol.queue_end -= protocol.queue_start;
        protocol.queue_start = 0;
    }
    let is_masked := protocol.role == .client;
    let mask_bit: u8 = if is_masked { 0x80 } else { 0 };
    let length_bytes: u64 = if bytes < 126 { 0 } else if bytes < 65536 { 2 } else { 8 };
    let short: u8 = switch length_bytes {
        case 0: { convert.exact(u8, bytes) };
        case 2: { 126 };
        case _: { 127 };
    };
    protocol.byte_write(0x80 | meta.enum_value(opcode));
    protocol.byte_write(mask_bit | short);
    for index in 0 .. length_bytes {
        protocol.byte_write(convert.truncate(u8, bytes >> (length_bytes - 1 - index) * 8));
    }

    let mut mask: ?u8[4] = .none;
    if is_masked {
        // Nobody may guess it, or a page's script could choose the bytes a proxy on the way sees.
        let mut key: u8[4] = .{};
        if context.entropy.fill(key[..]) is .error(_) {
            meta.trap(.assert, "the system gives no entropy to mask a frame with");
        }
        for byte in key[..] {
            protocol.byte_write(*byte);
        }
        mask = .some(key);
    }
    let start := protocol.queue_end;
    unmask(protocol.queue[start .. start + prefix.count], prefix, mask);
    unmask(protocol.queue[start + prefix.count .. start + bytes], payload, mask_shift(mask, prefix.count));
    protocol.queue_end += bytes;
};

/// The key as it meets a byte that stands `bytes` into the payload: its first byte is the one that byte meets.
const mask_shift := fn(mask: ?u8[4], bytes: u64) -> ?u8[4] {
    let .some(key) := mask else {
        return .none;
    };
    let shift := bytes % 4;
    return .some(.{ key[shift], key[(shift + 1) % 4], key[(shift + 2) % 4], key[(shift + 3) % 4] });
};

const Protocol.byte_write := fn(protocol: *mut Protocol, byte: u8) {
    protocol.queue[protocol.queue_end] = byte;
    protocol.queue_end += 1;
};

// The handshake.

/// `Sec-WebSocket-Accept` for a client's `Sec-WebSocket-Key`, `.none` for one that is not 16 bytes in base64.
pub const accept_of := fn(memory: *mut arena.Arena, key: String) -> Result(?String, arena.OutOfMemory) {
    if key.count != KEY_BYTES {
        return .value(.none);
    }
    let .value(decoded) := encoding.base64_decode(memory, key) else {
        return .value(.none);
    };
    if decoded.count != 16 {
        return .value(.none);
    }
    let digest := hash.websocket_sha1(f"{key}{ACCEPT_SUFFIX}".bytes());
    return .value(.some(encoding.base64_encode(memory, digest.bytes[..])!));
};
