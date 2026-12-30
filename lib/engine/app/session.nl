//! A session on disk: how long each frame was and what the machine and the person said in it, with the state of
//! `context.random` it began in. Played back, the program computes the same ticks from the same input, so a bug a person
//! met is one a test can meet again.
//!
//! It is written as it goes, so the crash one wants to see again is in it. The file has the form of `std/sim/record`: a
//! line that says what it is, what it began with, and entries one after another, the last of which a crash may have cut
//! off. Each is a line of JSON, for a session is played by later builds too and is read by people.
//!
//! What a replay has to go by: the times, the step, the events, the time that went by while the program was suspended,
//! the speed of the game, the bindings and what a module read from the person's own files, `text_keep`. What else comes
//! from elsewhere, a file, the network, another thread, is not in it: a program that needs those too runs in a
//! simulation, whose `sim.record` keeps every crossing.
//!
//! Two things say whether a replay is still the session: how much each frame had drawn from `context.random`, and a digest
//! of each part of `context.state` after every tick, a world's among them. The first that differs is logged with its tick
//! and its part, and `app.run` answers `replay_strayed`, as it does where the program quits by itself before the end. A
//! handle that names something in one run alone is no part, nor is what has no digest: the log lists both once.
//!
//! A session may come from anybody, so `replay` refuses one whose numbers the loop cannot run by. A recording holds
//! everything that was typed, passwords too. It is written for this user alone, and only when asked.
scope session;

const app := scope "engine/app";
const arena := scope "std/arena";
const crash := scope "std/crash";
const event := scope "engine/event";
const file := scope "std/file";
const hash := scope "std/hash";
const input := scope "engine/input";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const random := scope "std/random";
const serde := scope "std/serde";
const slice := scope "std/slice";
const text := scope "std/text";
const time := scope "std/time";
const value := scope "engine/world/value";
const window := scope "engine/window";

/// Structs inside one another in the program's state.
const STATE_DEPTH_MAX: u32 = 64;

/// The longest session that is played, all its frames together.
const SESSION_MAX := time.hours(24 * 366);

const MAGIC := "nya session 1\n";

/// What is recorded goes to the file once this much is kept, and at the latest after `WRITE_EVERY`, which is all that
/// a program killed from outside loses.
const BUFFER_BYTES: u64 = 65536;
const WRITE_EVERY: time.Duration = time.milliseconds(1000);

const PERMISSIONS_PRIVATE: u16 = 0o600;

const Header := struct {
    build_id: String;
    app_id: String;
    /// False for one begun in the middle, which plays back only over the same middle.
    is_whole: b8;
    random: random.State;
};

const Entry := union {
    /// The step from here on, first and wherever the program changed it.
    paced: app.Pace;
    /// The speed of the game, and what an action is bound to, as they stand from here on.
    scaled: f32;
    bound: struct { action: String; bindings: Slice(*input.Binding); access: input.Access; };
    /// A frame began, this long after the one before. `draws` is what `context.random` had drawn until then.
    frame: struct { elapsed: time.Duration; draws: u64; };
    heard: struct { kind: event.Kind; window: String; source: ?input.Source; };
    suspended;
    resumed;
    /// What a module read from the person's own files, `.none` where there was nothing.
    read: struct { name: String; words: ?String; };
    /// The digests of the parts of `context.state` after the tick.
    state: struct { tick: u64; digests: Slice(*u64); };
};

pub const Error := union {
    /// The loop runs already: a session plays from the program's start.
    started_already;
    not_a_session;
    /// What in the file is out of bounds.
    refused: String;
    file: file.Error;
    content: serde.Error;
    out_of_memory;
};

/// Part of `context.app`.
pub const Session := struct {
    recording: ?Recording = .none;
    playing: ?Playing = .none;
    /// The log has said what of the state is not compared.
    is_state_told: b8 = false;
};

const Recording := struct {
    path: String;
    out: file.File;
    buffer: text.Buffer;
    /// When the file was written last.
    written: time.Duration;
    /// As they were kept last.
    pace: ?app.Pace = .none;
    scale: ?f32 = .none;
    action_changes: ?u64 = .none;
    entries: u64 = 0;
    /// The file took no more, or an entry was lost. A program is not stopped because its recording cannot go on.
    is_ended: b8 = false;
};

const Playing := struct {
    entries: Slice(*Entry);
    position: u64 = 0;
    /// Behind the last `read` and the last `state` that were asked for.
    read_position: u64 = 0;
    state_position: u64 = 0;
    /// Whether the session has digests, and its ticks the numbers of these.
    is_compared: b8;
    /// Something from outside ends the program, as closing its window does.
    is_left: b8 = false;
    has_strayed: b8 = false;
};

/// What was said between two frames.
pub const Said := union { happened: event.Event; suspended; resumed; };

const held := fn() -> *mut Session {
    return &mut context.app.session;
};

// RECORDING

/// Writes every frame's time and event into the file at `path` from here on. Called before `app.run`, the session is
/// whole. A file that stood there is kept as `<path>.before`, for it may be the crash of the last run.
pub const record_begin := fn(path: String) -> Result(void, Error) {
    record_end();
    let memory := context.allocator;
    let place := arena.print(memory, path)!;
    let before := arena.print(context.temporary, f"{path}.before")!;
    if let .error(refusal) := file.rename(place, before) and not (refusal is .not_found(_)) {
        return .error(.file(refusal));
    }
    let mut out := file.File.open(
        place,
        .{ access = .write, creates = true, truncates = true, permissions = PERMISSIONS_PRIVATE },
    ).map_error(fn(refusal) Error.file(refusal))!;
    defer(.error) out.close();
    let mut buffer := text.Buffer.create(memory);
    buffer.write(MAGIC)!;
    let header: Header = .{
        build_id = crash.build_id(memory)!,
        app_id = context.app.app_id,
        is_whole = not app.is_running(),
        random = context.random.state(),
    };
    line_write(&mut buffer, &header).map_error(fn(refusal) Error.content(refusal))!;
    held().recording = .some(.{ path = place, out, buffer, written = context.clock.monotonic() });
    write_out();
    log.info("the session is recorded", .{ path = place, is_whole = header.is_whole });
};

const line_write := fn(buffer: *mut text.Buffer, item: *$T) -> Result(void, serde.Error) {
    serde.json_write(buffer, *item)!;
    buffer.write("\n").or_error(.out_of_memory)!;
};

pub const is_recording := fn() -> b8 {
    return held().recording is .some(_);
};

/// Writes the rest and closes the file. Without a recording it does nothing.
pub const record_end := fn() {
    write_out();
    if let .some(recording) := &mut held().recording {
        recording.out.close();
        log.info(
            "the session's file is closed",
            .{ path = recording.path, entries = recording.entries, is_whole = not recording.is_ended },
        );
    }
    held().recording = .none;
};

/// Puts what is recorded so far into the file.
pub const write_out := fn() {
    let .some(recording) := &mut held().recording else {
        return;
    };
    if not recording.is_ended and let .error(refusal) := recording.out.write(recording.buffer.view()) {
        recording.is_ended = true;
        log.error("the session's recording ends early", .{ path = recording.path, refusal });
    }
    recording.buffer.reset();
    recording.written = context.clock.monotonic();
};

/// A program that trapped is the one whose session is wanted. A trap on another thread finds no session in its context,
/// so what the last second had is lost then.
#crash.Observer
pub const recording_save := fn(_: *meta.Trap) {
    write_out();
};

const keep := fn(entry: Entry) {
    let .some(recording) := &mut held().recording else {
        return;
    };
    if recording.is_ended {
        return;
    }
    if let .error(refusal) := line_write(&mut recording.buffer, &entry) {
        // Without this one the rest would play as another session.
        write_out();
        recording.is_ended = true;
        log.error(
            "the session's recording ends early",
            .{ path = recording.path, entry = meta.variant(entry), refusal },
        );
        return;
    }
    recording.entries += 1;
    if recording.buffer.count >= BUFFER_BYTES or context.clock.monotonic() - recording.written >= WRITE_EVERY {
        write_out();
    }
};

/// Keeps a pace that is not the one before. `app.begin` calls it.
pub const pace_keep := fn(pace: app.Pace) {
    if let .some(recording) := &mut held().recording and recording.pace != .some(pace) {
        recording.pace = .some(pace);
        keep(.paced(pace));
    }
};

/// `app.frame_begin` calls it.
pub const frame_keep := fn(elapsed: time.Duration, pace: app.Pace) {
    let .some(recording) := &mut held().recording else {
        return;
    };
    pace_keep(pace);
    if recording.scale != .some(app.game_scale()) {
        recording.scale = .some(app.game_scale());
        keep(.scaled(app.game_scale()));
    }
    if recording.action_changes != .some(input.action_changes()) {
        recording.action_changes = .some(input.action_changes());
        for row in input.actions() {
            keep(.bound(.{ action = row.name, bindings = row.bindings, access = row.access }));
        }
    }
    keep(.frame(.{ elapsed, draws = context.random.draws }));
};

/// `app.events_deliver` calls it with what the display said.
pub const event_keep := fn(happened: *event.Event) {
    let mut place := "";
    if let .some(wanted) := happened.window and let .some(view) := window.get(wanted) {
        place = view.name();
    }
    keep(.heard(.{ kind = happened.kind, window = place, source = happened.source }));
};

/// `app.suspending` and `app.resumed` call them.
pub const suspended_keep := fn() {
    keep(.suspended);
};

pub const resumed_keep := fn() {
    keep(.resumed);
};

/// For a module that reads a file of the person's own, which another machine does not have: what it read, `.none` for no
/// file. In a replay it asks `text_played` instead and leaves the file alone.
pub const text_keep := fn(name: String, words: ?String) {
    keep(.read(.{ name, words }));
};

/// Whether the type attaches a digest of the value alone, as a world does. Others of that name are something else.
const has_digest := fn(T: type) -> b8 {
    if meta.is_attached(T, "digest") {
        return meta.parameters(T.digest).count == 1 and meta.result(T.digest) == u64;
    }
    return false;
};

/// How a value of the state is digested.
const Way := enum {
    /// By its own `digest`, or by that of what it points to.
    own;
    pointed;
    /// By its bits. A value that is of one run alone is none, since a replay is another run.
    plain;
    /// A struct of the program's, field by field.
    fields;
    none;
};

const way_of := fn(T: type, is_root: b8) -> Way {
    let is_struct := meta.kind(T) is .struct and meta.generic(T) == void;
    if is_root and is_struct {
        return .fields;
    } else if meta.is_attached(T, "IS_OF_ONE_RUN") {
        return .none;
    } else if has_digest(T) {
        return .own;
    } else if value.is_plain(T) {
        return .plain;
    } else if let .some(pointer) := meta.pointer(T) and has_digest(pointer.target) {
        return .pointed;
    }
    return if is_struct { .fields } else { .none };
};

const parts_count := fn(T: type, is_root: b8) -> u64
limit depth STATE_DEPTH_MAX
{
    let way := way_of(T, is_root);
    if way != .fields {
        return if way == .none { 0 } else { 1 };
    }
    let mut count: u64 = 0;
    unroll for field in meta.fields(T) {
        count += parts_count(field.type, false);
    }
    return count;
};

const parts_write := fn(state: *mut $T, $is_root: b8, out: Slice(*mut u64))
limit depth STATE_DEPTH_MAX
{
    const WAY := way_of(T, is_root);
    if WAY == .own {
        out[0] = state.digest();
    } else if WAY == .pointed {
        out[0] = (*state).digest();
    } else if WAY == .plain {
        let mut hasher := hash.Hasher.create(0);
        value.digest(&mut hasher, state);
        out[0] = hasher.finish();
    } else if WAY == .fields {
        let mut at: u64 = 0;
        unroll for field in meta.fields(T) {
            const EACH := parts_count(field.type, false);
            parts_write(meta.field_pointer(state, field), false, out[at .. at + EACH]);
            at += EACH;
        }
    }
};

/// The way from `context.state` to the part, `level.monsters`.
const part_name := fn(T: type, is_root: b8, index: u64) -> String
limit depth STATE_DEPTH_MAX
{
    if way_of(T, is_root) != .fields {
        return "";
    }
    let mut at: u64 = 0;
    unroll for field in meta.fields(T) {
        const EACH := parts_count(field.type, false);
        if index >= at and index < at + EACH {
            return way_joined(field.name, part_name(field.type, false, index - at));
        }
        at += EACH;
    }
    return "";
};

const way_joined := fn(outer: String, inner: String) -> String {
    return if outer.count == 0 { inner } else if inner.count == 0 { outer } else { f"{outer}.{inner}" };
};

const left_out_tell := fn(T: type, is_root: b8, way: String)
limit depth STATE_DEPTH_MAX
{
    const WAY := way_of(T, is_root);
    if WAY == .none {
        log.info(
            "a part of the state is not compared in a replay",
            .{ part = way, type_name = meta.type_info(T).name },
        );
    } else if WAY == .fields {
        unroll for field in meta.fields(T) {
            left_out_tell(field.type, false, way_joined(way, field.name));
        }
    }
};

/// Keeps the digests of the program's state after the tick at hand, and in a replay compares them. `app.tick_end` calls
/// it, and it costs a pass over the state in a recording or a replay alone.
pub const state_keep := fn(state: *mut $S) {
    if not is_recording() and not is_replaying() {
        return;
    }
    if not held().is_state_told {
        held().is_state_told = true;
        left_out_tell(S, true, "");
    }
    let mut digests: u64[parts_count(S, true)] = .{};
    parts_write(state, true, digests[..]);
    let tick := app.frame().tick;
    keep(.state(.{ tick, digests = digests[..] }));
    let is_compared := if let .some(playing) := &held().playing { playing.is_compared } else { false };
    if not is_compared {
        return;
    }
    let .some(recorded) := state_next(tick) else {
        return;
    };
    if recorded.count != digests.count {
        // Another build, whose state has other parts.
        return;
    }
    for index in 0 .. digests.count {
        if recorded[index] != digests[index] {
            stray(part_name(S, true, index), recorded[index], digests[index]);
            return;
        }
    }
};

/// What the session has for the tick. Where it has none, the replay ran other ticks.
const state_next := fn(tick: u64) -> ?Slice(*u64) {
    let playing := &mut held().playing?;
    let mut position := math.max(playing.position, playing.state_position);
    while position < playing.entries.count {
        let entry := &playing.entries[position];
        if entry is .frame(_) {
            break;
        }
        position += 1;
        if let .state(recorded) := entry {
            playing.state_position = position;
            if recorded.tick == tick {
                return .some(recorded.digests);
            }
            break;
        }
    }
    stray("the number of ticks", 0, tick);
    return .none;
};

// REPLAY

/// Only the first is told, for all after it follow from that.
const stray := fn(part: String, expected: u64, found: u64) {
    if let .some(playing) := &mut held().playing and not playing.has_strayed {
        playing.has_strayed = true;
        let now := app.frame();
        log.error("the replay left the recording", .{ part, frame = now.number, tick = now.tick, expected, found });
    }
};

/// Plays the session at `path` in the `app.run` that follows, its step and seed in place of the program's, and ends the
/// loop with it. The person at the machine is not heard, but for closing the window.
pub const replay := fn(path: String, memory: *mut arena.Arena) -> Result(void, Error) {
    if app.is_running() {
        return .error(.started_already);
    }
    let bytes := file.read_all(path, memory).map_error(fn(refusal) Error.file(refusal))!;
    if not text.starts_with(bytes, MAGIC.bytes()) {
        return .error(.not_a_session);
    }
    let mut rest := bytes[MAGIC.count..];
    let .some(first) := line_take(&mut rest) else {
        return .error(.not_a_session);
    };
    let header := serde.json_parse(Header, first, memory, .{ source = path }).map_error(
        fn(refusal) Error.content(refusal),
    )!;
    let recorded := entries_read(path, rest, memory)!;
    let entries := recorded.entries;
    if context.random.restore(header.random) is .error(_) {
        // With another seed it could only stray.
        return .error(.refused("the state of the random numbers is none"));
    }
    if not header.is_whole {
        log.warn("the session was recorded from its middle: it plays, and may go another way", .{ path });
    }
    if header.build_id != crash.build_id(memory)! {
        log.info("another build recorded the session, so it may rightly go another way", .{ path });
    }
    let has_states := recorded.has_states;
    if not has_states or not header.is_whole {
        log.info("the state is not compared", .{ path, has_states, is_whole = header.is_whole });
    }
    held().playing = .some(.{ entries, is_compared = has_states and header.is_whole });
    log.info("a session is played", .{ path, entries = entries.count, recorded_by = header.app_id });
};

/// The next whole line without its end, `.none` where there is none left.
const line_take := fn(rest: *mut Slice(*u8)) -> ?Slice(*u8) {
    let bytes := *rest;
    let count := text.find(bytes, "\n".bytes())?;
    let next := count + 1;
    *rest = bytes[next..];
    return .some(bytes[..count]);
};

/// The entries of a session, and whether one of them holds digests of the state.
const Recorded := struct { entries: Slice(*Entry); has_states: b8; };

/// The lines are counted first, so that the entries are made room for once.
const entries_read := fn(path: String, bytes: Slice(*u8), memory: *mut arena.Arena) -> Result(Recorded, Error) {
    let mut entries := Entry[].create(memory);
    let mut lines_left := bytes;
    let mut lines_count: u64 = 0;
    while let .some(_) := line_take(&mut lines_left) limit none {
        lines_count += 1;
    }
    entries.reserve(lines_count)!;
    let mut has_states := false;
    let mut lasted: time.Duration = .{};
    let mut rest := bytes;
    while let .some(line) := line_take(&mut rest) limit none {
        // The magic line and the header stand above.
        let number := entries.items.count + 3;
        let entry := switch serde.json_parse(Entry, line, memory, .{ source = path }) {
            case .value(read): { read };
            case .error(refusal): {
                log.error("the session cannot be played", .{ path, line = number, refusal });
                return .error(.content(refusal));
            };
        };
        if let .some(reason) := refusal_of(&entry, &mut lasted) {
            log.error("the session cannot be played", .{ path, line = number, reason });
            return .error(.refused(reason));
        }
        has_states = has_states or entry is .state(_);
        _ = entries.push(entry)!;
    }
    if rest.count > 0 {
        log.warn("the program ended while it wrote, so the last entry is cut off", .{ path, bytes = rest.count });
    }
    return .value(.{ entries = entries.items, has_states });
};

const refusal_of := fn(entry: *Entry, lasted: *mut time.Duration) -> ?String {
    switch entry {
        case .paced(pace): { return pace.refusal(); };
        case .scaled(scale): {
            if *scale < 0.0 or *scale > app.GAME_SCALE_MAX {
                return .some("the game's speed is out of bounds");
            }
        };
        case .bound(bound): {
            if bound.bindings.count > input.BINDINGS_MAX {
                return .some("an action has too many bindings");
            }
        };
        case .frame(began): {
            if began.elapsed < time.Duration.{} or began.elapsed > app.ELAPSED_MAX {
                return .some("a frame takes less than nothing or more than a day");
            }
            *lasted = lasted.add_saturate(began.elapsed);
            if *lasted > SESSION_MAX {
                return .some("it lasts longer than a year");
            }
        };
        case .heard(told): {
            if not is_said_by_display(meta.variant(told.kind)) {
                return .some("an event is none that a display says");
            }
        };
        case _: {};
    }
    return .none;
};

const is_said_by_display := fn(kind: event.Name) -> b8 {
    return switch kind {
        // Those the loop, the program and `engine/save` send themselves.
        case .started, .suspending, .resumed, .save_written, .custom: { false };
        case _: { not event.is_frame_point(kind) };
    };
};

pub const is_replaying := fn() -> b8 {
    return held().playing is .some(_);
};

/// Whether the session that plays went another way than it was recorded.
pub const has_strayed := fn() -> b8 {
    return if let .some(playing) := &held().playing { playing.has_strayed } else { false };
};

/// Sets the step the session began with in place of the program's. `app.begin` calls it, and again in a rerun of `main`,
/// where the session goes on.
pub const pace_begin := fn() {
    let .some(playing) := &mut held().playing else {
        return;
    };
    if playing.position == 0 and playing.entries.count > 0 and let .paced(pace) := &playing.entries[0] {
        playing.position = 1;
        pace_play(*pace);
    }
};

const pace_play := fn(pace: app.Pace) {
    context.app.options.tick = pace.tick;
    context.app.options.ticks_per_frame_max = pace.ticks_per_frame_max;
};

/// How long the next frame is, `.none` at the end of the session.
pub const frame_next := fn() -> ?time.Duration {
    let playing := &mut held().playing?;
    while playing.position < playing.entries.count {
        let entry := &playing.entries[playing.position];
        playing.position += 1;
        switch entry {
            case .paced(pace): { pace_play(*pace); };
            case .scaled(scale): {
                if app.game_scale() != *scale {
                    app.game_scale_set(*scale);
                }
            };
            case .bound(bound): { bindings_play(bound.action, bound.bindings, bound.access); };
            case .suspended: { app.suspend_now(); };
            case .resumed: { app.resume_now(); };
            case .frame(began): {
                if began.draws != context.random.draws {
                    stray("context.random", began.draws, context.random.draws);
                }
                return .some(began.elapsed);
            };
            case .heard(_), .read(_), .state(_): {};
        }
    }
    if not playing.has_strayed {
        log.info("the replay went as recorded", .{ frames = app.frame().number, ticks = app.frame().tick });
    }
    return .none;
};

/// Only what differs, since setting a binding lets go of what it holds down.
const bindings_play := fn(name: String, bindings: Slice(*input.Binding), access: input.Access) {
    let .some(action) := input.action_find(name) else {
        log.warn("the program has no such action, so its bindings are left out", .{ action = name });
        return;
    };
    if not slice.equal(input.bindings(action), bindings) {
        // `refusal_of` holds them to what fits.
        _ = input.bindings_set(action, bindings);
    }
    if input.access(action) != access {
        input.access_set(action, access);
    }
};

/// The next that was said in the frame at hand.
pub const said_next := fn() -> ?Said {
    let playing := &mut held().playing?;
    while playing.position < playing.entries.count {
        switch &playing.entries[playing.position] {
            case .heard(told): {
                playing.position += 1;
                return .some(.happened(event_made(told.kind, told.window, told.source)));
            };
            case .suspended: {
                playing.position += 1;
                return .some(.suspended);
            };
            case .resumed: {
                playing.position += 1;
                return .some(.resumed);
            };
            // A handler read it, and `text_played` finds it from its own place.
            case .read(_): { playing.position += 1; };
            case _: { return .none; };
        }
    }
    return .none;
};

const event_made := fn(kind: event.Kind, name: String, source: ?input.Source) -> event.Event {
    let view := window.find(name);
    if let .some(there) := view and let .window_resized(points) := kind {
        // The window follows, so that what is drawn fits what was recorded.
        if there.change(.size_points(points)) is .error(_) {
            log.debug("the window keeps its size in the replay", .{ window = name });
        }
    }
    return .{ kind, window = if let .some(there) := view { .some(there.handle) } else { .none }, source };
};

/// What the module read there when the session was recorded, `.none` for no file.
pub const text_played := fn(name: String) -> ?String {
    let playing := &mut held().playing?;
    let mut position := playing.read_position;
    while position < playing.entries.count {
        let entry := &playing.entries[position];
        if position >= playing.position and entry is .frame(_) {
            break;
        }
        position += 1;
        if let .read(recorded) := entry and recorded.name == name {
            playing.read_position = position;
            return recorded.words;
        }
    }
    log.warn("the session does not say what was read here", .{ name });
    return .none;
};

/// Something from outside is about to end the program, which is no other way than the session went.
pub const replay_leave := fn() {
    if let .some(playing) := &mut held().playing {
        playing.is_left = true;
    }
};

/// Says how much was not played. `app.run` calls it after the last frame.
pub const replay_end := fn() {
    let .some(playing) := &held().playing else {
        return;
    };
    let mut frames_left: u64 = 0;
    for entry in playing.entries[playing.position..] {
        frames_left += if entry is .frame(_) { 1 } else { 0 };
    }
    if frames_left == 0 {
        return;
    }
    log.warn("the session was not played to its end", .{ frames_left, is_left = playing.is_left });
    if not playing.is_left {
        let played := app.frame().number;
        stray("the program's end", played + frames_left, played);
    }
};

/// `app.end` calls it.
pub const stop := fn() {
    record_end();
    *held() = .{};
};
