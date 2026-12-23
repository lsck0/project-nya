//! The host's side: it lets players in, runs their commands, and tells each of them what they may know of the world.
//! The host alone decides what happens; a player says what they press.
//!
//! ```nya
//! #app.System.{ phase = .tick, before = .{ "world.step" } }
//! const host_tick := fn(tick: app.Tick) {
//!     let host := &mut context.state.host;
//!     let monsters := &mut context.state.monsters;
//!     for happened in host.receive(tick.number) {
//!         switch *happened {
//!             case .joined(player) { host.entity_set(player, .some(knight_spawn(monsters, player))); }
//!             case .left(gone) { if let .some(entity) := gone.entity { monsters.despawn(entity); } }
//!             case .said(word) { host.tell(.everyone, .{ line = word.event }); }
//!             case .dropped(_) {}
//!         }
//!     }
//!     host.commands_run(monsters, tick.seconds, knight_move);
//! };
//! // And after the world stepped:
//! host.publish(monsters);
//! ```
scope server;

const arena := scope "std/arena";
const chat := scope "engine/replicate/chat";
const container := scope "std/container";
const convert := scope "std/convert";
const error := scope "std/error";
const frame := scope "engine/replicate/frame";
const handle := scope "std/handle";
const identity := scope "std/net/identity";
const io := scope "std/io";
const iter := scope "std/iter";
const ledger := scope "engine/replicate/ledger";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const manifest := scope "engine/replicate/manifest";
const math := scope "std/math";
const memory := scope "std/memory";
const message := scope "engine/replicate/message";
const meta := scope "std/meta";
const plain := scope "std/serde/plain";
const rate := scope "std/time/rate";
const rewind := scope "engine/rewind";
const slice := scope "std/slice";
const text := scope "std/text";
const time := scope "std/time";
const transport := scope "std/net/transport";
const wire := scope "std/wire";
const world := scope "engine/world";

const Player := frame.Player;
const Peer := transport.Peer;

/// Snapshots a player may be behind and still be sent a difference.
const FRAMES: u64 = 32;
/// A larger snapshot, of about eight packets and more, goes reliably where the way would lose this many of them on
/// average: with one packet lost all of it is, and the next is as large. Elsewhere it does not, since no other goes
/// until a reliable one was answered.
const LARGE_BYTES: u64 = 8 * memory.KIBIBYTE;
const LOST_PACKETS_MAX: f64 = 0.25;
/// About what one packet carries of it.
const PACKET_BYTES: f64 = 1024.0;
/// The host's own player sits in the last seat and has no connection.
const SEATS: u64 = u64.(transport.PEERS_MAX) + 1;
const LOCAL: u64 = SEATS - 1;
/// How long a connection may stay without a greeting.
const HELLO_DEADLINE: time.Duration = time.seconds(5);
/// How long one that was refused has to read why.
const REFUSED_DEADLINE: time.Duration = time.seconds(1);
/// Commands that wait for their tick, the oldest given up for a newer one, and how far ahead of the host's time one may
/// be numbered.
const QUEUE_MAX: u64 = 32;
const AHEAD_MAX: u64 = 64;
/// A player whose packets come in bunches catches up by so many commands in a tick.
const COMMANDS_BURST: f64 = 4.0;
/// Commands that may wait for good, against packets that come unevenly. What waited in each of so many ticks
/// beyond these is delay for nothing, left by a host that stood still, and is run down one more a tick.
const WAITING_TARGET: u64 = 2;
const WAITING_TICKS: u32 = 32;
/// Rounding on the way to a speed is no cheating.
const SPEED_SLACK: f32 = 1.01;
/// The furthest an honest client draws behind its newest snapshot.
const BEHIND_MAX: f64 = 38.0;
/// How long a command is on its way at most, in ticks, before its view is taken for made up.
const TRAVEL_MAX: f64 = 15.0;
/// How far the view a command names may stand off where that player's views stood lately, in ticks. A client's own runs
/// evenly, so only one that picks a past for each shot strays further.
const VIEW_SWING: f64 = 2.0;
/// Events of one player read in one tick, so nobody takes another's room. An honest one that waited as long as a
/// connection may stays below it.
const SAID_MAX: u64 = 256;
/// Of a seat in one tick beside them: it leaves, joins, leaves again, and said more than was read.
const NEWS_OTHER: u64 = 4;

/// Which entities a player is told of. A field's audience holds on top of it, and a player's own entities always go.
pub const Interest := union(E: type) {
    /// All of them, to everyone. A client that lies about what it draws then sees all of it.
    everything;
    /// Those near the player's own entity or `eye_set`, and nothing without either.
    near: Near;
    /// The game's own rule. `was_sent` is for a border that does not flicker.
    custom: fn(kept: *world.World(E), viewer: *Viewer(E), entity: handle.Handle(E), was_sent: b8) -> b8;
};

pub const Near := struct {
    radius: f32;
    /// How much further one goes before it is gone, as a share of the radius.
    band: f32 = 0.25;
};

pub const Viewer := struct(E: type) {
    player: Player;
    entity: ?handle.Handle(E);
    eye: ?f32x3;
};

pub const Options := struct(E: type) {
    name: String = "host";
    players_max: u32 = transport.PEERS_MAX;
    /// A snapshot every so many ticks. With one every tick, a player whose answer takes over half a second has fallen
    /// out of the last 32 by then and is sent whole ones.
    interval: u32 = 3;
    tick_length: time.Duration = time.milliseconds(16);
    /// Which entities are anyone's business. The rest is never looked at.
    query: world.Query(E) = .{};
    /// The most entities a snapshot has room for.
    entities_max: u32 = 2048;
    interest: Interest(E);
    /// What one player is sent in snapshots in a second at most, 0 for no limit. The default is a megabit.
    bytes_per_second: u32 = 131072;
    /// The furthest a command may move its entity in a second, 0 to trust the game's own code.
    speed_max: f32 = 0.0;
    /// Broken rules, less one a second, that end a connection.
    violations_max: u32 = 32;
    /// How far back `view_begin` reaches, in snapshots, 0 for a game without shots.
    poses: u32 = 64;
    /// What one player may say, in the long run, and twice it at once. The player's own machine keeps to it. What comes
    /// faster is `.dropped`, and no rule is broken: packets come in bunches.
    events_per_second: u32 = 16;
    contents: Slice(*manifest.Entry) = .{};
};

/// A rule a player's machine broke. An honest one breaks none, and neither a slow network nor a host that stood still
/// makes it.
pub const Violation := enum u8 {
    /// Bytes no build of the game writes.
    malformed;
    /// A command numbered further ahead than time allows.
    ahead;
    too_fast;
};

const Seat := struct(E: type, Input: type) {
    is_used: b8 = false;
    /// `.none` until its greeting was taken.
    player: ?Player = .none;
    peer: ?Peer = .none;
    since: time.Duration = .{};
    /// Told that it may not play, and let go once it had the time to read why.
    refused: ?transport.Reason = .none;
    name: chat.Name = .{};
    entity: ?handle.Handle(E) = .none;
    eye: ?f32x3 = .none;
    // Commands.
    queue: container.Ring(message.Command(Input), QUEUE_MAX) = .{};
    /// The player's own ticks: when they joined, of the newest command that came, and of the last that ran.
    first: u64 = 0;
    newest: u64 = 0;
    applied: u64 = 0;
    tokens: f64 = 0.0;
    /// The fewest that waited as a tick began to run them, since when, and how many of them are too many.
    waiting_least: u64 = QUEUE_MAX;
    waiting_ticks: u32 = 0;
    surplus: u64 = 0;
    last_input: ?Input = .none;
    // Snapshots.
    acknowledged: u64 = 0;
    /// The tick the player saw when the newest command was sent, and how far such views lie back on average.
    view: f64 = 0.0;
    lag: ?f64 = .none;
    /// The tick of each of the last snapshots as sent, 0 for one that was not.
    sent: u64[FRAMES] = .{};
    marks: Slice(*mut u8) = .{};
    /// The last snapshot sent reliably, a whole one or a difference too large to risk, which the player gets for
    /// certain and answers in its own time. Its tick is 0 once the player answered a later one, and may have let go of
    /// this.
    base: frame.Frame = .{};
    base_marks: Slice(*mut u8) = .{};
    base_tick: u64 = 0;
    /// Snapshots sent after it. The player keeps `FRAMES`, so after as many it may have let go of this.
    base_after: u64 = 0;
    /// The last snapshot stayed here because the base is on its way, and how many did.
    is_held: b8 = false;
    held: u64 = 0;
    /// What this player's messages are read into, so one who fills it takes room from nobody else.
    decoded: ?arena.Arena = .none;
    account: ?frame.Account = .none;
    budget: f64 = 0.0;
    snapshot_bytes: u64 = 0;
    skipped: u64 = 0;
    // Rules.
    /// Events read in this tick, and whether there were more.
    said: u64 = 0;
    is_unread: b8 = false;
    events: rate.TokenBucket = .{ tokens = 0.0, refilled = .{} };
    dropped: u64 = 0;
    violations: u64[3] = .{};
    score: f32 = 0.0;
};

pub const Happened := union(E: type, Event: type) {
    /// Give them something to play with `entity_set`.
    joined: Player;
    left: struct { player: Player; entity: ?handle.Handle(E); reason: transport.Reason; };
    said: struct { player: Player; event: Event; };
    /// Said faster than `events_per_second` and to be taken as not said. Something that waits for an answer gets a no,
    /// as `engine/coedit` gives one.
    dropped: struct { player: Player; event: Event; };
    /// Said so much in one tick that some of it was not even read. Whoever keeps a copy with this player starts it
    /// over, as `coedit.Session.person_again` does.
    unread: Player;
};

const PLAYERS: u64 = 0;
const SNAPSHOTS: u64 = 1;
const SNAPSHOT_BYTES: u64 = 2;
const SKIPPED: u64 = 3;
const LEFT_OUT: u64 = 4;
const COMMANDS: u64 = 5;
const VIOLATIONS: u64 = 6;
const REFUSED: u64 = 7;
const DROPPED: u64 = 8;
const COMMANDS_LOST: u64 = 9;
const HELD: u64 = 10;

const HOST: live.Kind = .{
    name = "replicate host",
    numbers = .{
        .{ name = "players" },
        .{ name = "snapshots" },
        .{ name = "snapshots", unit = .bytes },
        .{ name = "snapshots over budget" },
        .{ name = "entities without room" },
        .{ name = "commands" },
        .{ name = "violations" },
        .{ name = "players refused" },
        .{ name = "events dropped" },
        .{ name = "commands given up" },
        .{ name = "snapshots held for one on its way" },
    },
};

/// `Input` is what a player does in a tick and `Event` a union of what both sides tell each other beside it, both plain
/// types of the game's. An input holds no text and no list, and either says with a `requires` what a player may not
/// send, `message.Command`. `C` carries the messages: an endpoint, `loopback.Links`, or the game's own.
pub const Server := struct(E: type, Input: type, Event: type, C: type) {
    options: Options(E);
    carrier: *mut C;
    object: live.Object;
    seats: Slice(*mut Seat(E, Input));
    frames: Slice(*mut frame.Frame);
    /// Snapshots taken.
    number: u64 = 0;
    tick: u64 = 0;
    players_made: u32 = 0;
    /// What the world has room for, which no slot reaches.
    slots: u32;
    poses: ?rewind.Poses(E) = .none;
    ledger: ?*mut ledger.Ledger(Input) = .none;
    /// What `receive` returns, emptied by the next one.
    round: arena.Arena;
    happened: list.DynamicArray(Happened(E, Event)) = .{};
    gone: list.Fixed(Happened(E, Event), SEATS * 2) = .{};
    out: Slice(*mut u8);
} requires C: transport.Carrier and message.is_input(Input) and plain.is_plain(Event);

pub const Server.create := fn(
    into: *mut arena.Arena,
    kept: *world.World($E),
    carrier: *mut $C,
    options: Options(E),
    site: meta.Location = meta.caller(),
) -> Result(Server(E, $Input, $Event, C), arena.OutOfMemory)
requires options.interval > 0 and options.players_max <= transport.PEERS_MAX and manifest.is_sorted(options.contents)
{
    let rows := u64.(options.entities_max);
    let frames := into.push_slice(frame.Frame, FRAMES)!;
    for one in frames {
        *one = frame.Frame.create(into, E, rows)!;
    }
    let seats := into.push_slice(Seat(E, Input), SEATS)!;
    for seat in seats {
        seat.marks = into.push_uninitialized(u8, rows * FRAMES)!;
        seat.base = frame.Frame.create(into, E, rows)!;
        seat.base_marks = into.push_uninitialized(u8, rows)!;
        seat.account = .some(frame.Account.create(into, E)!);
        // As much as one message may take, since the longest greeting has to fit.
        seat.decoded = .some(arena.Arena.create(.{ name = "replicate seat", capacity_bytes = memory.MEBIBYTE }, site)!);
    }
    let poses_kept: ?rewind.Poses(E) = if options.poses > 0 {
        .some(rewind.Poses(E).create(into, kept, .{ captures = options.poses }, site)!)
    } else {
        .none
    };
    let out := into.push_uninitialized(u8, transport.MESSAGE_BYTES_MAX)!;
    // All the news of a tick, in a list that doubles as it grows.
    let news_bytes := SEATS * (SAID_MAX + NEWS_OTHER) * meta.size_of(Happened(E, Event));
    let capacity_bytes := 4 * news_bytes + memory.MEBIBYTE;
    let round := arena.Arena.create(.{ name = "replicate host round", capacity_bytes }, site)!;
    let object := context.live.open(&HOST, options.name, site);
    context.live.capacity_set(object, PLAYERS, options.players_max);
    let slots := kept.statistics().capacity;
    return .value(.{ options, carrier, object, seats, frames, slots, poses = poses_kept, round, out });
};

/// Lets every player go and says why. The carrier stays its owner's.
#resource.Release
pub const Server.close := fn(server: *mut Server($E, $Input, $Event, $C), site: meta.Location = meta.caller()) {
    for seat in server.seats {
        if let .some(peer) := seat.peer {
            server.carrier.disconnect(peer, .host_closed);
        }
        if let .some(player) := seat.player {
            server.ledger_push(.left(player));
        }
        seat_clear(seat);
        if let .some(kept) := &mut seat.decoded {
            kept.destroy(site);
        }
    }
    server.carrier.flush();
    if let .some(kept) := &mut server.poses {
        kept.close(site);
    }
    context.live.close(server.object, site);
    server.round.destroy(site);
};

const seat_clear := fn(seat: *mut Seat($E, $Input)) {
    // The memory a seat has is the seat's, whoever sits there.
    let marks := seat.marks;
    let account := seat.account;
    let decoded := seat.decoded;
    let base := seat.base;
    let base_marks := seat.base_marks;
    if let .some(sums) := account {
        memory.fill(sums.bytes, 0);
    }
    *seat = .{ marks, account, decoded, base, base_marks };
};

const Server.ledger_push := fn(server: *mut Server($E, $Input, $Event, $C), act: ledger.Act(Input)) {
    if let .some(record) := server.ledger {
        record.push(.{ tick = server.tick, act });
    }
};

/// Whether a player may be sent more: they save up one second's bytes at most.
const Seat.can_afford := fn(seat: *mut Seat($E, $Input), per_second: u32, seconds: f64) -> b8 {
    if per_second == 0 {
        return true;
    }
    seat.budget = math.min(seat.budget + f64.(per_second) * seconds, f64.(per_second));
    return seat.budget > 0.0;
};

const Server.seat_of := fn(server: *mut Server($E, $Input, $Event, $C), player: Player) -> ?*mut Seat(E, Input) {
    for seat in server.seats {
        if seat.player == .some(player) {
            return .some(seat);
        }
    }
    return .none;
};

const Server.seat_find := fn(server: *Server($E, $Input, $Event, $C), player: Player) -> ?*Seat(E, Input) {
    for seat in server.seats {
        if seat.player == .some(player) {
            return .some(seat);
        }
    }
    return .none;
};

pub const Server.players_count := fn(server: *Server($E, $Input, $Event, $C)) -> u32 {
    let mut count: u32 = 0;
    for seat in server.seats {
        if seat.player is .some(_) {
            count += 1;
        }
    }
    return count;
};

/// Reads all that came since the last tick. Call it once a tick, first, with the tick about to run. What it returns
/// stands until the next call, and texts within it too.
pub const Server.receive := fn(server: *mut Server($E, $Input, $Event, $C), tick: u64) -> Slice(*Happened(E, Event)) {
    server.tick = tick;
    server.round.reset();
    server.happened = .create(&mut server.round);
    for seat in server.seats {
        seat.said = 0;
        seat.is_unread = false;
        if let .some(kept) := &mut seat.decoded {
            kept.reset();
        }
    }
    @trace("replicate.host.receive") {
        while let .some(event) := server.carrier.poll() limit none {
            switch event {
                case .connected(peer) {
                    // The carrier may have had no room to tell that the last one here left.
                    server.seat_leave(u64.(peer.index), .timeout);
                    let seat := &mut server.seats[peer.index];
                    seat.is_used = true;
                    seat.peer = .some(peer);
                    seat.since = context.clock.elapsed();
                }
                case .message(arrived) { server.message_take(arrived.0, arrived.1); }
                case .disconnected(gone) {
                    if let .some(peer) := gone.0 and server.seats[peer.index].peer == .some(peer) {
                        server.seat_leave(u64.(peer.index), gone.1);
                    }
                }
            }
        }
        for index in 0 .. LOCAL {
            let seat := &server.seats[index];
            let deadline := if seat.refused is .some(_) { REFUSED_DEADLINE } else { HELLO_DEADLINE };
            if let .some(peer) := seat.peer and seat.player is .none
                and context.clock.elapsed() - seat.since > deadline {
                    log.info("a connection never joined and is let go", .{ index, refused = seat.refused });
                    server.carrier.disconnect(peer, seat.refused.or(.timeout));
                    seat_clear(&mut server.seats[index]);
                }
        }
        for left in server.gone.view() {
            server.happened_push(*left);
        }
        server.gone.clear();
    }
    return server.happened.items;
};

const Server.happened_push := fn(server: *mut Server($E, $Input, $Event, $C), what: Happened(E, Event)) {
    if server.happened.push(what) is .error(_) {
        log.error("a tick's news do not fit", .{ kept = server.happened.items.count });
    }
};

const Server.seat_leave := fn(server: *mut Server($E, $Input, $Event, $C), index: u64, reason: transport.Reason) {
    let seat := &mut server.seats[index];
    let player := seat.player;
    let entity := seat.entity;
    let name := seat.name;
    seat_clear(seat);
    let .some(gone) := player else {
        return;
    };
    log.info("a player left", .{ player = u32.(gone), name = name.view(), reason });
    server.ledger_push(.left(gone));
    // Players leave outside `receive` too, kicked or for a rule broken, and the next one tells of them.
    _ = server.gone.push(.left(.{ player = gone, entity, reason }));
    server.everyone_send(.left, &gone, .none);
    context.live.set(server.object, PLAYERS, server.players_count());
};

/// Ends a player's game. `receive` tells of it the next time as of anyone who leaves.
pub const Server.kick := fn(server: *mut Server($E, $Input, $Event, $C), player: Player, reason: transport.Reason) {
    for index in 0 .. SEATS {
        if server.seats[index].player == .some(player) {
            if let .some(peer) := server.seats[index].peer {
                server.carrier.disconnect(peer, reason);
            }
            server.seat_leave(index, reason);
            return;
        }
    }
};

const Server.violate := fn(server: *mut Server($E, $Input, $Event, $C), index: u64, violation: Violation) {
    let seat := &mut server.seats[index];
    let number := u64.(meta.enum_value(violation));
    seat.violations[number] += 1;
    seat.score += 1.0;
    context.live.add(server.object, VIOLATIONS);
    if seat.violations[number] == 1 {
        log.warn("a player broke a rule", .{ name = seat.name.view(), violation });
    }
    if seat.score > convert.round_nearest(f32, server.options.violations_max) and let .some(peer) := seat.peer {
        log.warn("a player broke too many rules", .{ name = seat.name.view(), last = violation });
        server.carrier.disconnect(peer, .cheating);
        server.seat_leave(index, .cheating);
    }
};

const Server.message_take := fn(server: *mut Server($E, $Input, $Event, $C), peer: Peer, arrived: transport.Message) {
    let index := u64.(peer.index);
    if server.seats[index].peer != .some(peer) or server.seats[index].refused is .some(_) {
        return;
    }
    let mut reader: wire.Reader = .{ bytes = arrived.bytes };
    let kind := message.Kind.from_value(reader.byte());
    if server.seats[index].player is .none {
        if kind == .some(.hello) and arrived.channel == .reliable and arrived.bytes.count <= message.HELLO_BYTES_MAX {
            server.hello_take(index, &mut reader);
        } else {
            server.carrier.disconnect(peer, .protocol);
            seat_clear(&mut server.seats[index]);
        }
        return;
    }
    switch kind {
        case .some(.commands) { server.commands_take(index, &mut reader); }
        case .some(.said) {
            server.said_take(index, &mut reader);
        }
        case _ { server.violate(index, .malformed); }
    }
};

/// Too fast is no broken rule, and neither is a full memory, but the game hears of all that did not count. Bytes that
/// are no event are one.
const Server.said_take := fn(server: *mut Server($E, $Input, $Event, $C), index: u64, reader: *mut wire.Reader) {
    let seat := &mut server.seats[index];
    let .some(player) := seat.player else {
        return;
    };
    let .some(decoded) := &mut seat.decoded else {
        return;
    };
    if seat.said == SAID_MAX {
        server.event_unread(index);
        return;
    }
    let pace := convert.round_nearest(f64, server.options.events_per_second);
    let is_paced := seat.events.take(context.clock.elapsed(), pace, pace * 2.0);
    let read: Result(Event, plain.ReadError) = if reader.bytes.count > message.EVENT_BYTES_MAX {
        .error(.malformed)
    } else {
        plain.plain_read(Event, reader, decoded)
    };
    switch read {
        case .value(event) {
            if not reader.finish() {
                server.violate(index, .malformed);
                return;
            }
            seat.said += 1;
            if is_paced {
                server.happened_push(.said(.{ player, event }));
            } else {
                server.event_dropped(index);
                server.happened_push(.dropped(.{ player, event }));
            }
        }
        case .error(.out_of_memory) { server.event_unread(index); }
        case .error(_) { server.violate(index, .malformed); }
    }
};

const Server.event_dropped := fn(server: *mut Server($E, $Input, $Event, $C), index: u64) {
    let seat := &mut server.seats[index];
    seat.dropped += 1;
    context.live.add(server.object, DROPPED);
    if seat.dropped == 1 {
        log.info("a player says more than the host takes", .{ name = seat.name.view() });
    }
};

const Server.event_unread := fn(server: *mut Server($E, $Input, $Event, $C), index: u64) {
    let seat := &mut server.seats[index];
    server.event_dropped(index);
    if let .some(player) := seat.player and not seat.is_unread {
        seat.is_unread = true;
        server.happened_push(.unread(player));
    }
};

const Server.hello_take := fn(server: *mut Server($E, $Input, $Event, $C), index: u64, reader: *mut wire.Reader) {
    let version := reader.unsigned();
    if reader.is_broken or version != u64.(message.VERSION) {
        server.refuse(index, .version, .version(.{ host = message.VERSION, player = convert.saturate(u32, version) }));
        return;
    }
    let .some(decoded) := &mut server.seats[index].decoded else {
        return;
    };
    let .value(hello) := plain.plain_read(message.Hello, reader, decoded) else {
        server.refuse(index, .protocol, .schema);
        return;
    };
    const SCHEMA := message.schema_of(E, Input, Event);
    if not reader.finish() or hello.schema != SCHEMA {
        server.refuse(index, .version, .schema);
        return;
    }
    if not manifest.is_sorted(hello.contents) {
        server.refuse(index, .protocol, .schema);
        return;
    }
    if let .some(mismatch) := manifest.compare(server.options.contents, hello.contents) {
        server.refuse(index, .content, .contents(mismatch));
        return;
    }
    if server.players_count() >= server.options.players_max {
        server.refuse(index, .full, .full);
        return;
    }
    let player := server.player_seat(index, hello.name, hello.tick);
    let welcome: message.Welcome = .{
        player,
        tick_length = server.options.tick_length.nanoseconds(),
        interval = server.options.interval,
        slots = server.slots,
        events_per_second = server.options.events_per_second,
    };
    server.happened_push(.joined(player));
    server.seat_send(index, .welcome, &welcome);
    // Whoever is there already, for a list of players.
    for other in 0 .. SEATS {
        if other != index and let .some(there) := server.seats[other].player {
            server.seat_send(index, .joined, &(there, server.seats[other].name.view()));
        }
    }
    let name := server.seats[index].name;
    server.everyone_send(.joined, &(player, name.view()), .some(index));
};

const Server.player_seat := fn(
    server: *mut Server($E, $Input, $Event, $C),
    index: u64,
    name: String,
    tick: u64,
) -> Player {
    server.players_made += 1;
    let player := Player.(server.players_made);
    let seat := &mut server.seats[index];
    seat.is_used = true;
    seat.player = .some(player);
    seat.name = chat.cleaned(chat.NAME_BYTES_MAX, name);
    if seat.name.bytes.count == 0 {
        seat.name = chat.cleaned(chat.NAME_BYTES_MAX, f"player {server.players_made}");
    }
    seat.first = tick;
    seat.newest = tick;
    seat.applied = tick;
    seat.since = context.clock.elapsed();
    let burst := convert.round_nearest(f64, server.options.events_per_second) * 2.0;
    seat.events = .create(burst, seat.since);
    log.info("a player joined", .{ player = u32.(player), name = seat.name.view() });
    server.ledger_push(.joined(player));
    context.live.set(server.object, PLAYERS, server.players_count());
    return player;
};

const Server.refuse := fn(
    server: *mut Server($E, $Input, $Event, $C),
    index: u64,
    reason: transport.Reason,
    refusal: message.Refusal,
) {
    log.info("a player was refused", .{ why = f"{refusal}" });
    context.live.add(server.object, REFUSED);
    server.seat_send(index, .refused, &refusal);
    server.seats[index].refused = .some(reason);
    server.seats[index].since = context.clock.elapsed();
};

/// Seats the host's own player, who shares the world: nothing is sent to them, and `command_give` takes their input. A
/// game for one is a host with nobody else, and costs no more. `receive` does not tell of them.
pub const Server.local_join := fn(server: *mut Server($E, $Input, $Event, $C), name: String) -> Player
requires server.seats[LOCAL].player is .none
{
    let player := server.player_seat(LOCAL, name, server.tick);
    server.everyone_send(.joined, &(player, server.seats[LOCAL].name.view()), .none);
    return player;
};

pub const Server.command_give := fn(server: *mut Server($E, $Input, $Event, $C), input: Input)
requires server.seats[LOCAL].player is .some(_)
{
    let seat := &mut server.seats[LOCAL];
    seat.newest += 1;
    _ = seat.queue.push_overwriting(.{ tick = seat.newest, input });
};

/// What the player steers: their view is around it, its `Owner` field is the game's to set. Also after a respawn.
pub const Server.entity_set := fn(
    server: *mut Server($E, $Input, $Event, $C),
    player: Player,
    entity: ?handle.Handle(E),
) {
    if let .some(seat) := server.seat_of(player) {
        seat.entity = entity;
    }
};

/// Where a player without an entity looks from, a spectator's camera.
pub const Server.eye_set := fn(server: *mut Server($E, $Input, $Event, $C), player: Player, eye: ?f32x3) {
    if let .some(seat) := server.seat_of(player) {
        seat.eye = eye;
    }
};

const Server.commands_take := fn(server: *mut Server($E, $Input, $Event, $C), index: u64, reader: *mut wire.Reader) {
    let mut run: list.Fixed(message.Command(Input), message.RUN_MAX) = .{};
    let .some(seen) := message.commands_read(reader, &mut run) else {
        server.violate(index, .malformed);
        return;
    };
    let seat := &mut server.seats[index];
    // Packets overtake each other, so an older word on what was seen counts for nothing, and 0 says nothing was.
    if seen.snapshot != 0 and seen.snapshot >= seat.acknowledged {
        let is_kept := seat.sent[..] |> iter.any(fn[seen](sent) *sent == seen.snapshot);
        if is_kept or seen.snapshot == seat.base_tick {
            seat.acknowledged = seen.snapshot;
            seat.view_take(convert.round_nearest(f64, server.tick), seen.behind);
        }
        if seen.snapshot > seat.base_tick {
            seat.base_tick = 0;
        }
    }
    // Its ticks go on with time, whatever it says: since it joined it has had no more of them than the host.
    let elapsed := (context.clock.elapsed() - seat.since).seconds() / server.options.tick_length.seconds();
    let mut broken: ?Violation = .none;
    for command in run.view() {
        // One that came before, as each does three times.
        if command.tick <= seat.newest {
            continue;
        }
        // Seen either way, so its copies in the next packets are not held against the player again.
        seat.newest = command.tick;
        if convert.round_nearest(f64, command.tick - seat.first) > elapsed + convert.round_nearest(f64, AHEAD_MAX) {
            broken = .some(.ahead);
        } else if seat.queue.push_overwriting(*command) is .some(_) {
            // They all came at once after the host stood still, and the newest say best what the player does now.
            context.live.add(server.object, COMMANDS_LOST);
        }
    }
    if let .some(violation) := broken {
        server.violate(index, violation);
    }
};

/// Where the player says it looks, held near where it looked before.
const Seat.view_take := fn(seat: *mut Seat($E, $Input), now: f64, behind: f64) {
    let claimed := convert.round_nearest(f64, seat.acknowledged) - math.min(behind, BEHIND_MAX);
    let before := seat.lag.or(now - claimed);
    let lag := before + (now - claimed - before) * 0.1;
    seat.lag = .some(lag);
    seat.view = math.clamp(claimed, now - lag - VIEW_SWING ..= now - lag + VIEW_SWING);
};

/// Counts down how many commands wait for longer than uneven packets need, and says whether one more is to run.
const Seat.waiting_note := fn(seat: *mut Seat($E, $Input)) -> b8 {
    seat.waiting_least = math.min(seat.waiting_least, seat.queue.count);
    seat.waiting_ticks += 1;
    if seat.waiting_ticks >= WAITING_TICKS {
        seat.surplus = seat.waiting_least - math.min(seat.waiting_least, WAITING_TARGET);
        seat.waiting_least = QUEUE_MAX;
        seat.waiting_ticks = 0;
    }
    if seat.surplus == 0 {
        return false;
    }
    seat.surplus -= 1;
    return true;
};

/// Runs what each player did, one command a tick, up to four after a gap and two while too many wait. `move` is the
/// function a client predicts with: it reads and writes `entity` and what it needs of the world, and draws no chance.
///
/// A player who holds back packets for half a second can so run some thirty commands at two a tick. In all they never
/// run more than the time that passed allows.
pub const Server.commands_run := fn(
    server: *mut Server($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    seconds: f32,
    $move: fn(kept: *mut world.World(E), entity: handle.Handle(E), input: *Input, seconds: f32),
) {
    @trace("replicate.host.commands") {
        for index in 0 .. SEATS {
            let earned: f64 = if server.seats[index].waiting_note() { 2.0 } else { 1.0 };
            server.seats[index].tokens = math.min(server.seats[index].tokens + earned, COMMANDS_BURST);
            while server.seats[index].tokens >= 1.0 limit iterations QUEUE_MAX {
                let seat := &mut server.seats[index];
                let .some(command) := seat.queue.pop() else {
                    break;
                };
                seat.tokens -= 1.0;
                seat.applied = command.tick;
                seat.last_input = .some(command.input);
                context.live.add(server.object, COMMANDS);
                if let .some(player) := seat.player {
                    server.ledger_push(.command(.{ player, input = command.input }));
                }
                if let .some(entity) := seat.entity and kept.contains(entity) {
                    let before := *kept[entity].at(.position);
                    move(kept, entity, &command.input, seconds);
                    if server.speed_hold(kept, entity, before, seconds) {
                        server.violate(index, .too_fast);
                    }
                }
            }
            let seat := &mut server.seats[index];
            seat.score = math.max(seat.score - seconds, 0.0);
        }
    }
};

/// Whether a command moved its entity too far. It is then set back onto the border. One that ended nowhere, at a NaN or
/// an infinity, stands where it stood, whatever `speed_max` is: nothing would ever find it again.
const Server.speed_hold := fn(
    server: *Server($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    entity: handle.Handle(E),
    before: f32x3,
    seconds: f32,
) -> b8 {
    if not kept.contains(entity) {
        return false;
    }
    let position := kept[entity].at(.position);
    let way := *position - before;
    let length := math.length(way);
    if not math.is_finite(length) {
        *position = before;
        log.error("a command moved its entity out of all numbers", .{ slot = entity.slot });
        context.live.failed(server.object, "a position that is not finite");
        return false;
    }
    let furthest := server.options.speed_max * seconds;
    if furthest <= 0.0 or length <= furthest * SPEED_SLACK {
        return false;
    }
    *position = before + way * (furthest / length);
    return true;
};

/// Sends each player what changed for them, in the ticks that have a snapshot, and whatever else waits. Call it after
/// the world stepped.
pub const Server.publish := fn(server: *mut Server($E, $Input, $Event, $C), kept: *mut world.World(E)) {
    if server.tick % u64.(server.options.interval) != 0 {
        server.carrier.flush();
        return;
    }
    @trace("replicate.host.publish") {
        if let .some(past) := &mut server.poses {
            past.capture(kept, server.tick);
        }
        let number := server.number;
        let last: ?*frame.Frame = if number > 0 { .some(&server.frames[(number - 1) % FRAMES]) } else { .none };
        let now := &mut server.frames[number % FRAMES];
        let left_out := now.capture(kept, server.options.query, last, number, server.tick);
        server.number += 1;
        if left_out > 0 {
            context.live.add(server.object, LEFT_OUT, left_out);
            context.live.failed(server.object, "more entities than `entities_max`");
        }
        for index in 0 .. LOCAL {
            if server.seats[index].player is .some(_) {
                server.snapshot_send(kept, index, number);
            }
        }
    }
    server.carrier.flush();
};

const Server.snapshot_send := fn(
    server: *mut Server($E, $Input, $Event, $C),
    kept: *world.World(E),
    index: u64,
    number: u64,
) {
    let seat := &mut server.seats[index];
    let place := number % FRAMES;
    seat.sent[place] = 0;
    server.interest_mark(kept, index, number);
    let seconds := server.options.tick_length.seconds() * f64.(server.options.interval);
    let is_affordable := seat.can_afford(server.options.bytes_per_second, seconds);
    // The base arrives for certain. What went beside it would stand on something older, as large and less likely there.
    seat.is_held = seat.base_tick != 0 and seat.acknowledged < seat.base_tick;
    if seat.is_held {
        seat.held += 1;
        context.live.add(server.object, HELD);
        return;
    }
    if not is_affordable {
        seat.skipped += 1;
        context.live.add(server.object, SKIPPED);
        return;
    }
    let .some(peer) := seat.peer else {
        return;
    };
    let mut from: ?frame.Seen = .none;
    for back in 0 .. FRAMES {
        if seat.acknowledged != 0 and seat.sent[back] == seat.acknowledged {
            from = .some(.{ frame = &server.frames[back], marks = server.marks_of(index, back) });
        }
    }
    if from is .none and seat.base_tick != 0 and seat.base_after < FRAMES - 1 {
        from = .some(.{ frame = &seat.base, marks = seat.base_marks });
    }
    let to: frame.Seen = .{ frame = &server.frames[place], marks = server.marks_of(index, place) };
    let mut out: wire.Writer = .{ bytes = server.out };
    out.byte(meta.enum_value(message.Kind.snapshot));
    out.unsigned(server.tick);
    out.unsigned(if let .some(old) := &from { server.tick - old.frame.tick } else { 0 });
    out.unsigned(seat.applied);
    // From 1, and 0 for an entity that is gone, though another may stand in its slot by now.
    out.unsigned(if let .some(row) := row_of(to.frame, seat.entity) { u64.(to.frame.slots[row]) + 1 } else { 0 });
    if let .some(sums) := &mut seat.account {
        frame.write(E, &mut out, from, to, sums);
    }
    let .some(bytes) := out.written() else {
        log.error("a snapshot does not fit a message", .{ entities = to.frame.count, most = server.out.count });
        context.live.failed(server.object, "a snapshot larger than a message");
        return;
    };
    // A whole one goes reliably however small it is, since without it the player has no world.
    let is_certain := from is .none or server.is_loss_likely(peer, bytes.count);
    let channel: transport.Channel = if is_certain { .reliable } else { .unreliable };
    if server.carrier.send(peer, channel, bytes) is .error(_) {
        return;
    }
    // A debt of one second at most, or one large snapshot would silence a player for minutes.
    seat.budget = math.max(
        seat.budget - convert.round_nearest(f64, bytes.count),
        -f64.(server.options.bytes_per_second),
    );
    seat.sent[place] = server.tick;
    seat.base_after += 1;
    if is_certain {
        seat.base.copy_from(to.frame);
        memory.copy(seat.base_marks[0 .. to.frame.count], to.marks[0 .. to.frame.count]);
        seat.base_tick = server.tick;
        seat.base_after = 0;
    }
    seat.snapshot_bytes = bytes.count;
    context.live.add(server.object, SNAPSHOTS);
    context.live.add(server.object, SNAPSHOT_BYTES, bytes.count);
};

/// Whether a snapshot of so many bytes may well not arrive whole, by what the way lost lately.
const Server.is_loss_likely := fn(server: *Server($E, $Input, $Event, $C), peer: Peer, count: u64) -> b8 {
    if count <= LARGE_BYTES {
        return false;
    }
    let .some(measured) := server.carrier.statistics(peer) else {
        return false;
    };
    return convert.round_nearest(f64, count) / PACKET_BYTES * measured.loss > LOST_PACKETS_MAX;
};

/// Where a player's entity stands in a snapshot, never where another stands that took its slot.
const row_of := fn(seen: *frame.Frame, entity: ?handle.Handle($E)) -> ?u64 {
    let held := entity?;
    return seen.row_of(held.slot, held.generation);
};

const Server.marks_of := fn(server: *Server($E, $Input, $Event, $C), index: u64, place: u64) -> Slice(*mut u8) {
    let rows := u64.(server.options.entities_max);
    return server.seats[index].marks[place * rows .. (place + 1) * rows];
};

/// Marks which rows of the newest frame a player is told of, and as what they stand to each.
const Server.interest_mark := fn(
    server: *mut Server($E, $Input, $Event, $C),
    kept: *world.World(E),
    index: u64,
    number: u64,
) {
    let seat := &server.seats[index];
    let now := &server.frames[number % FRAMES];
    let marks := server.marks_of(index, number % FRAMES);
    let before := &server.frames[(number + FRAMES - 1) % FRAMES];
    let marks_before := server.marks_of(index, (number + FRAMES - 1) % FRAMES);
    let viewer := viewer_of(seat);
    let own := row_of(now, seat.entity);
    let team := if let .some(row) := own { now.teams[row] } else { frame.NO_TEAM };
    let centre := viewer_centre(kept, &viewer);
    let mut old: u64 = 0;
    for row in 0 .. now.count {
        let slot := now.slots[row];
        // Right after joining there is no snapshot before, and its marks are another player's.
        let mut was_sent := false;
        if number > 0 and seat.sent[(number + FRAMES - 1) % FRAMES] != 0 {
            while old < before.count and before.slots[old] < slot limit iterations before.count {
                old += 1;
            }
            was_sent = old < before.count and before.slots[old] == slot
                and before.generations[old] == now.generations[row] and marks_before[old] != 0;
        }
        let relation: frame.Relation = if own == .some(row) or now.owners[row] == u32.(viewer.player) {
            .owner
        } else if team != frame.NO_TEAM and now.teams[row] == team {
            .ally
        } else {
            .other
        };
        let entity: handle.Handle(E) = .{ slot, generation = now.generations[row] };
        let is_told := relation == .owner or server.is_of_interest(kept, &viewer, centre, entity, was_sent);
        marks[row] = if is_told { frame.mark_of(relation) } else { 0 };
    }
};

const viewer_of := fn(seat: *Seat($E, $Input)) -> Viewer(E) {
    return .{ player = seat.player.or(Player.(0)), entity = seat.entity, eye = seat.eye };
};

const viewer_centre := fn(kept: *world.World($E), viewer: *Viewer(E)) -> ?f32x3 {
    if viewer.eye is .some(_) {
        return viewer.eye;
    }
    if let .some(entity) := viewer.entity and let .some(row) := kept.find(entity) {
        return .some(row.transform().position);
    }
    return .none;
};

const Server.is_of_interest := fn(
    server: *Server($E, $Input, $Event, $C),
    kept: *world.World(E),
    viewer: *Viewer(E),
    centre: ?f32x3,
    entity: handle.Handle(E),
    was_sent: b8,
) -> b8 {
    return switch server.options.interest {
        case .everything { true }
        case .near(near) {
            if let .some(from) := centre and let .some(row) := kept.find(entity) {
                let reach := near.radius * (if was_sent { 1.0 + near.band } else { 1.0 });
                let way := row.transform().position - from;
                math.dot(way, way) <= reach * reach
            } else {
                false
            }
        }
        case .custom(rule) { rule(kept, viewer, entity, was_sent) }
    };
};

// EVENTS

pub const Audience := union {
    everyone;
    player: Player;
    everyone_but: Player;
};

/// Tells players something that is no part of the world: a line, a sound, the end of a round. It arrives, in order.
pub const Server.tell := fn(server: *mut Server($E, $Input, $Event, $C), to: Audience, event: Event) {
    for index in 0 .. LOCAL {
        let .some(player) := server.seats[index].player else {
            continue;
        };
        let is_meant := switch to {
            case .everyone { true }
            case .player(one) { one == player }
            case .everyone_but(one) { one != player }
        };
        if is_meant {
            server.seat_send(index, .told, &event);
        }
    }
};

/// What still fits on the way to a player.
pub const Room := struct {
    messages: u64 = 0;
    bytes: u64 = 0;
};

/// For what is long and goes in parts, a part whenever there is room. None for one who is gone and for the host's own.
pub const Server.room := fn(server: *Server($E, $Input, $Event, $C), player: Player) -> Room {
    for seat in server.seats {
        if seat.player == .some(player) and let .some(peer) := seat.peer
            and let .some(measured) := server.carrier.statistics(peer) {
                return .{ messages = measured.free_messages, bytes = measured.free_bytes };
            }
    }
    return .{};
};

/// How an event names an entity.
pub const Server.reference := fn(_: *Server($E, $Input, $Event, $C), entity: handle.Handle(E)) -> frame.Reference {
    return .{ slot = entity.slot, generation = entity.generation };
};

/// The entity a player's event names, the one way from a `Reference` to a handle. `.none` when it is gone, when its
/// slot is another's by now, and when that player was told of it neither in the last `FRAMES` snapshots nor in the last
/// one sent reliably: a player who names what they cannot know guesses. The game still decides whether the player may
/// do with it what the event says.
pub const Server.entity := fn(
    server: *Server($E, $Input, $Event, $C),
    kept: *world.World(E),
    player: Player,
    named: frame.Reference,
) -> ?handle.Handle(E) {
    // No entity has generation 0, and a handle that says so is no handle.
    if named.generation == 0 or named.slot >= server.slots {
        return .none;
    }
    let entity: handle.Handle(E) = .{ slot = named.slot, generation = named.generation };
    if not kept.contains(entity) {
        return .none;
    }
    for index in 0 .. SEATS {
        let seat := &server.seats[index];
        if seat.player != .some(player) {
            continue;
        }
        // The host's own player has the world itself.
        if index == LOCAL {
            return .some(entity);
        }
        for back in 0 .. FRAMES {
            if seat.sent[back] != 0 and let .some(row) := row_of(&server.frames[back], .some(entity))
                and server.marks_of(index, back)[row] != 0 {
                    return .some(entity);
                }
        }
        if seat.base_tick != 0 and let .some(row) := row_of(&seat.base, .some(entity)) and seat.base_marks[row] != 0 {
            return .some(entity);
        }
    }
    return .none;
};

const Server.everyone_send := fn(
    server: *mut Server($E, $Input, $Event, $C),
    kind: message.Kind,
    body: *$T,
    but: ?u64,
) {
    for index in 0 .. LOCAL {
        if server.seats[index].player is .some(_) and but != .some(index) {
            server.seat_send(index, kind, body);
        }
    }
};

const Server.seat_send := fn(server: *mut Server($E, $Input, $Event, $C), index: u64, kind: message.Kind, body: *$T) {
    let .some(peer) := server.seats[index].peer else {
        return;
    };
    let mut out: wire.Writer = .{ bytes = server.out };
    out.byte(meta.enum_value(kind));
    if plain.plain_write(&mut out, body) is .error(_) {
        log.error("an event with a number that is not finite is not sent", .{ kind });
        return;
    }
    let .some(bytes) := out.written() else {
        log.error("an event does not fit a message", .{ kind, most = server.out.count });
        return;
    };
    // One that is gone or does not read is told of by the next `receive`.
    if let .error(failure) := server.carrier.send(peer, .reliable, bytes) {
        log.debug(
            "a player could not be told",
            .{ kind, name = server.seats[index].name.view(), why = f"{failure:?}" },
        );
    }
};

// SHOTS

/// Puts the world where the player saw it when they sent the command that runs, but for their own entity. Hold every
/// question about the shot against it, and end it with `view_end`.
///
/// The player's word counts only within what the host measures: no further back than the round trip to them and the
/// delay an honest client draws with on such a connection. Who makes their connection slower still gains that much.
pub const Server.view_begin := fn(
    server: *mut Server($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    player: Player,
) -> Result(rewind.View, rewind.ViewError)
requires server.options.poses > 0
{
    let now := convert.round_nearest(f64, server.tick);
    let mut seen := now;
    let mut entity: ?handle.Handle(E) = .none;
    if let .some(seat) := server.seat_find(player) {
        entity = seat.entity;
        // Who has answered no snapshot sees nothing that could lie in the past.
        if seat.peer is .some(_) and seat.lag is .some(_) {
            seen = math.max(math.min(seat.view, now), now - server.view_furthest(seat));
        }
    }
    let .some(past) := &mut server.poses else {
        return .error(.too_old);
    };
    return past.view_begin(kept, seen, entity);
};

/// In ticks: the way there and back, one interval until the next snapshot, and what a client's view keeps as a reserve,
/// which is the interval and more on an uneven connection.
const Server.view_furthest := fn(server: *Server($E, $Input, $Event, $C), seat: *Seat(E, Input)) -> f64 {
    let interval := convert.round_nearest(f64, server.options.interval);
    let tick := server.options.tick_length.seconds();
    let mut travel := TRAVEL_MAX;
    let mut jitter: f64 = 0.0;
    if let .some(peer) := seat.peer and let .some(measured) := server.carrier.statistics(peer) {
        jitter = measured.jitter.seconds() / tick;
        travel = math.min(measured.round_trip.seconds() / tick + 2.0 * jitter, TRAVEL_MAX);
    }
    return travel + interval + math.min(interval + 4.0 * jitter + VIEW_SWING, BEHIND_MAX);
};

pub const Server.view_end := fn(
    server: *mut Server($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    view: rewind.View,
) {
    if let .some(past) := &mut server.poses {
        past.view_end(kept, view);
    }
};

// LOOKING AT IT

/// Why a player sees an entity or does not.
pub const Why := union {
    /// Told of it, and what they are to it, which decides the fields.
    told: frame.Relation;
    not_playing;
    /// The entity is gone, or `Options.query` does not name it.
    not_replicated;
    /// `Options.entities_max` was reached before it.
    no_room;
    /// `Options.interest` said no.
    not_of_interest;
    /// The last snapshot stayed here: the player's bytes were used up.
    over_budget;
    /// The last snapshot stayed here: a large one before it is on its way and has to arrive first.
    held;
    /// Sent, and no word yet that it came.
    not_acknowledged;
};

/// About the last snapshot.
pub const Server.why := fn(
    server: *Server($E, $Input, $Event, $C),
    kept: *world.World(E),
    player: Player,
    entity: handle.Handle(E),
) -> Why {
    for index in 0 .. LOCAL {
        let seat := &server.seats[index];
        if seat.player != .some(player) or server.number == 0 {
            continue;
        }
        let place := (server.number - 1) % FRAMES;
        let now := &server.frames[place];
        let .some(row) := row_of(now, .some(entity)) else {
            let is_named := kept.contains(entity) and kept.matches(entity.slot, &server.options.query);
            return if is_named and now.count == now.slots.count { .no_room } else { .not_replicated };
        };
        let mark := server.marks_of(index, place)[row];
        if mark == 0 {
            return .not_of_interest;
        }
        if seat.sent[place] == 0 {
            return if seat.is_held { .held } else { .over_budget };
        }
        if seat.acknowledged == 0 {
            return .not_acknowledged;
        }
        return .told(frame.Relation.from_value(mark - 1).or(.other));
    }
    return .not_playing;
};

/// One player, for a list of them and for a debug window.
pub const PlayerRow := struct(E: type) {
    player: Player;
    name: String;
    is_local: b8;
    entity: ?handle.Handle(E);
    key: ?identity.PublicKey;
    connection: ?transport.Statistics;
    /// The player's own tick whose command ran last, and how many wait.
    applied: u64;
    waiting: u64;
    acknowledged: u64;
    /// How far back in time the player sees the others, on average.
    behind_ticks: f64;
    snapshot_bytes: u64;
    /// Snapshots that were not sent, for the player's bytes were used up.
    skipped: u64;
    /// Snapshots that were not sent, for a large one was on its way.
    held: u64;
    /// Events that came too fast or were too many to read.
    dropped: u64;
    /// By `Violation`, in its order.
    violations: u64[3];
    /// Less one a second. At `violations_max` the player goes.
    score: f32;
};

pub const Server.players := fn(
    server: *Server($E, $Input, $Event, $C),
    into: *mut arena.Arena,
) -> Result(Slice(*PlayerRow(E)), arena.OutOfMemory) {
    let mut rows := list.DynamicArray(PlayerRow(E)).create(into);
    for index in 0 .. SEATS {
        let seat := &server.seats[index];
        let .some(player) := seat.player else {
            continue;
        };
        rows.push(
            .{
                player,
                name = seat.name.view(),
                is_local = index == LOCAL,
                entity = seat.entity,
                key = if let .some(peer) := seat.peer { server.carrier.identity_of(peer) } else { .none },
                connection = if let .some(peer) := seat.peer { server.carrier.statistics(peer) } else { .none },
                applied = seat.applied,
                waiting = seat.queue.count,
                acknowledged = seat.acknowledged,
                behind_ticks = seat.lag.or(0.0),
                snapshot_bytes = seat.snapshot_bytes,
                skipped = seat.skipped,
                held = seat.held,
                dropped = seat.dropped,
                violations = seat.violations,
                score = seat.score,
            },
        )!;
    }
    return .value(rows.items);
};

/// What a player did last.
pub const Server.input_of := fn(server: *Server($E, $Input, $Event, $C), player: Player) -> ?Input {
    let .some(seat) := server.seat_find(player) else {
        return .none;
    };
    return seat.last_input;
};

/// Bytes since a player joined, by what they went to.
pub const Cost := struct {
    /// The entity's `kind`, by its place in the enum.
    kind: u64;
    /// Empty for what stands around the fields: which entity it is and which fields follow.
    field: String;
    bytes: u64;
};

/// The most expensive first, for one player or for all.
pub const Server.costs := fn(
    server: *Server($E, $Input, $Event, $C),
    player: ?Player,
    into: *mut arena.Arena,
) -> Result(Slice(*Cost), arena.OutOfMemory) {
    const COLUMNS := frame.columns_of(E);
    let mut costs := list.DynamicArray(Cost).create(into);
    for kind in 0 .. frame.kinds_of(E) {
        for column in 0 ..= COLUMNS.count {
            let mut bytes: u64 = 0;
            for seat in server.seats {
                if seat.player is .some(_) and (player is .none or seat.player == player)
                    and let .some(sums) := &seat.account {
                        bytes += sums.read(kind, if column < COLUMNS.count { .some(column) } else { .none });
                    }
            }
            if bytes > 0 {
                let field := if column < COLUMNS.count { COLUMNS[column].field.name } else { "" };
                costs.push(.{ kind, field, bytes })!;
            }
        }
    }
    slice.sort_by(costs.items, fn(left, right) left.bytes > right.bytes);
    return .value(costs.items);
};

/// `host: 3 players, 41 entities, 180 B snapshots`, for a line of an overlay.
pub const Server.format := fn(
    server: *Server($E, $Input, $Event, $C),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    let entities := if server.number > 0 { server.frames[(server.number - 1) % FRAMES].count } else { 0 };
    let mut bytes: u64 = 0;
    for seat in server.seats {
        bytes += seat.snapshot_bytes;
    }
    out.write(f"{server.options.name}: {server.players_count()} players, {entities} entities, {bytes} B snapshots")!;
};

/// What holds between two ticks. An `#invariant` of the game calls it.
pub const Server.verify := fn(server: *Server($E, $Input, $Event, $C)) -> Result(void, union { broken: list.Broken; }) {
    let mut remote: u32 = 0;
    for index in 0 .. SEATS {
        let seat := &server.seats[index];
        if index != LOCAL and seat.player is .some(_) {
            remote += 1;
            if seat.peer is .none {
                return .error(.broken(.{ rule = "a player without a connection", position = index }));
            }
        }
        if index == LOCAL and seat.peer is .some(_) {
            return .error(.broken(.{ rule = "the host's own player has a connection", position = index }));
        }
        if seat.applied > seat.newest {
            return .error(.broken(.{ rule = "a command ran before it came", position = index }));
        }
    }
    if remote > server.options.players_max {
        return .error(.broken(.{ rule = "more players than allowed", position = u64.(remote) }));
    }
    return .value(.{});
};
