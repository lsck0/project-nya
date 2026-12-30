//! The console of a running program over a local socket, for another program of the same user: `nya`, a script, the bridge
//! that lets an agent in. Nothing listens until the program opens a `Server`.
//!
//! The socket is the user's own, and beside that a peer shows the token the server wrote into a file that only the user
//! reads. One that shows another, or none in time, is cut off and logged. What a peer may then do is what the program
//! gave: by default it looks and changes nothing.
//!
//! A message is a frame of `std/platform/interprocess`. The first holds the token's 64 characters alone, and each after it
//! one JSON object, `Request` or `Reply`. An answer longer than a frame comes in parts, up to `ANSWER_BYTES_MAX`. What the
//! console says on its own is at most `console.Notice` long, and ends there.
//!
//! No peer takes another's room: each has places of its own for its requests, one past them is answered `refused`, and one
//! that does not read is cut off. While strangers hold the connections, the oldest of them goes for each that comes.
scope control;

const arena := scope "std/arena";
const console := scope "std/console";
const crypto := scope "std/crypto";
const error := scope "std/error";
const file := scope "std/file";
const interprocess := scope "std/platform/interprocess";
const iter := scope "std/iter";
const live := scope "std/live";
const log := scope "std/log";
const memory := scope "std/memory";
const meta := scope "std/meta";
const paths := scope "std/path";
const serde := scope "std/serde";
const text := scope "std/text";
const time := scope "std/time";

pub const VERSION: u32 = 2;

/// Answers of one peer that wait or are being sent.
pub const PENDING_PER_PEER: u64 = 8;
pub const PENDING_MAX: u64 = PENDING_PER_PEER * interprocess.CONNECTIONS_MAX;
/// What a client puts together of the parts of one answer.
pub const ANSWER_BYTES_MAX: u64 = 67108864;
/// What one tick takes from the socket, so that a peer that never stops cannot hold up the program.
const EVENTS_PER_TICK_MAX: u64 = 64;
/// Of an answer in one part to start with: what a frame takes, less the rest of a reply, which is short. JSON writes a
/// byte as six at the worst, so a part whose escapes do not fit is cut in half, and the cut stays for the answer.
const PART_BYTES: u64 = interprocess.FRAME_BYTES_MAX - 128;
/// The shortest cut. A reply that does not fit below it holds more than text, and fits no frame.
const PART_BYTES_MIN: u64 = 64;
/// Of one answer in one tick, so that a long one does not hold up the program.
const PART_BYTES_PER_TICK_MAX: u64 = 1048576;
/// Of parts in one tick, which only parts that are cut again and again come near.
const PARTS_PER_TICK_MAX: u64 = 1024;
const NOTICES_PER_TICK_MAX: u64 = 64;
const HELLO_WITHIN: time.Duration = time.seconds(5);
/// How long what is queued for a peer may stand without a byte of it taken.
const READS_WITHIN: time.Duration = time.seconds(10);
const TOKEN_BYTES: u64 = 32;
/// Hexadecimal.
const TOKEN_CHARACTERS: u64 = TOKEN_BYTES * 2;
/// Two frames: one that is not whole yet, and what the socket gives at once.
const GATHERED_BYTES: u64 = interprocess.BUFFER_BYTES * 2;

pub const Operation := enum u8 {
    /// The first message after the token, with the version and the peer's name.
    hello;
    /// Runs `line`.
    run;
    /// Runs the command `name` with `arguments`.
    call;
    /// Lists the commands this peer may run, as JSON in `data`.
    tools;
    /// What `line` may go on with, as JSON in `data`.
    hint;
    /// Sends what the console says on its own from now on, or no longer.
    listen;
    /// Gives up the answer of the request `target`, and cancels its command if it holds.
    cancel;
};

pub const Request := struct {
    /// The peer's own number for it, which the reply names. From 1.
    id: u64 = 0;
    operation: Operation = .hello;
    version: u32 = VERSION;
    line: String = "";
    /// Of a command, and in a hello what the peer calls itself, for the log.
    name: String = "";
    arguments: serde.Raw = .{ text = "{}" };
    is_on: b8 = true;
    target: u64 = 0;
};

pub const Reply := struct {
    /// 0 for what the console says on its own.
    id: u64 = 0;
    /// A `console.Status`; `unknown` for a command that is none or not this peer's, `refused` for another request that was
    /// not taken; `notice` for what the console says; or `other_version`, whose text is the server's.
    status: String = "";
    /// A part of the text, and of the JSON behind it. Between the parts of one answer only whole replies come.
    text: String = "";
    data: String = "";
    /// In the last part alone, which then holds nothing beside them.
    attachments: Slice(*console.Attachment) = .{};
    is_last: b8 = true;
};

const SERVER: live.Kind = .{
    name = "control server",
    numbers = .{ .{ name = "peers" }, .{ name = "pending" }, .{ name = "requests" }, .{ name = "refused" } },
};

const PEERS := 0;
const PENDING := 1;
const REQUESTS := 2;
const REFUSED := 3;

pub const ServerOptions := struct {
    /// The socket's name, unique for the user: the program's.
    name: String;
    /// Where the token file goes, the user's state directory for `name` where it is empty.
    directory: String = "";
    /// What a peer may do, and at most.
    role: console.Role = .operator;
    effect_most: console.Effect = .reads;
    /// Of an answer the server gives itself: the tools, a hint. Reserved for each of `PENDING_MAX`.
    answer_bytes_max: u64 = 1048576;
    memory: *mut arena.Arena = context.allocator;
};

const Peer := struct {
    peer: interprocess.Peer = .{};
    is_taken: b8 = false;
    /// It showed the token.
    is_known: b8 = false;
    /// It said hello in this version, after which its requests are taken.
    is_greeted: b8 = false;
    connected: time.Duration = .{};
    /// When it last asked for something.
    asked: time.Duration = .{};
    /// What was queued for it at the last look, and when some of that was last taken.
    queued: u64 = 0;
    took: time.Duration = .{};
    gathered: u8[GATHERED_BYTES] = .{};
    count: u64 = 0;
    name: u8[64] = .{};
    name_count: u64 = 0;
    is_listening: b8 = false;
    notice_next: u64 = 0;
    /// The answer whose parts are under way, `PENDING_MAX` for none.
    sending: u64 = PENDING_MAX;
};

const Peer.name_text := fn(peer: *Peer) -> String {
    return .{ start = &peer.name[0], count = peer.name_count };
};

const Pending := struct {
    is_taken: b8 = false;
    peer: interprocess.Peer = .{};
    id: u64 = 0;
    /// A part of it, as a rule its files, fits no frame, so the answer ends as failed and without them.
    is_too_long: b8 = false;
    /// `.none` for what the server answers itself, whose text stands in `memory`.
    ticket: ?console.Ticket = .none;
    memory: arena.Arena;
    status: String = "";
    text: String = "";
    data: String = "";
    text_sent: u64 = 0;
    data_sent: u64 = 0;
    /// How many bytes of text and data a part takes at most, halved for each part that did not fit its frame.
    part_bytes: u64 = PART_BYTES;
};

pub const Server := struct {
    shell: console.Console;
    options: ServerOptions;
    listener: interprocess.Listener;
    token: crypto.Secret(TOKEN_BYTES);
    token_path: String;
    peers: Slice(*mut Peer);
    pending: Slice(*mut Pending);
    object: live.Object;
};

/// Opens the socket and writes the token's file. `Server.tick` stands beside `Console.tick`, on the same thread.
pub const Server.open := fn(
    shell: console.Console,
    options: ServerOptions,
    site: meta.Location = meta.caller(),
) -> Result(Server, error.Error) {
    let held := options.memory;
    let peers := held.push_slice(Peer, interprocess.CONNECTIONS_MAX)!;
    let pending := held.push_slice(Pending, PENDING_MAX)!;
    let mut made: u64 = 0;
    defer(.error) {
        for one in pending[..made] {
            one.memory.destroy();
        }
    }
    for one in pending {
        *one = .{
            memory = arena.Arena.create(.{ name = "control answer", capacity_bytes = options.answer_bytes_max })!,
        };
        made += 1;
    }
    let mut token: crypto.Secret(TOKEN_BYTES) = .{};
    // The server has a copy of its own by then.
    defer crypto.wipe(token.bytes[..]);
    token.draw("control token", site)!;
    defer(.error) token.destroy();
    // As many as `peers` has, by which a full table is told, and none is ended for being idle but by `place_free`.
    let listening: interprocess.ListenerOptions = .{
        connections_max = interprocess.CONNECTIONS_MAX,
        idle_max = .none,
        memory = held,
    };
    let mut listener := interprocess.Listener.create(interprocess.Name.parse(options.name)!, listening)!;
    defer(.error) listener.destroy();
    // Written once the socket is this program's, so that a second one of the name leaves the first's file alone.
    let token_path := token_path_find(options.name, options.directory, held)!;
    file.Directory.create(paths.directory(token_path), .{ is_private = true })!;
    let mut shown := token_characters(&token);
    defer crypto.wipe(shown[..]);
    file.write(token_path, shown[..], .{ is_private = true })!;
    log.info(
        "control opened",
        .{ endpoint = listener.endpoint(), role = options.role, effect_most = options.effect_most },
        site,
    );
    return .value(
        .{
            shell,
            options,
            listener,
            token,
            token_path,
            peers,
            pending,
            object = context.live.open(&SERVER, options.name, site),
        },
    );
};

/// Without a branch or a table that a digit decides, and whoever takes it wipes it.
const token_characters := fn(token: *crypto.Secret(TOKEN_BYTES)) -> u8[TOKEN_CHARACTERS] {
    let bytes := token.view().bytes;
    let mut characters: u8[TOKEN_CHARACTERS] = .{};
    for index in 0 .. TOKEN_CHARACTERS {
        let digit := (bytes[index / 2] >> (4 * (1 - index % 2))) & 0xF;
        // 9 - digit wraps for a letter alone, and then has its highest bit. 39 lies between `9` + 1 and `a`.
        characters[index] = '0' + digit + ((9 -% digit) >> 7) * 39;
    }
    return characters;
};

const token_path_find := fn(name: String, directory: String, held: *mut arena.Arena) -> Result(String, error.Error) {
    let place := if directory.count > 0 {
        directory
    } else {
        context.environment.user_directory(.state, name, held)!
    };
    return .value(paths.join(held, place, f"{name}{console.TOKEN_SUFFIX}")!);
};

#resource.Release
pub const Server.close := fn(server: *mut Server, site: meta.Location = meta.caller()) {
    for index in 0 .. PENDING_MAX {
        pending_release(server, index);
        server.pending[index].memory.destroy(site);
    }
    if let .error(failure) := file.remove(server.token_path) {
        log.warn("the control token stays behind", .{ path = server.token_path, failure = f"{failure}" }, site);
    }
    server.listener.destroy();
    server.token.destroy(site);
    context.live.close(server.object, site);
};

/// Takes what the peers sent and gives what the console answered. Once a tick, before `Console.tick`.
pub const Server.tick := fn(server: *mut Server) {
    @trace("control.tick") {
        // What a tick reads and writes in the temporary memory is of no use after it, whatever the host does with it.
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        for _ in 0 .. EVENTS_PER_TICK_MAX {
            let .some(event) := server.listener.poll() else {
                break;
            };
            switch event {
                case .connected(peer): { peer_add(server, peer); };
                case .disconnected(peer): { peer_remove(server, peer); };
                case .data(received): { peer_receive(server, received); };
            }
        }
        for peer in server.peers {
            if peer.is_taken {
                peer_look(server, peer);
            }
        }
        for index in 0 .. PENDING_MAX {
            pending_send(server, index);
        }
        for peer in server.peers {
            if peer.is_taken and peer.is_listening and peer.sending == PENDING_MAX {
                notices_send(server, peer);
            }
        }
    }
};

const is_same := fn(left: interprocess.Peer, right: interprocess.Peer) -> b8 {
    return left.index == right.index and left.generation == right.generation;
};

const peer_find := fn(server: *mut Server, wanted: interprocess.Peer) -> ?*mut Peer {
    for peer in server.peers {
        if peer.is_taken and is_same(peer.peer, wanted) {
            return .some(peer);
        }
    }
    return .none;
};

/// Whether it stays: one that vanished is removed, whether `poll` told of it or not, and one that says no hello or reads
/// nothing is cut off.
const peer_look := fn(server: *mut Server, peer: *mut Peer) {
    let .some(statistics) := server.listener.statistics(peer.peer) else {
        peer_remove(server, peer.peer);
        return;
    };
    let now := context.clock.elapsed();
    if not peer.is_greeted and now - peer.connected > HELLO_WITHIN {
        peer_cut(server, peer, "it showed no token and hello in time");
        return;
    }
    if statistics.queued_bytes == 0 or statistics.queued_bytes < peer.queued {
        peer.took = now;
    }
    peer.queued = statistics.queued_bytes;
    if now - peer.took > READS_WITHIN {
        peer_cut(server, peer, "it does not read");
    }
};

const peer_add := fn(server: *mut Server, wanted: interprocess.Peer) {
    // One that vanished without a word may still hold the place.
    for peer in server.peers {
        if peer.is_taken and server.listener.statistics(peer.peer) is .none {
            peer_remove(server, peer.peer);
        }
    }
    let .some(place) := server.peers |> iter.find(fn(held) not held.is_taken) else {
        server.listener.disconnect(wanted);
        return;
    };
    let now := context.clock.elapsed();
    *place = .{ peer = wanted, is_taken = true, connected = now, asked = now, took = now };
    context.live.add(server.object, PEERS);
    if is_full(server) {
        // The listener takes nobody while all its places are taken, so one stays free where it can.
        let mut oldest: ?*mut Peer = .none;
        for peer in server.peers {
            let is_other := not is_same(peer.peer, wanted);
            if not peer.is_known and is_other and is_before(peer.connected, oldest, fn(held) held.connected) {
                oldest = .some(peer);
            }
        }
        if let .some(peer) := oldest {
            peer_cut(server, peer, "it showed no token yet, and another came");
        }
    }
};

const is_full := fn(server: *Server) -> b8 {
    return server.peers |> iter.all(fn(held) held.is_taken);
};

const is_before := fn(at: time.Duration, best: ?*mut Peer, $time_of: fn(peer: *Peer) -> time.Duration) -> b8 {
    return if let .some(held) := best { at < time_of(held) } else { true };
};

/// Once a peer with the token takes the last place, that one of the others goes which asked for nothing the longest and
/// waits for nothing. Where all are at work, all stay, and the next to come waits until one leaves.
const place_free := fn(server: *mut Server, newcomer: *Peer) {
    if not is_full(server) {
        return;
    }
    let mut idlest: ?*mut Peer = .none;
    for peer in server.peers {
        let is_other := not is_same(peer.peer, newcomer.peer);
        let is_idle := not peer.is_listening and pending_count(server, peer) == 0;
        if is_other and is_idle and is_before(peer.asked, idlest, fn(held) held.asked) {
            idlest = .some(peer);
        }
    }
    if let .some(peer) := idlest {
        peer_cut(server, peer, "it is idle, and its place is needed");
    }
};

/// Ends all that stands for it, also what it follows and the scripts it began.
const peer_remove := fn(server: *mut Server, wanted: interprocess.Peer) {
    let .some(peer) := peer_find(server, wanted) else {
        return;
    };
    for index in 0 .. PENDING_MAX {
        if is_same(server.pending[index].peer, wanted) {
            pending_release(server, index);
        }
    }
    server.shell.forget(&caller_of(server, peer));
    crypto.wipe(peer.gathered[..peer.count]);
    peer.is_taken = false;
    context.live.subtract(server.object, PEERS);
};

/// The peer is told nothing, and the log says why.
const peer_cut := fn(server: *mut Server, peer: *mut Peer, why: String) {
    log.warn("control peer cut off", .{ why, peer = peer.peer.generation, name = peer.name_text() });
    context.live.add(server.object, REFUSED);
    let gone := peer.peer;
    server.listener.disconnect(gone);
    peer_remove(server, gone);
};

const peer_receive := fn(server: *mut Server, received: interprocess.Received) {
    let .some(peer) := peer_find(server, received.peer) else {
        return;
    };
    if received.bytes.count > GATHERED_BYTES - peer.count {
        peer_cut(server, peer, "it sent more than a message has");
        return;
    }
    memory.copy(peer.gathered[peer.count .. peer.count + received.bytes.count], received.bytes);
    peer.count += received.bytes.count;
    let mut start: u64 = 0;
    while peer.is_taken limit none {
        switch interprocess.frame_read(peer.gathered[start .. peer.count]) {
            case .partial: { break; };
            case .invalid(_): {
                peer_cut(server, peer, "its message has no length one may have");
                return;
            };
            case .message(bytes): {
                let count := bytes.count;
                message_take(server, peer, bytes);
                start += interprocess.FRAME_HEADER_BYTES + count;
            };
        }
    }
    if peer.is_taken {
        memory.move(peer.gathered[..], start .. peer.count, 0);
        peer.count -= start;
    }
};

/// The token is compared where it lies and wiped there. No reader of JSON sees it, so no error and no copy holds it.
const token_take := fn(server: *mut Server, peer: *mut Peer, shown: Slice(*u8)) {
    let mut wanted := token_characters(&server.token);
    let is_known := crypto.equal(shown, wanted[..]);
    crypto.wipe(wanted[..]);
    if not is_known {
        peer_cut(server, peer, "it did not show the token");
        return;
    }
    // The first frame, as nothing is taken before it.
    crypto.wipe(peer.gathered[interprocess.FRAME_HEADER_BYTES .. interprocess.FRAME_HEADER_BYTES + shown.count]);
    peer.is_known = true;
};

const message_take := fn(server: *mut Server, peer: *mut Peer, bytes: Slice(*u8)) {
    context.live.add(server.object, REQUESTS);
    peer.asked = context.clock.elapsed();
    if not peer.is_known {
        token_take(server, peer, bytes);
        return;
    }
    let read := serde.json_parse(
        Request,
        bytes,
        context.temporary,
        .{ source = "control message", absent = .fill, unknown_fields = .skip },
    );
    let .value(request) := read else {
        peer_cut(server, peer, "its message does not read");
        return;
    };
    if not peer.is_greeted {
        if not (request.operation is .hello) {
            peer_cut(server, peer, "it asked before it said hello");
            return;
        }
        if request.version != VERSION {
            log.warn(
                "a control peer speaks another version",
                .{ peer = peer.peer.generation, version = request.version, own = VERSION },
            );
            // It is cut off when its time for a hello is over.
            reply_own(server, peer, request.id, "other_version", f"{VERSION}", "");
            return;
        }
        peer.is_greeted = true;
        let name := text.truncate(request.name, peer.name.count);
        memory.copy(peer.name[..name.count], name.bytes());
        peer.name_count = name.count;
        log.info("control peer known", .{ peer = peer.peer.generation, name = peer.name_text() });
        reply_own(server, peer, request.id, "done", f"{VERSION}", "");
        place_free(server, peer);
        return;
    }
    let caller := caller_of(server, peer);
    switch request.operation {
        case .hello: { reply_own(server, peer, request.id, "done", f"{VERSION}", ""); };
        case .run: { submit(server, peer, &request, .line(request.line)); };
        case .call: {
            submit(server, peer, &request, .tool(.{ name = request.name, arguments = request.arguments.text }));
        };
        case .tools: {
            switch console.tools(server.shell, &caller, context.temporary) {
                case .value(tools): { reply_json(server, peer, request.id, &tools); };
                case .error(failure): { reply_own(server, peer, request.id, "failed", f"{failure}", ""); };
            }
        };
        case .hint: {
            switch console.hint(server.shell, &caller, request.line, context.temporary) {
                case .value(hint): {
                    let shown: HintReply = .{
                        candidates = hint.candidates.items.view(),
                        start = hint.start,
                        usage = hint.usage,
                        is_unknown = hint.is_unknown,
                    };
                    reply_json(server, peer, request.id, &shown);
                };
                case .error(failure): { reply_own(server, peer, request.id, "failed", f"{failure}", ""); };
            }
        };
        case .listen: {
            peer.is_listening = request.is_on;
            peer.notice_next = server.shell.notices_count();
            reply_own(server, peer, request.id, "done", "", "");
        };
        case .cancel: {
            for index in 0 .. PENDING_MAX {
                let held := &server.pending[index];
                let is_its := held.is_taken and is_same(held.peer, peer.peer);
                // One whose parts are under way ends as it is, or the peer would wait for the last.
                if is_its and held.id == request.target and peer.sending != index {
                    pending_release(server, index);
                }
            }
            reply_own(server, peer, request.id, "done", "", "");
        };
    }
};

/// What a hint tells a peer.
pub const HintReply := struct {
    candidates: Slice(*console.Candidate) = .{};
    start: u64 = 0;
    usage: String = "";
    is_unknown: b8 = false;
};

/// The rights are the server's to give; the name is only what the peer says of itself. All peers are one person, so that
/// no cooldown ends by connecting again, and the session tells them apart.
const caller_of := fn(server: *Server, peer: *Peer) -> console.Caller {
    return .{
        origin = .control,
        role = server.options.role,
        effect_most = server.options.effect_most,
        id = "control",
        session = u64.(peer.peer.generation) * interprocess.CONNECTIONS_MAX + u64.(peer.peer.index),
        name = peer.name_text(),
    };
};

const submit := fn(server: *mut Server, peer: *mut Peer, request: *Request, input: console.Input) {
    let .some(index) := pending_take(server, peer, request.id) else {
        return;
    };
    switch server.shell.submit(caller_of(server, peer), input) {
        case .value(ticket): { server.pending[index].ticket = .some(ticket); };
        case .error(refused): {
            let status := switch &refused {
                case .unknown(_), .not_permitted(_): { "unknown" };
                case _: { "refused" };
            };
            answer_set(server, index, status, f"{refused}", "");
        };
    }
};

const reply_json := fn(server: *mut Server, peer: *mut Peer, id: u64, value: *$T) {
    let mut written := text.Buffer.create(context.temporary);
    switch serde.json_write(&mut written, *value, .{}, .redact) {
        case .value(_): { reply_own(server, peer, id, "done", "", written.view()); };
        case .error(failure): { reply_own(server, peer, id, "failed", f"{failure}", ""); };
    }
};

const reply_own := fn(server: *mut Server, peer: *mut Peer, id: u64, status: String, words: String, data: String) {
    if let .some(index) := pending_take(server, peer, id) {
        answer_set(server, index, status, words, data);
    }
};

const answer_set := fn(server: *mut Server, index: u64, status: String, words: String, data: String) {
    let pending := &mut server.pending[index];
    let held := &mut pending.memory;
    pending.status = status;
    if let .value(kept) := arena.print(held, words) and let .value(kept_data) := arena.print(held, data) {
        pending.text = kept;
        pending.data = kept_data;
    } else {
        pending.status = "failed";
        pending.text = "the answer needs more memory than an answer has";
    }
};

const pending_count := fn(server: *Server, peer: *Peer) -> u64 {
    let wanted := peer.peer;
    return server.pending |> iter.filter(fn[wanted](held) held.is_taken and is_same(held.peer, wanted)) |> iter.count();
};

/// A request past the peer's places is answered `refused` at once. A peer that has no room even for that reads too
/// little and is cut off, since it would wait for ever.
const pending_take := fn(server: *mut Server, peer: *mut Peer, id: u64) -> ?u64 {
    let place := if pending_count(server, peer) < PENDING_PER_PEER {
        server.pending |> iter.position(fn(held) not held.is_taken)
    } else {
        .none
    };
    let .some(index) := place else {
        context.live.add(server.object, REFUSED);
        let refusal: Reply = .{ id, status = "refused", text = f"{PENDING_PER_PEER} requests wait already" };
        switch reply_send(server, peer, &refusal) {
            case .sent, .gone: {};
            case .no_room: { peer_cut(server, peer, "it asks and does not read"); };
            case .too_long, .too_big: { peer_cut(server, peer, "no reply to it can be written"); };
        }
        return .none;
    };
    let pending := &mut server.pending[index];
    pending.memory.reset();
    pending.is_taken = true;
    pending.is_too_long = false;
    pending.peer = peer.peer;
    pending.id = id;
    pending.ticket = .none;
    pending.status = "";
    pending.text = "";
    pending.data = "";
    pending.text_sent = 0;
    pending.data_sent = 0;
    pending.part_bytes = PART_BYTES;
    context.live.add(server.object, PENDING);
    return .some(index);
};

const pending_release := fn(server: *mut Server, index: u64) {
    let pending := &mut server.pending[index];
    if not pending.is_taken {
        return;
    }
    if let .some(ticket) := pending.ticket {
        server.shell.release(ticket);
    }
    if let .some(peer) := peer_find(server, pending.peer) and peer.sending == index {
        peer.sending = PENDING_MAX;
    }
    pending.is_taken = false;
    pending.ticket = .none;
    context.live.subtract(server.object, PENDING);
};

/// Sends parts while the socket takes them at once. None is built while the one before it still stands in the queue.
const pending_send := fn(server: *mut Server, index: u64) {
    let pending := &mut server.pending[index];
    if not pending.is_taken {
        return;
    }
    let .some(peer) := peer_find(server, pending.peer) else {
        pending_release(server, index);
        return;
    };
    if peer.sending != PENDING_MAX and peer.sending != index {
        return;
    }
    let mut reply: Reply = .{ id = pending.id };
    let mut attachments: Slice(*console.Attachment) = .{};
    let mut words := pending.text;
    let mut data := pending.data;
    let mut status := pending.status;
    if let .some(ticket) := pending.ticket {
        if let .some(answer) := server.shell.answer(ticket) {
            words = answer.text;
            data = answer.data;
            status = f"{answer.status}";
            attachments = answer.attachments;
        } else if server.shell.is_open(ticket) {
            return;
        } else {
            status = "cancelled";
        }
    }
    if pending.is_too_long {
        status = "failed";
        attachments = .{};
    }
    let mut taken_bytes: u64 = 0;
    for _ in 0 .. PARTS_PER_TICK_MAX {
        if taken_bytes >= PART_BYTES_PER_TICK_MAX or not is_drained(server, peer) {
            return;
        }
        let words_left := text.get(words, pending.text_sent .. words.count).or("");
        let data_left := text.get(data, pending.data_sent .. data.count).or("");
        reply.status = status;
        reply.text = text.truncate(words_left, pending.part_bytes);
        reply.data = if reply.text.count == words_left.count {
            text.truncate(data_left, pending.part_bytes - reply.text.count)
        } else {
            ""
        };
        let is_end := words_left.count == 0 and data_left.count == 0;
        reply.attachments = if is_end { attachments } else { .{} };
        reply.is_last = is_end or (attachments.count == 0 and reply.text.count == words_left.count
            and reply.data.count == data_left.count);
        let mut sent := reply_send(server, peer, &reply);
        if sent is .too_big {
            if pending.part_bytes > PART_BYTES_MIN {
                pending.part_bytes /= 2;
                continue;
            }
            sent = .too_long;
        }
        switch sent {
            case .sent: {};
            case .no_room: { return; };
            // The peer is removed, and this answer with it.
            case .gone: { return; };
            case .too_big: { return; };
            case .too_long: {
                if pending.is_too_long {
                    peer_cut(server, peer, "no reply to it can be written");
                    return;
                }
                log.error("a part of an answer fits no message", .{ files = attachments.count });
                pending.is_too_long = true;
                return;
            };
        }
        if reply.is_last {
            peer.sending = PENDING_MAX;
            pending_release(server, index);
            return;
        }
        peer.sending = index;
        pending.text_sent += reply.text.count;
        pending.data_sent += reply.data.count;
        taken_bytes += reply.text.count + reply.data.count;
    }
};

const is_drained := fn(server: *Server, peer: *Peer) -> b8 {
    return if let .some(statistics) := server.listener.statistics(peer.peer) { statistics.queued_bytes == 0 } else {
        false
    };
};

const Sent := union {
    sent;
    /// What was sent before still waits for the peer.
    no_room;
    /// The peer vanished, and is removed with all that stood for it.
    gone;
    /// It fits no frame, or cannot be written at all, however often one tries.
    too_long;
    /// It does not fit one frame as it is, and a shorter part of the text might.
    too_big;
};

/// The reply is written within one frame, and its header and its text leave in one send. What it takes of the temporary
/// memory is given back.
const reply_send := fn(server: *mut Server, peer: *mut Peer, reply: *Reply) -> Sent {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut written := text.Buffer.create_capped(context.temporary, interprocess.FRAME_BYTES_MAX);
    let expected := reply.text.count + reply.data.count + 256;
    _ = written.reserve(if expected < interprocess.FRAME_BYTES_MAX { expected } else { interprocess.FRAME_BYTES_MAX });
    if let .error(failure) := serde.json_write(&mut written, *reply, .{}, .redact) {
        // The writer knows a refused write only as memory that ran out.
        if written.refused_bytes() is .some(_) {
            return .too_big;
        }
        log.error("a control reply cannot be written", .{ failure = f"{failure}" });
        return .too_long;
    }
    let .some(frame) := frame_make(written.view().bytes()) else {
        return .too_long;
    };
    let .some(statistics) := server.listener.statistics(peer.peer) else {
        peer_remove(server, peer.peer);
        return .gone;
    };
    if frame.count > interprocess.BUFFER_BYTES - statistics.queued_bytes {
        return .no_room;
    }
    if server.listener.send(peer.peer, frame[..]) is .error(_) {
        // There was room, so the connection is closed. What `poll` tells of it later finds nobody.
        server.listener.disconnect(peer.peer);
        peer_remove(server, peer.peer);
        return .gone;
    }
    return .sent;
};

/// The header of the frame and its bytes as one slice in the temporary memory, so that they leave in one write.
const frame_make := fn(bytes: Slice(*u8)) -> ?Slice(*mut u8) {
    let header := interprocess.frame_header(bytes.count)?;
    let frame := context.temporary.push_uninitialized(u8, interprocess.FRAME_HEADER_BYTES + bytes.count).value()?;
    memory.copy(frame[..interprocess.FRAME_HEADER_BYTES], header[..]);
    memory.copy(frame[interprocess.FRAME_HEADER_BYTES..], bytes);
    return .some(frame);
};

const notices_send := fn(server: *mut Server, peer: *mut Peer) {
    let caller := caller_of(server, peer);
    for _ in 0 .. NOTICES_PER_TICK_MAX {
        if not is_drained(server, peer) {
            return;
        }
        let .some(notice) := server.shell.notice_take(&caller, &mut peer.notice_next) else {
            return;
        };
        let next := notice.sequence + 1;
        switch reply_send(server, peer, &Reply.{ status = "notice", text = notice.words() }) {
            // One that cannot be written is passed over.
            case .sent, .too_long, .too_big: { peer.notice_next = next; };
            case .no_room, .gone: { return; };
        }
    }
};

// The other side.

pub const ClientOptions := struct {
    /// What the server was opened with.
    name: String;
    directory: String = "";
    /// What the program's log calls this one.
    caller: String = "nya";
    timeout: time.Duration = time.seconds(5);
    memory: *mut arena.Arena = context.allocator;
};

pub const ClientError := union {
    /// The program does not run, or opened no control.
    not_listening;
    /// Its token cannot be read.
    no_token;
    /// It speaks another version of this protocol.
    other_version: String;
    closed;
    timed_out;
    /// The request does not fit a frame. How many bytes it has.
    too_long: u64;
    /// The request cannot be written as JSON.
    unwritable: String;
    /// What came is no reply, or longer than `ANSWER_BYTES_MAX`.
    invalid;
    out_of_memory;
};

/// One whole answer.
pub const Answer := struct {
    id: u64;
    status: String;
    text: String;
    data: String;
    attachments: Slice(*console.Attachment);
};

pub const Answer.is_done := fn(answer: *Answer) -> b8 {
    return answer.status == "done";
};

const CLIENT: live.Kind = .{ name = "control client", numbers = .{ .{ name = "requests" } } };

/// It is kept with what it was opened with, whose texts must live as long, so that `reconnect` opens it again.
pub const Client := struct {
    options: ClientOptions;
    /// The program is gone, or what came from it is no reply, so nothing comes over this connection any more.
    is_broken: b8 = false;
    connection: interprocess.Client;
    gathered: Slice(*mut u8);
    count: u64 = 0;
    id_last: u64 = 0;
    /// The request whose answer's parts are coming, 0 for none, and what came of it.
    gathering: u64 = 0;
    words: text.Buffer;
    data: text.Buffer;
    object: live.Object;
};

pub const Client.connect := fn(
    options: ClientOptions,
    site: meta.Location = meta.caller(),
) -> Result(Client, ClientError) {
    // The memory first, since nothing closes the connection of a client that is not made.
    let gathered := options.memory.push_slice(u8, GATHERED_BYTES)!;
    let mut client: Client = .{
        options,
        connection = connection_open(&options, site)!,
        gathered,
        words = .create(options.memory),
        data = .create(options.memory),
        object = context.live.open(&CLIENT, options.name, site),
    };
    defer(.error) client.close(site);
    client.greet()!;
    return .value(client);
};

/// Opens a connection that broke again, to the same program or to one started since. What was asked before is not asked
/// again: nobody knows whether it ran.
pub const Client.reconnect := fn(
    client: *mut Client,
    site: meta.Location = meta.caller(),
) -> Result(void, ClientError) {
    let connection := connection_open(&client.options, site)!;
    client.connection.close();
    client.connection = connection;
    client.count = 0;
    client.gathering = 0;
    client.words.reset();
    client.data.reset();
    client.is_broken = false;
    if let .error(failure) := client.greet() {
        client.is_broken = true;
        return .error(failure);
    }
};

const connection_open := fn(options: *ClientOptions, site: meta.Location) -> Result(interprocess.Client, ClientError) {
    let name := interprocess.Name.parse(options.name).or_error(.not_listening)!;
    return interprocess.Client.connect(name, options.timeout, site).map_error(
        fn(failure) if failure is .busy { ClientError.timed_out } else { ClientError.not_listening },
    );
};

/// Shows the token, which a program that was started again wrote anew, and says hello.
const Client.greet := fn(client: *mut Client) -> Result(void, ClientError) {
    let options := &client.options;
    let path := token_path_find(options.name, options.directory, context.temporary).or_error(.no_token)!;
    let mut token: u8[TOKEN_CHARACTERS] = .{};
    defer crypto.wipe(token[..]);
    if token_read(path, token[..]).or_error(.no_token)! != TOKEN_CHARACTERS {
        return .error(.no_token);
    }
    client.frame_send(token[..])!;
    let hello := client.request(.{ operation = .hello, name = options.caller }, options.timeout, context.temporary)!;
    return switch hello.status {
        case "done": { .value(.{}) };
        case "other_version": { .error(.other_version(hello.text)) };
        case _: { .error(.invalid) };
    };
};

const token_read := fn(path: String, into: Slice(*mut u8)) -> Result(u64, file.Error) {
    let mut opened := file.File.open(path)!;
    defer opened.close();
    let mut count: u64 = 0;
    while count < into.count limit iterations TOKEN_CHARACTERS {
        let got := opened.read(into[count..])!;
        if got == 0 {
            break;
        }
        count += got;
    }
    return .value(count);
};

#resource.Release
pub const Client.close := fn(client: *mut Client, site: meta.Location = meta.caller()) {
    client.connection.close();
    context.live.close(client.object, site);
};

/// Sends a request and gives the number its answer will name. It fills in the `id`.
pub const Client.send := fn(client: *mut Client, request: Request) -> Result(u64, ClientError) {
    client.id_last += 1;
    let mut numbered := request;
    numbered.id = client.id_last;
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut written := text.Buffer.create(context.temporary);
    serde.json_write(&mut written, numbered, .{}, .redact).map_error(fn(failure) ClientError.unwritable(f"{failure}"))!;
    client.frame_send(written.view().bytes())!;
    context.live.add(client.object, 0);
    return .value(numbered.id);
};

const Client.frame_send := fn(client: *mut Client, bytes: Slice(*u8)) -> Result(void, ClientError) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let .some(frame) := frame_make(bytes) else {
        return .error(.too_long(bytes.count));
    };
    // The header and the bytes go in one write.
    if client.connection.send(frame[..]) is .error(_) {
        client.is_broken = true;
        return .error(.closed);
    }
};

/// The next whole answer or notice, whose `id` is 0, copied into `into`. `.none` while none is there; it never waits.
pub const Client.poll := fn(client: *mut Client, into: *mut arena.Arena) -> Result(?Answer, ClientError) {
    let polled := client.reply_next(into);
    if let .error(failure) := &polled {
        // Whatever came of a half answer, the rest of it would be taken for the next.
        client.is_broken = client.is_broken or not (failure is .timed_out);
    }
    return polled;
};

const Client.reply_next := fn(client: *mut Client, into: *mut arena.Arena) -> Result(?Answer, ClientError) {
    while true limit none {
        switch interprocess.frame_read(client.gathered[..client.count]) {
            case .invalid(_): { return .error(.invalid); };
            case .partial: {
                let got := client.connection.receive(client.gathered[client.count..]).or_error(.closed)!;
                if got == 0 {
                    return .value(.none);
                }
                client.count += got;
            };
            case .message(bytes): {
                // What is read of a part that is only gathered is given back, so `into` holds the answer and the last part.
                let mark := into.scope_begin();
                let read := serde.json_parse(
                    Reply,
                    bytes,
                    into,
                    .{ source = "control reply", absent = .fill, unknown_fields = .skip },
                );
                memory.move(client.gathered, interprocess.FRAME_HEADER_BYTES + bytes.count .. client.count, 0);
                client.count -= interprocess.FRAME_HEADER_BYTES + bytes.count;
                let reply := read.or_error(.invalid)!;
                if reply.id == 0 or (client.gathering != 0 and reply.id != client.gathering) {
                    // A notice, or a whole reply between the parts of another.
                    if not reply.is_last {
                        return .error(.invalid);
                    }
                    return .value(.some(answer_of(&reply, reply.text, reply.data)));
                }
                client.gathering = reply.id;
                let held := client.words.view().count + client.data.view().count;
                if held + reply.text.count + reply.data.count > ANSWER_BYTES_MAX {
                    return .error(.invalid);
                }
                client.words.write(reply.text)!;
                client.data.write(reply.data)!;
                if reply.is_last {
                    client.gathering = 0;
                    let words := arena.print(into, client.words.view())!;
                    let data := arena.print(into, client.data.view())!;
                    client.words.reset();
                    client.data.reset();
                    return .value(.some(answer_of(&reply, words, data)));
                }
                into.scope_end(mark);
            };
        }
    }
};

const answer_of := fn(reply: *Reply, words: String, data: String) -> Answer {
    return .{ id = reply.id, status = reply.status, text = words, data, attachments = reply.attachments };
};

/// Sends a request and waits for its answer, whatever else the program sends meanwhile. Notices are dropped, and so are
/// late answers to requests that timed out.
pub const Client.request := fn(
    client: *mut Client,
    request: Request,
    timeout: time.Duration,
    into: *mut arena.Arena,
) -> Result(Answer, ClientError) {
    let id := client.send(request)!;
    let started := context.clock.elapsed();
    while context.clock.elapsed() - started < timeout limit none {
        // A notice and a late answer are read to be dropped, so `into` keeps only the answer that is asked for.
        let mark := into.scope_begin();
        if let .some(answer) := client.poll(into)! {
            if answer.id == id {
                return .value(answer);
            }
        } else if interprocess.can_wait() {
            // Asleep until the rest of the answer comes, not for a millisecond at a time.
            client.reply_wait(timeout - (context.clock.elapsed() - started))!;
        } else {
            context.clock.sleep(time.milliseconds(1));
        }
        into.scope_end(mark);
    }
    _ = client.send(.{ operation = .cancel, target = id })!;
    return .error(.timed_out);
};

/// Takes what arrives within `timeout` into the bytes gathered, so the next `poll` finds it. It sleeps in the platform.
const Client.reply_wait := fn(client: *mut Client, timeout: time.Duration) -> Result(void, ClientError) {
    let received := client.connection.receive_wait(client.gathered[client.count..], timeout).or_error(.closed);
    if received is .error(_) {
        client.is_broken = true;
    }
    client.count += received!;
};
