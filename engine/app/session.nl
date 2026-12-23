//! A session on disk: how long each frame was and what the machine said in it, with the state of `context.random` it
//! began in. Played back, the program computes the same ticks from the same input, so a bug a person met is one a test
//! can meet again.
//!
//! What comes from elsewhere, a file, the network, another thread, is not in it: a program that needs those too runs in
//! a simulation, whose `sim.record` keeps every crossing.
//!
//! A session may come from anybody, so `replay` refuses one whose numbers the loop cannot run by.
//!
//! A recording holds everything that was typed, passwords too. It is written for this user alone, and only when asked.
scope session;

const app := scope "engine/app";
const arena := scope "std/arena";
const event := scope "engine/event";
const file := scope "std/file";
const input := scope "engine/input";
const log := scope "std/log";
const random := scope "std/random";
const serde := scope "std/serde";
const time := scope "std/time";
const window := scope "engine/window";

/// The longest session that is played, all its frames together.
const SESSION_MAX := time.hours(24 * 366);

const Entry := union {
    /// The step from here on, first and wherever the program changed it.
    paced: app.Pace;
    /// A frame began, this long after the one before. `draws` is what `context.random` had drawn until then, by which a
    /// replay notices that it went another way.
    frame: struct { elapsed: time.Duration; draws: u64; };
    heard: struct { kind: event.Kind; window: String; source: ?input.Source; };
};

#serde.Document.{ version = 1 }
const Document := struct {
    app_id: String;
    /// False for one begun in the middle, which plays back only over the same middle.
    is_whole: b8;
    random: random.State;
    entries: Slice(*Entry);
};

pub const Error := union {
    /// Nothing is being recorded.
    not_recording;
    /// The loop runs already: a session plays from the program's start.
    started_already;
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
};

const Recording := struct {
    memory: *mut arena.Arena;
    entries: Entry[];
    random: random.State;
    /// As it was kept last.
    pace: ?app.Pace = .none;
    is_whole: b8;
    is_refused: b8 = false;
};

const Playing := struct {
    document: Document;
    position: u64 = 0;
    has_strayed: b8 = false;
};

const held := fn() -> *mut Session {
    return &mut context.app.session;
};

/// Keeps every frame's time and event from here on, in `memory`. Called before `app.run`, the session is whole.
pub const record_begin := fn(memory: *mut arena.Arena) {
    held().recording = .some(
        .{ memory, entries = Entry[].create(memory), random = context.random.state(), is_whole = not app.is_running() },
    );
    log.info("the session is recorded", .{ is_whole = not app.is_running() });
};

pub const is_recording := fn() -> b8 {
    return held().recording is .some(_);
};

/// Writes what is recorded so far and goes on.
pub const record_save := fn(path: String) -> Result(void, Error) {
    let .some(recording) := &held().recording else {
        return .error(.not_recording);
    };
    let memory := context.temporary;
    let mark := memory.scope_begin();
    // The texts of an error stand until the frame ends.
    defer(.success) memory.scope_end(mark);
    let document: Document = .{
        app_id = context.app.app_id,
        is_whole = recording.is_whole,
        random = recording.random,
        entries = recording.entries.items,
    };
    let mut bytes := u8[].create(memory);
    serde.ns_write_binary(&mut bytes, &document, .{}).map_error(fn(refusal) Error.content(refusal))!;
    file.write(path, bytes.items, .{ is_private = true }).map_error(fn(refusal) Error.file(refusal))!;
    log.info("the session is saved", .{ path, entries = document.entries.count, bytes = bytes.items.count });
};

const keep := fn(entry: Entry) {
    let .some(recording) := &mut held().recording else {
        return;
    };
    if recording.entries.push(entry) is .error(_) and not recording.is_refused {
        recording.is_refused = true;
        log.error("the session's recording is cut short: no memory", .{ entries = recording.entries.items.count });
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
    pace_keep(pace);
    keep(.frame(.{ elapsed, draws = context.random.draws }));
};

/// `app.events_deliver` calls it with what the display said.
pub const event_keep := fn(happened: *event.Event) {
    let .some(recording) := &held().recording else {
        return;
    };
    let .value(copied) := happened.copy(recording.memory) else {
        log.error("the session's recording lacks an event: no memory", .{ kind = happened.name() });
        return;
    };
    let mut place := "";
    if let .some(wanted) := happened.window and let .some(view) := window.get(wanted) {
        place = arena.print(recording.memory, view.name()).or("");
    }
    keep(.heard(.{ kind = copied.kind, window = place, source = copied.source }));
};

/// Plays the session at `path` in the `app.run` that follows, its step and seed in place of the program's, and ends the
/// loop with it. The person at the machine is not heard, but for closing the window.
pub const replay := fn(path: String, memory: *mut arena.Arena) -> Result(void, Error) {
    if app.is_running() {
        return .error(.started_already);
    }
    let bytes := file.read_all(path, memory).map_error(fn(refusal) Error.file(refusal))!;
    let document := serde.ns_parse(Document, bytes, memory, path).map_error(fn(refusal) Error.content(refusal))!;
    if let .some(reason) := refusal_of(&document) {
        log.error("the session cannot be played", .{ path, reason });
        return .error(.refused(reason));
    }
    if not document.is_whole {
        log.warn("the session was recorded from its middle: it plays, and may go another way", .{ path });
    }
    if context.random.restore(document.random) is .error(_) {
        log.warn("the session's seed cannot be: the program keeps its own", .{ path });
    }
    held().playing = .some(.{ document });
    log.info("a session is played", .{ path, entries = document.entries.count, recorded_by = document.app_id });
};

const refusal_of := fn(document: *Document) -> ?String {
    let mut lasted: time.Duration = .{};
    for entry in document.entries {
        if let .paced(pace) := entry and let .some(reason) := pace.refusal() {
            return .some(reason);
        }
        if let .frame(began) := entry {
            if began.elapsed < time.Duration.{} or began.elapsed > app.ELAPSED_MAX {
                return .some("a frame takes less than nothing or more than a day");
            }
            lasted = lasted.add_saturate(began.elapsed);
        }
    }
    return if lasted > SESSION_MAX { .some("it lasts longer than a year") } else { .none };
};

pub const is_replaying := fn() -> b8 {
    return held().playing is .some(_);
};

/// Sets the step the session began with in place of the program's. `app.begin` calls it.
pub const pace_begin := fn() {
    let .some(playing) := &mut held().playing else {
        return;
    };
    let entries := playing.document.entries;
    if entries.count > 0 and let .paced(pace) := &entries[0] {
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
    let entries := playing.document.entries;
    while playing.position < entries.count {
        let entry := &entries[playing.position];
        playing.position += 1;
        if let .paced(pace) := entry {
            pace_play(*pace);
        } else if let .frame(began) := entry {
            if began.draws != context.random.draws and not playing.has_strayed {
                playing.has_strayed = true;
                log.error(
                    "the replay left the recording",
                    .{
                        frame = app.frame().number,
                        tick = app.frame().tick,
                        expected = began.draws,
                        found = context.random.draws,
                    },
                );
            }
            return .some(began.elapsed);
        }
    }
    return .none;
};

/// The next event of the frame at hand.
pub const event_next := fn() -> ?event.Event {
    let playing := &mut held().playing?;
    let entries := playing.document.entries;
    if playing.position == entries.count {
        return .none;
    }
    let .heard(told) := &entries[playing.position] else {
        return .none;
    };
    playing.position += 1;
    let view := window.find(told.window);
    if let .some(there) := view and let .window_resized(points) := told.kind {
        // The window follows, so that what is drawn fits what was recorded.
        if there.change(.size_points(points)) is .error(_) {
            log.debug("the window keeps its size in the replay", .{ window = told.window });
        }
    }
    return .some(
        .{
            kind = told.kind,
            window = if let .some(there) := view { .some(there.handle) } else { .none },
            source = told.source,
        },
    );
};

/// `app.end` calls it.
pub const stop := fn() {
    *held() = .{};
};
