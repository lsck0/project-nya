//! A player's side: it runs their own commands at once without waiting for the host, and draws everything else a little
//! in the past, between two snapshots, so it moves evenly however they arrive.
//!
//! ```nya
//! monsters.begin();
//! for happened in client.receive(&mut monsters, knight_move) {
//!     if let .told(event) := *happened { event_show(event); }
//! }
//! client.play(&mut monsters, input_read(), knight_move);
//! monsters.step(tick.seconds);
//! ```
//!
//! `knight_move` is the one function the host runs too. Where the host found something else than the player's machine
//! did, the entity goes back to that tick and the commands since run again.
scope client;

const app := scope "engine/app";
const arena := scope "std/arena";
const chat := scope "engine/replicate/chat";
const container := scope "std/container";
const convert := scope "std/convert";
const error := scope "std/error";
const frame := scope "engine/replicate/frame";
const handle := scope "std/handle";
const io := scope "std/io";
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

/// Snapshots kept, as many as the host goes back for a difference.
const FRAMES: u64 = 32;
/// Own ticks kept to run again: two seconds, more than any connection worth playing on takes to answer.
const HISTORY: u64 = 128;
const PLAYERS_LISTED: u64 = 64;

/// How far behind the newest snapshot the others are drawn, in ticks: as little as their coming allows.
const DELAY_MIN: f64 = 1.0;
const DELAY_MAX: f64 = 30.0;
/// Further off than this the view jumps, and nearer it runs a tenth faster or slower until it is right.
const RESYNC: f64 = 8.0;
const DRIFT_MAX: f64 = 0.1;
/// Tick lengths a host may state, a 240th to a 10th of a second.
const TICK_SHORTEST: s64 = 4166666;
const TICK_LONGEST: s64 = 100000000;

pub const State := enum u8 {
    offline;
    /// The connection is being made.
    connecting;
    /// Connected, and the host has not said yet whether it lets this player in.
    greeting;
    playing;
};

pub const Options := struct {
    name: String = "player";
    contents: Slice(*manifest.Entry) = .{};
    entities_max: u32 = 2048;
    /// The step this program ticks with.
    tick_length: time.Duration = time.milliseconds(16);
    /// How long something is carried on by its velocity when snapshots stop, before it stands still.
    carried_on: time.Duration = time.milliseconds(100);
};

pub const Happened := union(Event: type) {
    playing: Player;
    /// The game is over for this player, and `Client.refusal` may say more.
    ended: transport.Reason;
    joined: struct { player: Player; name: chat.Name; };
    left: Player;
    told: Event;
};

const Local := struct(E: type) {
    entity: ?handle.Handle(E) = .none;
    /// The host's, so one slot used again is another entity.
    generation: u32 = 0;
};

const SNAPSHOTS: u64 = 0;
const ENTITIES: u64 = 1;
const CORRECTIONS: u64 = 2;
const RUN_AGAIN: u64 = 3;
const LATE: u64 = 4;
const REFUSED: u64 = 5;
const DELAY: u64 = 6;

const CLIENT: live.Kind = .{
    name = "replicate client",
    numbers = .{
        .{ name = "snapshots" },
        .{ name = "entities" },
        .{ name = "corrections" },
        .{ name = "commands run again" },
        .{ name = "snapshots too late" },
        .{ name = "snapshots refused" },
        .{ name = "microseconds behind" },
    },
    states = .{ "offline", "connecting", "greeting", "playing" },
};

pub const Listed := struct { player: Player; name: chat.Name; };

/// A command and the step of the game's clock that gave it, 0 outside of any. The client's own count of commands is
/// another one, since a game may run before it joins and goes faster or slower.
const Played := struct(Input: type) {
    command: message.Command(Input);
    step: u64;
};

/// The type parameters are those of the host's `Server`, `C` aside.
pub const Client := struct(E: type, Input: type, Event: type, C: type) {
    options: Options;
    carrier: *mut C;
    object: live.Object;
    state: State = .connecting;
    peer: ?transport.Peer = .none;
    player: ?Player = .none;
    refused: ?message.Refusal = .none;
    ended: ?transport.Reason = .none;
    players: list.Fixed(Listed, PLAYERS_LISTED) = .{};
    // Snapshots.
    frames: Slice(*mut frame.Frame);
    marks: Slice(*mut u8);
    /// Snapshots taken in, so the newest lies at one less.
    number: u64 = 0;
    interval: u32 = 1;
    /// The pace the host takes events at, half of what it takes at once, so a bunch on the way stays within it.
    pace: f64 = 0.0;
    events: rate.TokenBucket = .{ tokens = 0.0, refilled = .{} };
    slots: u32 = 0;
    host_tick_length: time.Duration = .{};
    /// By the host's slot.
    locals: Slice(*mut Local(E));
    /// By the slot of the entity here: one more than the host's slot it stands for, 0 for none. An entry of an entity
    /// that went is no harm, for `reference` checks it against `locals`.
    host_slots: Slice(*mut u32);
    own_slot: ?u32 = .none;
    // Prediction.
    tick: u64 = 0;
    commands: container.Ring(Played(Input), HISTORY) = .{};
    trail: rewind.Trail(E);
    corrections: u64 = 0;
    corrected_last: ?Correction = .none;
    // The clock of what is drawn, in the host's ticks.
    arrived: u64 = 0;
    gap: f64 = 1.0;
    jitter: f64 = 0.0;
    delay: f64 = DELAY_MIN * 2.0;
    view: ?f64 = .none;
    /// What `receive` returns and the refusal, emptied by the next one.
    round: arena.Arena;
    happened: list.DynamicArray(Happened(Event)) = .{};
    kept_refusal: arena.Arena;
    out: Slice(*mut u8);
} requires C: transport.Carrier and message.is_input(Input) and plain.is_plain(Event);

/// Where the player's machine and the host differed.
pub const Correction := struct {
    tick: u64;
    field: String;
    /// How far the entity stood off.
    distance: f32;
    run_again: u64;
};

/// `carrier` is on its way to a host already, an endpoint after `connect`.
pub const Client.create := fn(
    into: *mut arena.Arena,
    kept: *world.World($E),
    carrier: *mut $C,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Client(E, $Input, $Event, C), arena.OutOfMemory)
requires manifest.is_sorted(options.contents)
{
    let rows := u64.(options.entities_max);
    let frames := into.push_slice(frame.Frame, FRAMES)!;
    for one in frames {
        *one = frame.Frame.create(into, E, rows)!;
    }
    let marks := into.push_slice(u8, rows * FRAMES)!;
    let locals := into.push_slice(Local(E), kept.statistics().capacity)!;
    let host_slots := into.push_slice(u32, kept.statistics().capacity)!;
    // The client follows the one entity it controls, so a step of the trail keeps one.
    let trail := rewind.Trail(E).create(into, convert.exact(u32, HISTORY), 1)!;
    let out := into.push_uninitialized(u8, message.HELLO_BYTES_MAX)!;
    let mut round := arena.Arena.create(
        .{ name = "replicate client round", capacity_bytes = 16 * memory.MEBIBYTE },
        site,
    )!;
    defer(.error) round.destroy(site);
    let kept_refusal := arena.Arena.create(.{ name = "replicate refusal", capacity_bytes = memory.MEBIBYTE }, site)!;
    let object := context.live.open(&CLIENT, options.name, site);
    context.live.capacity_set(object, ENTITIES, rows);
    context.live.state_set(object, meta.enum_value(State.connecting));
    return .value(.{ options, carrier, object, frames, marks, locals, host_slots, trail, round, kept_refusal, out });
};

/// Leaves the host and takes what it had sent out of the world. The carrier stays its owner's.
#resource.Release
pub const Client.close := fn(
    client: *mut Client($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    site: meta.Location = meta.caller(),
) {
    if let .some(peer) := client.peer {
        client.carrier.disconnect(peer, .requested);
        client.carrier.flush();
    }
    client.world_clear(kept);
    context.live.close(client.object, site);
    client.round.destroy(site);
    client.kept_refusal.destroy(site);
};

const Client.world_clear := fn(client: *mut Client($E, $Input, $Event, $C), kept: *mut world.World(E)) {
    for local in client.locals {
        if let .some(entity) := local.entity and kept.contains(entity) {
            kept.despawn(entity);
        }
        *local = .{};
    }
    client.own_slot = .none;
    client.number = 0;
    client.view = .none;
    client.trail.clear();
    client.commands.clear();
    client.players.clear();
};

const Client.state_set := fn(client: *mut Client($E, $Input, $Event, $C), state: State) {
    client.state = state;
    context.live.state_set(client.object, meta.enum_value(state));
};

/// Takes in what the host sent and moves the view on by a tick. Call it once a tick, after `World.begin` and before
/// `play`. What it returns stands until the next call.
pub const Client.receive := fn(
    client: *mut Client($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    $move: fn(kept: *mut world.World(E), entity: handle.Handle(E), input: *Input, seconds: f32),
) -> Slice(*Happened(Event)) {
    client.round.reset();
    client.happened = .create(&mut client.round);
    client.arrived += 1;
    @trace("replicate.client.receive") {
        while let .some(event) := client.carrier.poll() limit none {
            switch event {
                case .connected(peer): {
                    client.peer = .some(peer);
                    client.hello_send(peer);
                };
                case .message(arrived): {
                    if client.peer == .some(arrived.0) {
                        client.message_take(kept, arrived.1, move);
                    }
                };
                case .disconnected(gone): { client.end(kept, gone.1); };
            }
        }
        client.view_step(kept);
    }
    return client.happened.items;
};

const Client.end := fn(
    client: *mut Client($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    reason: transport.Reason,
) {
    if client.state == .offline {
        return;
    }
    log.info("the game with the host is over", .{ reason });
    client.world_clear(kept);
    client.peer = .none;
    client.player = .none;
    client.ended = .some(reason);
    client.state_set(.offline);
    _ = client.happened.push(.ended(reason));
};

const Client.hello_send := fn(client: *mut Client($E, $Input, $Event, $C), peer: transport.Peer) {
    let hello: message.Hello = .{
        schema = message.schema_of(E, Input, Event),
        name = client.options.name,
        tick = client.tick,
        contents = client.options.contents,
    };
    let mut out: wire.Writer = .{ bytes = client.out };
    out.byte(meta.enum_value(message.Kind.hello));
    out.unsigned(u64.(message.VERSION));
    _ = plain.plain_write(&mut out, &hello);
    let .some(bytes) := out.written() else {
        log.error("the greeting is too long", .{ contents = client.options.contents.count, most = client.out.count });
        return;
    };
    if client.carrier.send(peer, .reliable, bytes) is .value(_) {
        client.state_set(.greeting);
    }
};

const Client.message_take := fn(
    client: *mut Client($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    arrived: transport.Message,
    $move: fn(kept: *mut world.World(E), entity: handle.Handle(E), input: *Input, seconds: f32),
) {
    let mut reader: wire.Reader = .{ bytes = arrived.bytes };
    let kind := message.Kind.from_value(reader.byte());
    let is_known := switch kind {
        case .some(.snapshot): {
            // One may overtake the welcome, and without that nothing is known of its slots.
            if client.state == .playing {
                client.snapshot_take(kept, &mut reader, move);
            }
            true
        };
        case .some(.welcome): { client.welcome_take(&mut reader) };
        case .some(.refused): {
            client.kept_refusal.reset();
            let refusal := whole(message.Refusal, &mut reader, &mut client.kept_refusal);
            if let .some(why) := refusal {
                log.warn("the host does not let this player in", .{ why = f"{why}" });
                client.refused = refusal;
                let reason: transport.Reason = switch why {
                    case .version, .schema: { .version };
                    case .contents: { .content };
                    case .full: { .full };
                };
                if let .some(peer) := client.peer {
                    client.carrier.disconnect(peer, .requested);
                }
                client.end(kept, reason);
            }
            refusal is .some(_)
        };
        case .some(.joined): {
            if let .some(who) := whole((Player, String), &mut reader, &mut client.round) {
                let name := chat.cleaned(chat.NAME_BYTES_MAX, who.1);
                if client.players.push(.{ player = who.0, name }) is .error(_) {
                    log.debug("more players than are listed", .{ most = PLAYERS_LISTED });
                }
                _ = client.happened.push(.joined(.{ player = who.0, name }));
                true
            } else {
                false
            }
        };
        case .some(.left): {
            if let .some(player) := whole(Player, &mut reader, &mut client.round) {
                client.players.retain(fn[player](listed) listed.player != player);
                _ = client.happened.push(.left(player));
                true
            } else {
                false
            }
        };
        case .some(.told): {
            if let .some(event) := whole(Event, &mut reader, &mut client.round) {
                _ = client.happened.push(.told(event));
                true
            } else {
                false
            }
        };
        case _: { false };
    };
    if not is_known {
        log.warn("the host sent what this game does not know", .{ kind, bytes = arrived.bytes.count });
        context.live.add(client.object, REFUSED);
    }
};

/// A message that is a `T` and nothing after it.
const whole := fn(T: type, reader: *mut wire.Reader, into: *mut arena.Arena) -> ?T {
    let read := plain.plain_read(T, reader, into).value()?;
    return if reader.finish() { .some(read) } else { .none };
};

const Client.welcome_take := fn(client: *mut Client($E, $Input, $Event, $C), reader: *mut wire.Reader) -> b8 {
    let .some(welcome) := whole(message.Welcome, reader, &mut client.round) else {
        return false;
    };
    let is_sane := welcome.tick_length >= TICK_SHORTEST and welcome.tick_length <= TICK_LONGEST
        and welcome.interval > 0 and u64.(welcome.slots) <= client.locals.count;
    if client.state != .greeting or not is_sane {
        return false;
    }
    client.player = .some(welcome.player);
    client.interval = welcome.interval;
    client.slots = welcome.slots;
    client.pace = convert.round_nearest(f64, welcome.events_per_second);
    client.events = .create(client.pace, context.clock.elapsed());
    client.gap = f64.(welcome.interval);
    client.host_tick_length = .{ count = welcome.tick_length };
    client.state_set(.playing);
    if client.host_tick_length != client.options.tick_length {
        // Commands would come too fast or too slow, one for each tick of this program.
        log.warn(
            "the host ticks at another rate",
            .{ host = client.host_tick_length, here = client.options.tick_length },
        );
    }
    log.info("playing", .{ player = u32.(welcome.player) });
    _ = client.happened.push(.playing(welcome.player));
    return true;
};

// SNAPSHOTS

const Client.marks_of := fn(client: *Client($E, $Input, $Event, $C), place: u64) -> Slice(*mut u8) {
    let rows := u64.(client.options.entities_max);
    return client.marks[place * rows .. (place + 1) * rows];
};

const Client.seen_at := fn(client: *Client($E, $Input, $Event, $C), place: u64) -> frame.Seen {
    return .{ frame = &client.frames[place], marks = client.marks_of(place) };
};

/// The newest snapshot, `.none` before the first.
const Client.seen_newest := fn(client: *Client($E, $Input, $Event, $C)) -> ?frame.Seen {
    return if client.number == 0 { .none } else { .some(client.seen_at((client.number - 1) % FRAMES)) };
};

const Client.snapshot_take := fn(
    client: *mut Client($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    reader: *mut wire.Reader,
    $move: fn(kept: *mut world.World(E), entity: handle.Handle(E), input: *Input, seconds: f32),
) {
    let tick := reader.unsigned();
    let back := reader.unsigned();
    let applied := reader.unsigned();
    let own := reader.bounded(u64.(client.slots));
    let newest := if let .some(seen) := client.seen_newest() { seen.frame.tick } else { 0 };
    // A host answers no command that was not given, and a trail that believed it would have no next tick. No snapshot
    // stands on tick 0, which marks a frame without one.
    if reader.is_broken or tick == 0 or back >= tick or applied > client.tick {
        context.live.add(client.object, REFUSED);
        return;
    }
    if tick <= newest {
        context.live.add(client.object, LATE);
        return;
    }
    let place := client.number % FRAMES;
    let mut from: ?frame.Seen = .none;
    if back > 0 {
        for index in 0 .. math.min(client.number, FRAMES) {
            if index != place and client.frames[index].tick == tick - back {
                from = .some(client.seen_at(index));
            }
        }
        if from is .none {
            // The host counts on a snapshot this side has dropped. It learns so from the next command.
            context.live.add(client.object, REFUSED);
            log.debug("a snapshot stands on one that is gone", .{ tick, on = tick - back });
            return;
        }
    }
    let into := &mut client.frames[place];
    // Whatever it held is gone, also when what follows is refused.
    into.tick = 0;
    if not frame.read(E, reader, from, into, client.marks_of(place), u64.(client.slots)) {
        log.warn("a snapshot was refused", .{ tick });
        context.live.add(client.object, REFUSED);
        return;
    }
    into.tick = tick;
    client.arrival_note(tick, newest);
    let before := client.seen_newest();
    client.number += 1;
    context.live.add(client.object, SNAPSHOTS);
    context.live.set(client.object, ENTITIES, into.count);
    client.own_slot = if own == 0 { .none } else { .some(convert.exact(u32, own - 1)) };
    let now := client.seen_at(place);
    if let .some(old) := before {
        client.left_remove(kept, &old, &now);
    }
    for row in 0 .. now.frame.count {
        client.row_take(kept, &now, row, applied, move);
    }
};

/// Takes out what the host no longer tells of.
const Client.left_remove := fn(
    client: *mut Client($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    old: *frame.Seen,
    now: *frame.Seen,
) {
    for old_row in 0 .. old.frame.count {
        let slot := old.frame.slots[old_row];
        if now.frame.row_of(slot, old.frame.generations[old_row]) is .some(_) {
            continue;
        }
        let local := &mut client.locals[slot];
        if let .some(entity) := local.entity and kept.contains(entity) {
            kept.despawn(entity);
        }
        *local = .{};
    }
};

const Client.row_take := fn(
    client: *mut Client($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    now: *frame.Seen,
    row: u64,
    applied: u64,
    $move: fn(kept: *mut world.World(E), entity: handle.Handle(E), input: *Input, seconds: f32),
) {
    let slot := now.frame.slots[row];
    let is_own := client.own_slot == .some(slot);
    let local := &mut client.locals[slot];
    let mut is_there := if let .some(entity) := local.entity { kept.contains(entity) } else { false };
    if let .some(entity) := local.entity and is_there and local.generation != now.frame.generations[row] {
        // The slot is another entity's by now, and the snapshot that would have said so was lost.
        kept.despawn(entity);
        is_there = false;
    }
    if not is_there {
        let mut parts := meta.unwritten(convert.Parts(E));
        unroll for field in meta.fields(convert.Parts(E)) {
            meta.field_set(&mut parts, field, meta.field_default(field).or(meta.default(field.type)));
        }
        let .some(fresh) := convert.checked(E, parts) else {
            log.error("an entity of defaults breaks its type's `requires`, so none can be made here", .{ slot });
            return;
        };
        switch kept.spawn(fresh) {
            case .value(entity): {
                *local = .{ entity = .some(entity), generation = now.frame.generations[row] };
                client.host_slots[u64.(entity.slot)] = slot + 1;
                frame.row_apply(now, row, kept[entity], .all);
            };
            case .error(failure): {
                log.error("the host's entity has no room here", .{ slot, why = f"{failure:?}" });
                return;
            };
        }
    }
    let .some(entity) := local.entity else {
        return;
    };
    let status := kept[entity].at(.status);
    // The view places the others, and `step` keeps its hands off.
    *status = if is_own { status.without(.driven) } else { status.with(.driven) };
    if is_own {
        client.reconcile(kept, now, row, entity, applied, move);
    } else {
        frame.row_apply(now, row, kept[entity], .other);
    }
};

/// Holds the player's own entity against what the host made of the same commands.
const Client.reconcile := fn(
    client: *mut Client($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    now: *frame.Seen,
    row: u64,
    entity: handle.Handle(E),
    applied: u64,
    $move: fn(kept: *mut world.World(E), entity: handle.Handle(E), input: *Input, seconds: f32),
) {
    let guessed := client.trail.row(applied, entity);
    let mut field: String = "";
    if let .some(mine) := guessed {
        let .some(column) := frame.row_difference(now, row, mine) else {
            return;
        };
        field = frame.columns_of(E)[column].field.name;
    }
    @trace("replicate.client.correct") {
        let stood := *kept[entity].at(.position);
        // What no snapshot carries goes back too, a cooldown or a step's phase.
        _ = client.trail.restore(kept, applied);
        frame.row_apply(now, row, kept[entity], .all);
        client.trail.capture(kept, applied, slice.of_one(&entity));
        let mut run_again: u64 = 0;
        for played in client.commands {
            let command := &played.command;
            if command.tick > applied and kept.contains(entity) {
                let before := app.running_again_set(.some(played.step));
                defer _ = app.running_again_set(before);
                move(kept, entity, &command.input, client.step_seconds());
                client.trail.capture(kept, command.tick, slice.of_one(&entity));
                run_again += 1;
            }
        }
        // The first snapshot of an entity corrects nothing, there was no guess.
        if guessed is .some(_) and kept.contains(entity) {
            let distance := math.length(*kept[entity].at(.position) - stood);
            client.corrections += 1;
            client.corrected_last = .some(.{ tick = applied, field, distance, run_again });
            context.live.add(client.object, CORRECTIONS);
            context.live.add(client.object, RUN_AGAIN, run_again);
            log.debug("the host corrected this player", .{ tick = applied, field, distance, run_again });
        }
    }
};

const Client.step_seconds := fn(client: *Client($E, $Input, $Event, $C)) -> f32 {
    return convert.round_nearest(f32, client.options.tick_length.seconds());
};

// COMMANDS

/// Runs the player's input for this tick at once, and sends it with the last few, so a lost packet costs nothing.
///
/// Call it from a system of the game's clock. When the host found something else, the input runs again as that step.
pub const Client.play := fn(
    client: *mut Client($E, $Input, $Event, $C),
    kept: *mut world.World(E),
    input: Input,
    $move: fn(kept: *mut world.World(E), entity: handle.Handle(E), input: *Input, seconds: f32),
) {
    client.tick += 1;
    let .some(peer) := client.peer else {
        return;
    };
    if client.state != .playing {
        client.carrier.flush();
        return;
    }
    let step := if let .some(tick) := app.tick_now() { tick.number } else { 0 };
    _ = client.commands.push_overwriting(.{ command = .{ tick = client.tick, input }, step });
    if let .some(entity) := client.own_entity() and kept.contains(entity) {
        move(kept, entity, &input, client.step_seconds());
        client.trail.capture(kept, client.tick, slice.of_one(&entity));
    }
    let count := math.min(client.commands.count, message.RUN_MAX);
    let mut run: list.Fixed(message.Command(Input), message.RUN_MAX) = .{};
    for index in client.commands.count - count .. client.commands.count {
        _ = run.push(client.commands[index].command);
    }
    let newest := if let .some(seen) := client.seen_newest() { seen.frame.tick } else { 0 };
    let behind := math.max(convert.round_nearest(f64, newest) - client.view.or(0.0), 0.0);
    let mut out: wire.Writer = .{ bytes = client.out };
    if message.commands_write(&mut out, .{ snapshot = newest, behind }, run.view()) is .error(_) {
        log.error("an input with a number that is not finite is not sent", .{ tick = client.tick });
    } else if let .some(bytes) := out.written() {
        // One that is lost or refused goes again with the next three.
        _ = client.carrier.send(peer, .unreliable, bytes);
    } else {
        log.error("an input does not fit a message", .{ most = client.out.count });
    }
    client.carrier.flush();
};

/// Tells the host something. It arrives, in order. `.too_fast` says that the host would drop it now: nothing was sent,
/// and it may go the next tick.
pub const Client.say := fn(
    client: *mut Client($E, $Input, $Event, $C),
    event: Event,
) -> Result(void, union { offline; too_fast; not_finite; send: transport.SendError; }) {
    let .some(peer) := client.peer else {
        return .error(.offline);
    };
    if client.state != .playing {
        return .error(.offline);
    }
    let mut out: wire.Writer = .{ bytes = client.out };
    out.byte(meta.enum_value(message.Kind.said));
    if plain.plain_write(&mut out, &event) is .error(_) {
        return .error(.not_finite);
    }
    let .some(bytes) := out.written() else {
        return .error(.send(.too_large));
    };
    if bytes.count > message.EVENT_BYTES_MAX {
        return .error(.send(.too_large));
    }
    if not client.events.take(context.clock.elapsed(), client.pace, client.pace) {
        return .error(.too_fast);
    }
    client.carrier.send(peer, .reliable, bytes)!;
};

// WHAT IS DRAWN

/// Learns how regularly snapshots come.
const Client.arrival_note := fn(client: *mut Client($E, $Input, $Event, $C), tick: u64, newest: u64) {
    if newest > 0 {
        let gap := convert.round_nearest(f64, tick - newest);
        let waited := convert.round_nearest(f64, client.arrived) * client.host_ticks_per_tick();
        client.gap = client.gap * 0.9 + gap * 0.1;
        client.jitter = client.jitter * 0.9 + math.abs(waited - gap) * 0.1;
    }
    client.arrived = 0;
};

/// The host's ticks in one of this program's.
const Client.host_ticks_per_tick := fn(client: *Client($E, $Input, $Event, $C)) -> f64 {
    return client.options.tick_length.seconds() / client.host_tick_length.seconds();
};

const Client.view_step := fn(client: *mut Client($E, $Input, $Event, $C), kept: *mut world.World(E)) {
    let .some(newest) := client.seen_newest() else {
        return;
    };
    let seconds := client.options.tick_length.seconds();
    let advance := client.host_ticks_per_tick();
    let wanted := math.clamp(client.gap + 2.0 * client.jitter, DELAY_MIN ..= DELAY_MAX);
    // Over half a second, so one late packet does not pull everything back.
    client.delay += (wanted - client.delay) * math.min(seconds * 2.0, 1.0);
    let host_now := convert.round_nearest(f64, newest.frame.tick) + convert.round_nearest(
        f64,
        client.arrived,
    ) * advance;
    let target := host_now - client.delay;
    let view := if let .some(was) := client.view and math.abs(target - was) <= RESYNC {
        let drift := math.clamp((target - (was + advance)) * 0.1, -DRIFT_MAX ..= DRIFT_MAX);
        was + advance * (1.0 + drift)
    } else {
        target
    };
    client.view = .some(view);
    let delay := client.delay * client.host_tick_length.seconds() * 1000000.0;
    context.live.set(client.object, DELAY, convert.saturate(u64, delay));
    client.view_place(kept, view);
};

/// Places everything but the player's own entity where it was at `view`, a tick of the host's and a part of one.
const Client.view_place := fn(client: *mut Client($E, $Input, $Event, $C), kept: *mut world.World(E), view: f64) {
    let mut from: ?frame.Seen = .none;
    let mut to: ?frame.Seen = .none;
    for back in 0 .. math.min(client.number, FRAMES) {
        let seen := client.seen_at((client.number - 1 - back) % FRAMES);
        if seen.frame.tick == 0 {
            continue;
        }
        if convert.round_nearest(f64, seen.frame.tick) <= view {
            from = .some(seen);
            break;
        }
        to = .some(seen);
    }
    let .some(newest) := client.seen_newest() else {
        return;
    };
    for newest_row in 0 .. newest.frame.count {
        let slot := newest.frame.slots[newest_row];
        let .some(entity) := client.locals[slot].entity else {
            continue;
        };
        if client.own_slot == .some(slot) or not kept.contains(entity) {
            continue;
        }
        let generation := newest.frame.generations[newest_row];
        let row := kept[entity];
        let before := row_in(&from, slot, generation);
        let after := row_in(&to, slot, generation);
        if let .some(first) := &from and let .some(second) := &to
            and let .some(start) := before and let .some(end) := after {
                let tick := convert.round_nearest(f64, first.frame.tick);
                let share := (view - tick) / (convert.round_nearest(f64, second.frame.tick) - tick);
                frame.row_blend(first, start, second, end, convert.round_nearest(f32, share), row);
            } else if let .some(first) := &from and let .some(start) := before {
                frame.row_apply(first, start, row, .blended);
                if to is .none {
                    client.carry_on(row, view - convert.round_nearest(f64, first.frame.tick));
                }
            } else if let .some(second) := &to and let .some(end) := after {
                // It came to be between the two, and stands where it began.
                frame.row_apply(second, end, row, .blended);
            }
    }
};

const row_in := fn(seen: *?frame.Seen, slot: u32, generation: u32) -> ?u64 {
    return if let .some(there) := seen { there.frame.row_of(slot, generation) } else { .none };
};

/// Past the newest snapshot a thing keeps its velocity for a moment, which hides a lost packet or two.
const Client.carry_on := fn(client: *Client($E, $Input, $Event, $C), row: world.Row(*mut world.World(E)), ticks: f64) {
    unroll for field in meta.fields(E) {
        if field.name == "velocity" and field.type == f32x3 {
            let seconds := math.min(ticks * client.host_tick_length.seconds(), client.options.carried_on.seconds());
            *row.at(.position) += *row.at(field) * convert.round_nearest(f32, seconds);
        }
    }
};

// LOOKING AT IT

/// The player's own entity here, `.none` for a spectator and until it was sent.
pub const Client.own_entity := fn(client: *Client($E, $Input, $Event, $C)) -> ?handle.Handle(E) {
    let .some(slot) := client.own_slot else {
        return .none;
    };
    return client.locals[slot].entity;
};

/// What stands here for an entity an event names, `.none` for one this player is not told of.
pub const Client.entity := fn(client: *Client($E, $Input, $Event, $C), named: frame.Reference) -> ?handle.Handle(E) {
    if u64.(named.slot) >= client.locals.count {
        return .none;
    }
    let local := &client.locals[named.slot];
    return if local.generation == named.generation { local.entity } else { .none };
};

/// The way back, to name an entity to the host.
pub const Client.reference := fn(
    client: *Client($E, $Input, $Event, $C),
    entity: handle.Handle(E),
) -> ?frame.Reference {
    if u64.(entity.slot) >= client.host_slots.count {
        return .none;
    }
    let filed := client.host_slots[u64.(entity.slot)];
    if filed == 0 or u64.(filed) > client.locals.count {
        return .none;
    }
    let slot := u64.(filed) - 1;
    if client.locals[slot].entity != .some(entity) {
        return .none;
    }
    return .some(.{ slot = filed - 1, generation = client.locals[slot].generation });
};

pub const Client.name_of := fn(client: *Client($E, $Input, $Event, $C), player: Player) -> ?String {
    for listed in client.players {
        if listed.player == player {
            return .some(listed.name.view());
        }
    }
    return .none;
};

/// Why the host did not let this player in, for a screen that names the mod to update.
pub const Client.refusal := fn(client: *Client($E, $Input, $Event, $C)) -> ?*message.Refusal {
    return if let .some(why) := &client.refused { .some(why) } else { .none };
};

pub const Statistics := struct {
    state: State;
    ended: ?transport.Reason;
    connection: ?transport.Statistics;
    /// The host's newest tick here, the tick drawn, and how far apart they are kept.
    host_tick: u64;
    view: f64;
    delay_ticks: f64;
    /// What the delay follows: ticks between two snapshots, and how unevenly they come.
    gap_ticks: f64;
    jitter_ticks: f64;
    entities: u64;
    corrections: u64;
    corrected_last: ?Correction;
    /// Own commands the host has not answered.
    unanswered: u64;
};

pub const Client.statistics := fn(client: *Client($E, $Input, $Event, $C)) -> Statistics {
    let newest := client.seen_newest();
    return .{
        state = client.state,
        ended = client.ended,
        connection = if let .some(peer) := client.peer { client.carrier.statistics(peer) } else { .none },
        host_tick = if let .some(seen) := &newest { seen.frame.tick } else { 0 },
        view = client.view.or(0.0),
        delay_ticks = client.delay,
        gap_ticks = client.gap,
        jitter_ticks = client.jitter,
        entities = if let .some(seen) := &newest { seen.frame.count } else { 0 },
        corrections = client.corrections,
        corrected_last = client.corrected_last,
        unanswered = client.trail.count,
    };
};

/// `playing: 41 entities, 48 ms away, drawn 5.2 ticks behind, 3 corrections`, for a line of an overlay.
pub const Client.format := fn(
    client: *Client($E, $Input, $Event, $C),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    let now := client.statistics();
    out.write(f"{now.state}: {now.entities} entities, ")!;
    if let .some(connection) := now.connection {
        out.write(f"{connection.round_trip.milliseconds():.0} ms away, ")!;
    }
    out.write(f"drawn {now.delay_ticks:.1} ticks behind, {now.corrections} corrections")!;
};
