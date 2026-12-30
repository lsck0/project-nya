//! A program is functions tagged with the phase they run in, and `app.run`:
//!
//! ```nya
//! #app.System.{ phase = .tick }
//! const square_move := fn(tick: app.Tick) {
//!     let steer: f32x2 = .{ input.axis(.left, .right), input.axis(.up, .down) };
//!     context.state.square += steer * 300.0 * tick.seconds;
//! };
//!
//! #app.System.{ phase = .draw }
//! const square_draw := fn(view: *mut window.Window) {
//!     gpu2d.rectangle(view, context.state.square, .{ 40.0, 40.0 }, .{ 1.0, 1.0, 1.0, 1.0 });
//! };
//!
//! const main := fn() -> Result(void, app.Error) {
//!     return app.run(.{ window = .{ title = "square" } });
//! };
//! ```
//!
//! `app.run` is only the pieces below in a loop, so a program that wants its own writes it with the same ones:
//!
//! ```nya
//! app.begin(options)!;
//! defer app.end();
//! while app.is_running() limit none {
//!     app.frame_begin();
//!     app.phase_run(.frame);
//!     app.events_deliver();
//!     while let .some(tick) := app.tick_begin() limit none {
//!         app.tick_run(tick);
//!         app.tick_end();
//!     }
//!     app.draw();
//!     app.frame_end();
//!     hot.safe_point();
//! }
//! ```
//!
//! A tick depends only on the ticks before it, the events delivered and the seed; a draw reads the simulation and never
//! writes it. The engine's values in `context.state`, a clock, a wind, a player's health, are listed on `context.live`
//! after each frame without a line in the program, `engine/shown`. `app.record_begin` writes a session's events and frame
//! times to a file as it goes, and `app.replay` computes it again and says when it goes another way.
//!
//! `NYA_FIXED_FRAME_S`, `NYA_EXIT_AFTER_FRAMES` and `NYA_EXIT_AFTER_SECONDS` run any program for a stated time from
//! outside, which ends with a report of its frames; `NYA_RECORD` and `NYA_REPLAY` name a session's file.
//!
//! Faults a simulation injects: a clock that jumps or stalls, late and lost events, a display that refuses, a signal at
//! any frame, no memory at any push, and through the modules that open one a device that is missing or lost.
scope app;

const arena := scope "std/arena";
const clocks := scope "engine/app/game_clock";
const contexts := scope "std/context";
const convert := scope "std/convert";
const error := scope "std/error";
const event := scope "engine/event";
const hot := scope "std/hot";
const input := scope "engine/input";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const numbers := scope "engine/app/numbers";
const path := scope "std/path";
const saves := scope "engine/save";
const schedule := scope "engine/app/schedule";
const session := scope "engine/app/session";
const shown := scope "engine/shown";
const signal := scope "std/platform/signal";
const time := scope "std/time";
const window := scope "engine/window";

pub const .{ Clock, Facilities, Facility, Phase, System } := schedule;
pub const .{ Moment, Owner, SystemError, SystemFunction, SystemRow, SystemState, SYSTEMS_MAX } := schedule;
pub const .{ phase_run, group_is_enabled, group_set, owners, schedule_print, systems } := schedule;
pub const .{ system_add, system_is_enabled, system_remove, system_replace, system_restore, system_set } := schedule;
pub const tag_refused := schedule.refused;
pub const .{ GameClock, game_alpha, game_hold, game_is_paused, game_pause_set, game_release } := clocks;
pub const .{ game_reset, game_scale, game_scale_set, game_step, game_time } := clocks;
pub const GAME_SCALE_MAX: f32 = clocks.SCALE_MAX;
pub const .{ FRAMES_KEPT, FrameNumbers, Spread, Summary, frames, summary } := numbers;
pub const .{ is_recording, is_replaying, record_begin, record_end, replay } := session;
pub const .{ text_keep, text_played } := session;
pub const SessionError := session.Error;

/// Whether the program has a `#context.State`.
const HAS_STATE: b8 = meta.tagged(contexts.State).count > 0;

/// What a frame that began inside another, while a window is dragged by its edge, may allocate.
const NESTED_BYTES_MAX: u64 = 67108864;

/// What the loop keeps from its start to its end: the frames' numbers, the systems and the entries on `context.live`.
const KEPT_BYTES_MAX: u64 = 67108864;

/// What the entries of `engine/shown` take: one small object for each shown value of the state.
const SHOWN_BYTES_MAX: u64 = 1048576;

/// A frame that took longer, as after the machine slept, counts as this long.
pub const ELAPSED_MAX := time.hours(24);
pub const TICK_MAX := time.seconds(10);
pub const TICKS_PER_FRAME_MAX: u32 = 1000;

/// What the loop steps by. It is read once a frame, so all ticks of one frame are alike.
pub const Pace := struct {
    tick: time.Duration = time.milliseconds(16);
    ticks_per_frame_max: u32 = 5;
};

/// Why no loop can step by it, `.none` where one can.
pub const Pace.refusal := fn(asked: Pace) -> ?String {
    if asked.tick <= time.Duration.{} or asked.tick > TICK_MAX {
        return .some("a tick takes more than nothing and 10 seconds at most");
    }
    if asked.ticks_per_frame_max == 0 or asked.ticks_per_frame_max > TICKS_PER_FRAME_MAX {
        return .some("a frame makes up for 1 to 1000 ticks");
    }
    return .none;
};

/// One frame, as the systems of it see it.
pub const Frame := struct {
    /// From 1.
    number: u64 = 0;
    /// Real time since the last frame, by which a draw animates what is no part of the simulation.
    seconds: f32 = 0.0;
    elapsed: time.Duration = .{};
    /// How long the program had run when it began: every `elapsed` before, so a session that is played has the same.
    began: time.Duration = .{};
    /// How far between the last tick and the next this frame is drawn, 0 to 1. A draw blends the two states by it.
    alpha: f32 = 1.0;
    /// How many ticks there have been.
    tick: u64 = 0;
};

/// One fixed step.
pub const Tick := struct {
    /// From 0, as the clock of the system that runs counts them, so no system sees a number twice: the game's stands
    /// while it is paused and goes on by two in a tick at double speed. `frame().tick` counts the program's.
    number: u64;
    /// Always the step, whatever the machine did.
    seconds: f32;
    step: time.Duration;
    /// How many steps the game takes in this tick: none while paused, 2 at double speed.
    game_steps: u32;
};

/// `context.app.options` holds them, and what is not read at the start alone may be changed there while the program runs.
pub const Options := struct {
    /// Reverse domain name. It names the save folder and groups the windows; empty takes the executable's name.
    app_id: String = "";
    /// The first window, `.none` for a program that opens its own or has none.
    window: ?window.Options = .{};
    /// Needs no window, GPU or sound device: the display is `window.headless()`, unless the context has one already, and
    /// no frame sleeps.
    is_headless: b8 = false;
    /// The fixed step, up to `TICK_MAX`.
    tick: time.Duration = time.milliseconds(16);
    /// How many ticks a frame makes up for a slow one, up to `TICKS_PER_FRAME_MAX`. What is owed beyond is dropped and
    /// counted.
    ticks_per_frame_max: u32 = 5;
    /// Where no window's vertical sync sets the pace. 0 is no limit.
    frames_per_second_max: u32 = 120;
    /// While no window has the focus, vertical sync or not. 0 for the same as with it.
    frames_per_second_unfocused_max: u32 = 0;
    /// Every frame takes exactly this long and none sleeps, for a capture or a check.
    fixed_frame: ?time.Duration = .none;
    /// Ends after so many frames, 0 for never, with a report of them.
    frames_max: u64 = 0;
    /// Ends when the last window closes.
    quits_with_last_window: b8 = true;
};

pub const Error := union {
    window: window.Error;
    /// `Options.tick` or `Options.ticks_per_frame_max` is out of bounds, and why.
    pace_refused: String;
    /// A system of an opening phase that is not `is_optional`. What opened before it has been closed.
    start_failed: struct { system: String; cause: error.Error; };
    /// What such a system needs and nothing provides.
    needs_missing: struct { system: String; facility: Facility; };
    /// The systems cannot be put in order.
    systems: SystemError;
    /// The GPU device was lost. Everything was closed as at any other end.
    device_lost;
    /// A session was played and went another way than it was recorded, which the log has said.
    replay_strayed;
    out_of_memory;
};

const APP_FRAMES: u64 = 0;
const APP_TICKS: u64 = 1;
const APP_DROPPED: u64 = 2;
const APP_SLEPT: u64 = 3;
const APP: live.Kind = .{
    name = "app",
    numbers = .{
        .{ name = "frames" },
        .{ name = "ticks" },
        .{ name = "dropped", unit = .nanoseconds },
        .{ name = "slept", unit = .nanoseconds },
    },
    states = .{ "opening", "running", "closing" },
};
const APP_RUNNING: u64 = 1;
const APP_CLOSING: u64 = 2;

/// `context.app`: everything of the loop in one place, for a debug window and for a loop of one's own.
#context.Field.{ name = "app" }
pub const App := struct {
    options: Options = .{};
    app_id: String = "";
    is_running: b8 = false;
    is_device_lost: b8 = false;
    /// What this frame steps by, from `options`.
    pace: Pace = .{};
    /// The last opening phase that began.
    opened: ?Phase = .none;
    now: Frame = .{};
    /// The tick that runs, `.none` between ticks.
    tick: ?Tick = .none;
    /// Whose system runs.
    turn: Clock = .program;
    /// See `is_running_again`.
    running_again: ?u64 = .none;
    /// When this frame began, `.none` where the next one starts to count anew.
    began: ?time.Duration = .none;
    /// Real time the simulation has yet to catch up with.
    behind: time.Duration = .{};
    /// When the frame paced last was to end.
    deadline: ?time.Duration = .none;
    /// See `display_paced`. Of the frame at hand.
    is_display_paced: b8 = false;
    /// What the frame at hand has cost so far.
    costs: FrameNumbers = .{};
    ring: Slice(*mut FrameNumbers) = .{};
    ring_count: u64 = 0;
    facilities: Facilities = .{};
    schedule: schedule.Schedule = .{};
    game: GameClock = .{};
    session: session.Session = .{};
    ends_at: ?time.Duration = .none;
    is_reported: b8 = false;
    signals: ?signal.Watch = .none;
    /// What stands from `begin` to `end`.
    memory: ?arena.Arena = .none;
    nested_memory: ?arena.Arena = .none;
    is_nested: b8 = false;
    object: live.Object = .{};
    /// The entries of what `context.state` holds, `engine/shown`.
    shown: Slice(*mut live.Object) = .{};
    /// What `shown` stands in, emptied by each `begin`.
    shown_memory: ?arena.Arena = .none;
};

/// Runs the program until it quits.
pub const run := fn(options: Options = .{}, site: meta.Location = meta.caller()) -> Result(void, Error) {
    begin(options, site)!;
    defer end();
    while is_running() limit none {
        frame_begin();
        phase_run(.frame);
        events_deliver();
        while let .some(tick) := tick_begin() limit none {
            tick_run(tick);
            tick_end();
        }
        draw();
        frame_end();
        hot.safe_point();
    }
    if context.app.is_device_lost {
        return .error(.device_lost);
    }
    session.replay_end();
    if session.has_strayed() {
        return .error(.replay_strayed);
    }
};

// The pieces of `run`.

/// Starts the display, opens the window, orders the systems and runs `device_open`, `asset_open` and `start`. When one of
/// them fails, everything that opened is closed again.
///
/// Under `nya watch` it runs again after a change no patch carries, R-029, and keeps the display, the windows and what
/// the modules find of theirs in the context.
pub const begin := fn(options: Options = .{}, site: meta.Location = meta.caller()) -> Result(void, Error) {
    let app := &mut context.app;
    if app.opened is .none {
        app.object = context.live.open(&APP, "app", site);
    }
    defer(.error) end();
    app.options = options;
    app.app_id = if options.app_id.count > 0 { options.app_id } else { path.stem(context.environment.executable) };
    app.is_device_lost = false;
    app.began = .none;
    app.behind = .{};
    app.deadline = .none;
    environment_read(app)!;
    session.pace_begin();
    let asked := pace_of(&app.options);
    if let .some(reason) := asked.refusal() {
        log.error("the program cannot start", .{ found = asked, reason }, site);
        return .error(.pace_refused(reason));
    }
    app.pace = asked;
    session.pace_keep(asked);
    if app.memory is .none {
        app.memory = .some(arena.Arena.create(.{ name = "app", capacity_bytes = KEPT_BYTES_MAX })!);
    }
    let .some(memory) := &mut app.memory else {
        unreachable;
    };
    if app.ring.count == 0 {
        app.ring = memory.push_uninitialized(FrameNumbers, FRAMES_KEPT)!;
        schedule.memory_set(memory)!;
        app.nested_memory = .some(arena.Arena.create(.{ name = "nested frame", capacity_bytes = NESTED_BYTES_MAX })!);
    }
    // Before any module starts a thread, which would take the signals from it.
    if app.signals is .none {
        app.signals = switch signal.Watch.create(.{}) {
            case .value(watch): { .some(watch) };
            case .error(refusal): {
                log.warn("the program ends at once on a signal", .{ code = refusal.code });
                .none
            };
        };
    }
    saves.start(app.app_id);
    event.start().map_error(fn(cause) Error.start_failed(.{ system = "engine/event.start", cause }))!;
    input.start()!;
    windows_open(app)!;
    schedule.build().map_error(fn(refusal) Error.systems(refusal))!;
    app.is_running = true;
    phase_enter(app, .device_open)!;
    phase_enter(app, .asset_open)!;
    phase_enter(app, .start)!;
    // Anew after a rerun, whose state may have other fields.
    shown.close(app.shown);
    app.shown = .{};
    if HAS_STATE {
        app.shown = shown.open(&mut context.state, shown_memory_take(app)!)!;
    }
    window.show_opened();
    context.live.state_set(app.object, APP_RUNNING);
    log.info(
        "the program runs",
        .{ app_id = app.app_id, systems = systems().count, windows = window.count(), facilities = app.facilities },
    );
    tell(.started);
};

/// The arena of the shown entries, emptied: each run of `begin` opens them anew, and an arena gives none back.
const shown_memory_take := fn(app: *mut App) -> Result(*mut arena.Arena, arena.OutOfMemory) {
    if app.shown_memory is .none {
        app.shown_memory = .some(arena.Arena.create(.{ name = "shown", capacity_bytes = SHOWN_BYTES_MAX })!);
    }
    let .some(memory) := &mut app.shown_memory else {
        unreachable;
    };
    memory.reset();
    return memory;
};

const pace_of := fn(options: *Options) -> Pace {
    return .{ tick = options.tick, ticks_per_frame_max = options.ticks_per_frame_max };
};

const phase_enter := fn(app: *mut App, phase: Phase) -> Result(void, Error) {
    app.opened = .some(phase);
    return schedule.phase_open(phase, app.options.is_headless).map_error(
        fn(refusal) switch refusal {
            case .failed(told): { Error.start_failed(.{ system = told.system, cause = told.cause }) };
            case .needs_missing(told): { Error.needs_missing(.{ system = told.system, facility = told.facility }) };
        },
    );
};

const windows_open := fn(app: *mut App) -> Result(void, Error) {
    if let .error(refusal) := window.start(.{ app_id = app.app_id }, app.options.is_headless) {
        if app.options.window is .some(_) {
            return .error(.window(refusal));
        }
        // It asked for none, so it may be one that answers a port or a terminal.
        log.debug("the program runs without a display", .{ refusal });
        return;
    }
    // A rerun of `main` finds its window open.
    if let .some(wanted) := app.options.window and window.count() == 0 {
        _ = window.create(wanted).map_error(fn(refusal) Error.window(refusal))!;
    }
    facility_set(.window, window.count() > 0);
};

/// What the person or the machine that starts the program asks of it, over what the program says itself.
const environment_read := fn(app: *mut App) -> Result(void, Error) {
    if let .some(seconds) := variable_seconds("NYA_FIXED_FRAME_S") {
        app.options.fixed_frame = .some(seconds);
    }
    if let .some(words) := context.environment.variable("NYA_EXIT_AFTER_FRAMES") {
        if let .value(count) := u64.parse(words) {
            app.options.frames_max = count;
        } else {
            log.warn("a variable is no count and is left out", .{ variable = "NYA_EXIT_AFTER_FRAMES", found = words });
        }
    }
    if let .some(seconds) := variable_seconds("NYA_EXIT_AFTER_SECONDS") {
        app.ends_at = .some(context.clock.elapsed() + seconds);
    }
    app.is_reported = app.options.frames_max > 0 or app.ends_at is .some(_);
    if let .some(place) := context.environment.variable("NYA_REPLAY") and not is_replaying() {
        replay(place, context.allocator).map_error(
            fn(refusal) Error.start_failed(.{ system = "engine/app.replay", cause = refusal }),
        )!;
    }
    if let .some(place) := context.environment.variable("NYA_RECORD") and not is_recording() {
        if let .error(refusal) := record_begin(place) {
            log.error("the session is not recorded", .{ path = place, refusal });
        }
    }
};

const variable_seconds := fn(name: String) -> ?time.Duration {
    let words := context.environment.variable(name)?;
    // Less than a nanosecond comes out as nothing, and a frame of nothing never ends.
    if let .value(count) := f64.parse(words) and let .some(asked) := time.Duration.from_seconds(count)
        and asked > time.Duration.{} {
            return .some(asked);
        }
    log.warn("a variable is no number of seconds and is left out", .{ variable = name, found = words });
    return .none;
};

/// Runs `stop`, `asset_close` and `device_close`, each only as far as its opening came, then closes the windows and the
/// display. A second call does nothing.
pub const end := fn() {
    let app := &mut context.app;
    app.is_running = false;
    context.live.state_set(app.object, APP_CLOSING);
    if app.is_reported and app.now.number > 0 {
        numbers.report();
    }
    if app.is_device_lost {
        // It draws nothing more and still takes back what stands on it, so what needs it closes as at any other end.
        facility_set(.gpu, true);
    }
    if app.opened is .some(_) {
        // Each leaves out the modules that never opened.
        phase_run(.stop);
        phase_run(.asset_close);
        phase_run(.device_close);
    }
    window.stop();
    input.stop();
    event.stop();
    session.stop();
    saves.stop();
    if let .some(watch) := &mut app.signals {
        watch.close();
    }
    if let .some(memory) := &mut app.nested_memory {
        memory.destroy();
    }
    shown.close(app.shown);
    shown.names_close();
    context.live.close(app.object);
    if let .some(memory) := &mut app.shown_memory {
        memory.destroy();
    }
    if let .some(memory) := &mut app.memory {
        memory.destroy();
    }
    *app = .{ is_device_lost = app.is_device_lost };
};

pub const is_running := fn() -> b8 {
    return context.app.is_running;
};

/// Ends the loop after this frame.
pub const quit := fn(site: meta.Location = meta.caller()) {
    if context.app.is_running {
        context.app.is_running = false;
        log.info("the program quits", .{ frames = context.app.now.number }, site);
    }
};

pub const frame := fn() -> Frame {
    return context.app.now;
};

/// The tick that runs, `.none` between ticks, which tells a function called from both which it is in.
pub const tick_now := fn() -> ?Tick {
    let app := &context.app;
    let .some(number) := app.running_again else {
        return app.tick;
    };
    // It may run between two ticks, as when a tool goes back in time.
    let seconds := convert.round_nearest(f32, app.pace.tick.seconds());
    return .some(.{ number, seconds, step = app.pace.tick, game_steps = 1 });
};

/// The clock of the system that runs, `.program` outside of ticks.
pub const clock_now := fn() -> Clock {
    return context.app.turn;
};

/// Whether the game's step at hand is one of the past, run once more from a copy of its world, as a rewind and a client
/// that predicted wrong do. It may be another step than the one that ran then, so it changes the game's state as any
/// does. What leaves the simulation, a sound or a message, is held back.
pub const is_running_again := fn() -> b8 {
    return context.app.running_again is .some(_);
};

/// For the module that runs steps again. Each is given its own number, which is what `tick_now` then says, and `defer`
/// sets back what stood before:
///
/// ```nya
/// let before := app.running_again_set(.some(number));
/// defer _ = app.running_again_set(before);
/// step(kept, rest, number, &input);
/// ```
pub const running_again_set := fn(number: ?u64) -> ?u64 {
    let before := context.app.running_again;
    context.app.running_again = number;
    return before;
};

/// The fixed step.
pub const step := fn() -> time.Duration {
    return context.app.pace.tick;
};

/// Tells of a point of the frame, which only its `when = .arrival` handlers hear.
const tell := fn(kind: event.Kind) {
    if let .error(refusal) := event.send(kind) {
        log.debug("nobody hears of it", .{ kind = meta.variant(kind), refusal });
    }
};

pub const frame_begin := fn() {
    let app := &mut context.app;
    let now := context.clock.monotonic();
    let mut elapsed := if let .some(before) := app.began { now - before } else { time.Duration.{} };
    if let .some(fixed) := app.options.fixed_frame {
        elapsed = fixed;
    }
    if is_replaying() {
        if let .some(kept) := session.frame_next() {
            elapsed = kept;
        } else {
            quit();
            elapsed = .{};
        }
    }
    elapsed = math.clamp(elapsed, time.Duration.{} ..= ELAPSED_MAX);
    pace_settle(app);
    session.frame_keep(elapsed, app.pace);
    app.began = .some(now);
    app.behind = app.behind + elapsed;
    let owed_max := app.pace.tick * convert.exact(s64, app.pace.ticks_per_frame_max);
    let mut dropped: time.Duration = .{};
    if app.behind > owed_max {
        dropped = app.behind - owed_max;
        app.behind = owed_max;
        context.live.add(app.object, APP_DROPPED, convert.saturate(u64, dropped.count));
    }
    app.now = .{
        number = app.now.number + 1,
        seconds = convert.round_nearest(f32, elapsed.seconds()),
        elapsed,
        began = app.now.began.add_saturate(app.now.elapsed),
        alpha = app.now.alpha,
        tick = app.now.tick,
    };
    app.costs = .{ number = app.now.number, interval = elapsed, dropped };
    app.is_display_paced = false;
    signals_read(app);
    tell(.frame_began);
};

/// Takes on a pace the program or a replay set in the options, or puts the options back where no loop can step by it.
const pace_settle := fn(app: *mut App) {
    let asked := pace_of(&app.options);
    if asked == app.pace {
        return;
    }
    if let .some(reason) := asked.refusal() {
        log.warn("the pace is refused and stays", .{ found = asked, reason, used = app.pace });
        app.options.tick = app.pace.tick;
        app.options.ticks_per_frame_max = app.pace.ticks_per_frame_max;
        return;
    }
    log.debug("the pace changes", .{ before = app.pace, after = asked });
    app.pace = asked;
};

const signals_read := fn(app: *mut App) {
    let .some(watch) := &mut app.signals else {
        return;
    };
    if watch.next(.some(.{})) is .some(_) {
        session.replay_leave();
        quit();
    }
};

/// Takes the display's events, sends them on and delivers all that wait, the input state among the hearers.
pub const events_deliver := fn() {
    let started := context.clock.monotonic();
    @trace("app.events") {
        if let .some(display) := context.windows.display and display.is_started {
            // Between two frames a system may say thousands, and never without end.
            while let .some(happened) := display.event_next(display) limit none {
                if is_replaying() {
                    replay_heard(&happened);
                } else {
                    event_pass(happened);
                }
            }
        }
        while let .some(said) := session.said_next() limit none {
            switch said {
                case .happened(happened): { event_pass(happened); };
                case .suspended: { suspend_now(); };
                case .resumed: { resume_now(); };
            }
        }
        event.deliver();
    }
    context.app.costs.events = context.clock.monotonic() - started;
};

const event_pass := fn(happened: event.Event) {
    session.event_keep(&happened);
    if let .error(refusal) := event.send_event(happened) {
        log.debug("an event of the display is lost", .{ kind = happened.name(), refusal });
    }
};

/// While a session plays, the machine only moves the real window and may end the program.
const replay_heard := fn(happened: *event.Event) {
    if happened.kind is .quit_requested or happened.kind is .window_close_requested {
        session.replay_leave();
        quit();
    }
    window.event_apply(happened);
};

/// What the program itself does about an event that no handler took. `event.deliver` calls it after the last one, so a
/// handler of `window_close_requested` that sets `is_handled` keeps the window, to ask whether to save.
pub const event_settle := fn(happened: *mut event.Event) {
    let app := &context.app;
    switch happened.kind {
        case .quit_requested: {
            if not happened.is_handled {
                quit();
            }
        };
        case .window_close_requested: {
            if not happened.is_handled and let .some(wanted) := happened.window and
                let .some(view) := window.get(wanted) {
                    view.close();
                }
        };
        case .window_opened, .window_closed: {
            facility_set(.window, window.count() > 0);
            if app.options.quits_with_last_window and happened.kind is .window_closed and window.count() == 0 {
                quit();
            }
        };
        case _: {};
    }
};

/// The next tick owed, `.none` when the simulation has caught up with the clock.
pub const tick_begin := fn() -> ?Tick {
    let app := &mut context.app;
    if not app.is_running or app.behind < app.pace.tick {
        return .none;
    }
    let tick: Tick = .{
        number = app.now.tick,
        seconds = convert.round_nearest(f32, app.pace.tick.seconds()),
        step = app.pace.tick,
        game_steps = clocks.advance(app.pace.tick),
    };
    app.tick = .some(tick);
    tell(.tick_began);
    input.tick_begin(context.app.game.advanced == time.Duration.{});
    return .some(tick);
};

/// Every `tick` system: those of the program's clock once, those of the game's as many times as it steps.
pub const tick_run := fn(tick: Tick) {
    let started := context.clock.monotonic();
    let game := &mut context.app.game;
    game.step_now = game.steps_total - math.min(game.steps_total, u64.(tick.game_steps));
    @trace("app.tick") {
        phase_run(.tick, .none, if tick.game_steps > 0 { .none } else { .some(.program) });
        if tick.game_steps > 0 {
            input.game_step_end();
        }
        for _ in 1 .. math.max(tick.game_steps, 1) {
            game.step_now += 1;
            phase_run(.tick, .none, .some(.game));
            input.game_step_end();
        }
    }
    let costs := &mut context.app.costs;
    costs.ticks = costs.ticks + (context.clock.monotonic() - started);
    costs.tick_count += 1;
    _ = tick_turn(.program);
};

/// The tick at hand, numbered as a system of `clock` counts it. `phase_run` asks before each.
pub const tick_turn := fn(clock: Clock) -> ?Tick {
    let app := &mut context.app;
    app.turn = clock;
    input.turn(clock);
    if let .some(tick) := &mut app.tick {
        tick.number = if clock == .game { app.game.step_now } else { app.now.tick };
    }
    return app.tick;
};

/// Rolls the input's edges over and counts the tick.
pub const tick_end := fn() {
    let app := &mut context.app;
    tell(.tick_ended);
    if HAS_STATE {
        session.state_keep(&mut context.state);
    }
    input.tick_end();
    app.tick = .none;
    app.now.tick += 1;
    app.behind = app.behind - app.pace.tick;
    context.live.add(app.object, APP_TICKS);
};

/// `draw_begin`, `draw` for every window that can be drawn on, and `draw_end`.
pub const draw := fn() {
    let app := &mut context.app;
    let share := convert.round_nearest(f32, app.behind.count) / convert.round_nearest(f32, app.pace.tick.count);
    app.now.alpha = math.clamp(share, 0.0 ..= 1.0);
    let started := context.clock.monotonic();
    @trace("app.draw") {
        tell(.draw_began);
        phase_run(.draw_begin);
        for view in window.walk() {
            if view.is_drawable() {
                phase_run(.draw, .some(view));
            }
        }
        phase_run(.draw_end);
        tell(.draw_ended);
    }
    app.costs.draw = context.clock.monotonic() - started;
};

/// Runs `frame_end`, empties `context.temporary`, keeps the numbers and sleeps up to the frame rate.
pub const frame_end := fn() {
    let app := &mut context.app;
    phase_run(.frame_end);
    if HAS_STATE {
        shown.show(&mut context.state, app.shown);
    }
    input.frame_end();
    app.costs.memory_bytes = context.temporary.statistics().used_bytes;
    context.temporary.reset();
    tell(.frame_ended);
    let ended := context.clock.monotonic();
    app.costs.work = ended - app.began.or(ended);
    pace(app, ended);
    schedule.times_roll();
    numbers.keep(app.costs);
    context.live.add(app.object, APP_FRAMES);
    log.histogram("app.frame_work_ms", app.costs.work.milliseconds());
    if app.now.number == 1 {
        log.info("first frame", .{ after = context.clock.elapsed(), work = app.costs.work });
    }
    let has_ended := if let .some(at) := app.ends_at { context.clock.elapsed() >= at } else { false };
    if has_ended or (app.options.frames_max > 0 and app.now.number >= app.options.frames_max) {
        session.replay_leave();
        quit();
    }
};

/// The least a frame takes, `.none` where nothing holds it back.
const frame_least := fn(app: *App) -> ?time.Duration {
    let options := &app.options;
    if options.is_headless or options.fixed_frame is .some(_) {
        return .none;
    }
    if is_replaying() {
        return .some(app.now.elapsed);
    }
    let is_unfocused := window.count() > 0 and not window.has_focus();
    if is_unfocused and options.frames_per_second_unfocused_max > 0 {
        return .some(period(options.frames_per_second_unfocused_max));
    }
    if options.frames_per_second_max == 0 or app.is_display_paced {
        return .none;
    }
    return .some(period(options.frames_per_second_max));
};

const period := fn(frames_per_second: u32) -> time.Duration {
    return time.nanoseconds(1000000000 / convert.exact(s64, frames_per_second));
};

/// Taking this frame's picture waited for the display, so the loop does not sleep on top of that. The GPU module calls it
/// for each window whose screen presents by vertical sync, whatever the window had asked for.
pub const display_paced := fn() {
    context.app.is_display_paced = true;
};

/// Keeps to a grid of deadlines, so that one long sleep is made up by the next. More than a period behind it starts anew
/// from this frame, for time owed is dropped and not raced after.
const pace := fn(app: *mut App, now: time.Duration) {
    let .some(least) := frame_least(app) else {
        app.deadline = .none;
        return;
    };
    let fresh := app.began.or(now) + least;
    let mut deadline := if let .some(before) := app.deadline { before + least } else { fresh };
    if deadline + least < now {
        deadline = fresh;
    }
    app.deadline = .some(deadline);
    if now >= deadline {
        return;
    }
    @trace("app.sleep") { context.clock.sleep(deadline - now); }
    app.costs.slept = context.clock.monotonic() - now;
    context.live.add(app.object, APP_SLEPT, convert.saturate(u64, app.costs.slept.count));
};

// What the platform does to the loop.

/// A frame inside `events_deliver`, for a system that keeps the program there as long as a window is dragged by its edge.
/// The display calls it. A session that is recorded or played leaves such frames out, since their place among the events
/// is nowhere written.
pub const frame_nested := fn() {
    let app := &mut context.app;
    if app.is_nested or not app.is_running or is_recording() or is_replaying() or context.events.depth > 0 {
        return;
    }
    let .some(memory) := &mut app.nested_memory else {
        return;
    };
    app.is_nested = true;
    defer app.is_nested = false;
    let outer := app.costs;
    defer app.costs = outer;
    memory.reset();
    // What the outer frame holds in its memory has to stand until the drag is over.
    with context.temporary = memory {
        // No event is delivered before the drag ends, so each window's new size is asked for.
        if let .some(display) := context.windows.display {
            for view in window.walk() {
                display.read(display, view);
            }
        }
        frame_begin();
        phase_run(.frame);
        while let .some(tick) := tick_begin() limit none {
            tick_run(tick);
            tick_end();
        }
        draw();
    }
};

/// The platform is about to stop the program and may never let it run again, so its handlers hear of it now and not in
/// the next frame. The display calls it.
pub const suspending := fn() {
    // A session that plays says itself when the program was suspended.
    if not is_replaying() {
        session.suspended_keep();
        suspend_now();
        // The platform may never let it go on.
        session.write_out();
    }
};

/// The time away is no time of the program's. The display calls it.
pub const resumed := fn() {
    if not is_replaying() {
        session.resumed_keep();
        resume_now();
    }
};

/// What `suspending` does, for a session that plays.
pub const suspend_now := fn() {
    log.info("the platform suspends the program", .{});
    tell(.suspending);
    event.deliver();
};

/// What `resumed` does, for a session that plays.
pub const resume_now := fn() {
    time_rebase();
    tell(.resumed);
};

/// The next frame counts from its own start, after a wait that is not the program's: a debugger, a file dialog.
pub const time_rebase := fn() {
    context.app.began = .none;
    context.app.behind = .{};
    context.app.deadline = .none;
};

pub const facilities := fn() -> Facilities {
    return context.app.facilities;
};

/// A module says what is up and what is gone, where its systems' `provides` does not.
pub const facility_set := fn(facility: Facility, is_there: b8) {
    let app := &mut context.app;
    let before := facility in app.facilities;
    if before != is_there {
        app.facilities = if is_there { app.facilities.with(facility) } else { app.facilities.without(facility) };
        log.debug("facility", .{ facility, is_there });
    }
};

/// The GPU module calls it when the device is gone: nothing draws any more, the loop ends in order after this frame, and
/// `run` answers `device_lost`. `reason` is the call that found it and what it said, and is logged here alone.
pub const device_lost := fn(reason: String, site: meta.Location = meta.caller()) {
    log.error("the GPU device is lost", .{ reason }, site);
    context.app.is_device_lost = true;
    facility_set(.gpu, false);
    quit();
};
