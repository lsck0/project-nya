//! Commands of the person's own that run on a program's events: a sound when a window gains the focus, a backup when a
//! save is written. They stand in `hooks.nc` in the user's configuration directory, once under `nya` for every program
//! and once under the program's own name:
//!
//! ```
//! .{ hooks = .{
//!     .{ on = .window_focus_gained, run = .{ "notify-send", "back again" } },
//!     .{ on = .save_written, run = .{ "backup-saves" } },
//! } }
//! ```
//!
//! A program that wants them imports this module; without a file nothing is allocated and nothing listens. A command
//! gets the event's name in `NYA_HOOK_EVENT` and the program's in `NYA_HOOK_APP`, no input, and its output goes nowhere.
//! A session that is replayed and a headless run have none, for nobody sits there; in a simulation both the file and the
//! commands are the simulation's own.
//!
//! Faults a simulation injects: a file that is missing, cut or refused through `context.files`, a command that does not
//! start, fails or never ends through `context.processes`.
scope hooks;

const app := scope "engine/app";
const environment := scope "std/environment";
const event := scope "engine/event";
const file := scope "std/file";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const path := scope "std/path";
const process := scope "std/process";
const serde := scope "std/serde";
const time := scope "std/time";

pub const HOOKS_MAX: u64 = 64;
pub const WORDS_MAX: u64 = 8;
pub const WORD_BYTES_MAX: u64 = 255;
/// Commands that run at once, of all hooks together. One more waits, and the log names those that run, since one that
/// never ends keeps its place for good.
pub const RUNNING_MAX: u64 = 4;
/// Between two starts of one hook, so an event that comes in bursts does not start a hundred programs. The last of a
/// burst starts one when the time is over, so a backup has the newest save.
pub const INTERVAL_LEAST: time.Duration = time.milliseconds(1000);

const FILE := "hooks.nc";
/// The directory of the hooks every program runs.
const EVERY_PROGRAM := "nya";

/// As the file states it.
pub const Hook := struct {
    on: event.Name;
    /// The program and its arguments. No shell reads them.
    run: Slice(*String);
};

const Document := struct { hooks: Slice(*Hook); };

/// One of a reading of the files. After a rerun of `main` it names none.
pub const HookId := distinct u32;

/// One hook as it stands: a debug window's row.
pub const HookRow := struct {
    id: HookId;
    hook: Hook;
    /// The file it is from.
    source: String;
    started: u64 = 0;
    /// Whether it starts as soon as `INTERVAL_LEAST` and `RUNNING_MAX` let it.
    is_due: b8 = false;
    /// Left out because one was due already.
    skipped: u64 = 0;
    failed: u64 = 0;
    last: ?time.Duration = .none;
};

const HOOKS_STARTED: u64 = 0;
const HOOKS_SKIPPED: u64 = 1;
const HOOKS_FAILED: u64 = 2;
const HOOKS_RUNNING: u64 = 3;
const HOOKS: live.Kind = .{
    name = "user hooks",
    numbers = .{
        .{ name = "started" },
        .{ name = "skipped" },
        .{ name = "failed" },
        .{ name = "running", bound = .refuses },
    },
};

const Running := struct {
    process: process.Process;
    /// Its row may be gone before the command ends.
    hook: HookId;
    program: String;
    started: time.Duration;
};

/// `context.hooks`.
#context.Field.{ name = "hooks" }
pub const Hooks := struct {
    rows: HookRow[];
    running: Running[];
    handlers: event.HandlerId[];
    next_id: u32 = 1;
    /// The log has said that all the places are taken.
    is_full_told: b8 = false;
    object: live.Object = .{};
};

pub const hooks := fn() -> Slice(*HookRow) {
    return context.hooks.rows.items;
};

#app.System.{ phase = .start, is_optional = true }
const hooks_load := fn() {
    let state := &mut context.hooks;
    // A rerun of `main` finds the ones of before.
    handlers_drop();
    state.rows.clear();
    if app.is_replaying() or context.app.options.is_headless {
        log.debug("the user's hooks are left out", .{ is_replaying = app.is_replaying() });
        return;
    }
    file_load(EVERY_PROGRAM);
    file_load(context.app.app_id);
    if state.rows.items.count == 0 {
        return;
    }
    if state.object == live.Object.{} {
        state.object = context.live.open(&HOOKS, "user hooks", meta.caller());
    }
    context.live.capacity_set(state.object, HOOKS_RUNNING, RUNNING_MAX);
    for index in 0 .. state.rows.items.count {
        let kind := state.rows.items[index].hook.on;
        if not is_first_of(kind, index) {
            continue;
        }
        let .value(added) := event.handler_add(kind, event_heard, .{ name = "user hooks", order = 1 }) else {
            log.error("a user hook is not heard: no memory", .{ event = kind });
            continue;
        };
        if state.handlers.push(added) is .error(_) {
            event.handler_remove(added);
            log.error("a user hook is not heard: no memory", .{ event = kind });
        }
    }
    log.info("user hooks", .{ count = state.rows.items.count });
};

const handlers_drop := fn() {
    for added in context.hooks.handlers {
        event.handler_remove(*added);
    }
    context.hooks.handlers.clear();
};

/// One handler a kind serves all its hooks.
const is_first_of := fn(kind: event.Name, index: u64) -> b8 {
    for before in context.hooks.rows.items[0 .. index] {
        if before.hook.on == kind {
            return false;
        }
    }
    return true;
};

const file_load := fn(application: String) {
    let memory := context.allocator;
    let .value(directory) := context.environment.user_directory(.configuration, application, context.temporary) else {
        return;
    };
    let .value(place) := path.join(memory, directory, FILE) else {
        return;
    };
    let bytes := switch file.read_all(place, context.temporary) {
        case .value(bytes): { bytes };
        // Most people have none.
        case .error(.not_found(_)): { return; };
        case .error(refusal): {
            log.warn("the user's hooks are not read", .{ path = place, reason = refusal.reason() });
            return;
        };
    };
    let document := switch serde.nc_parse(Document, bytes, memory, .{ source = place }) {
        case .value(document): { document };
        case .error(refusal): {
            log.warn("the user's hooks are left out: the file is wrong", .{ path = place, refusal });
            return;
        };
    };
    for hook in document.hooks {
        if let .some(reason) := refusal_of(hook) {
            log.warn("a user hook is left out", .{ path = place, event = hook.on, reason });
            continue;
        }
        let state := &mut context.hooks;
        if state.rows.push(.{ id = HookId.(state.next_id), hook = *hook, source = place }) is .error(_) {
            log.warn("the user's other hooks are left out: no memory", .{ path = place });
            return;
        }
        state.next_id += 1;
    }
};

const refusal_of := fn(hook: *Hook) -> ?String {
    if is_frequent(hook.on) {
        return .some("the event comes many times a second");
    }
    if hook.run.count == 0 or hook.run.count > WORDS_MAX {
        return .some("a command has 1 to 8 words");
    }
    for word in hook.run {
        if word.count > WORD_BYTES_MAX {
            return .some("a word of the command is longer than 255 bytes");
        }
    }
    if context.hooks.rows.items.count >= HOOKS_MAX {
        return .some("there are 64 others");
    }
    return .none;
};

const is_frequent := fn(kind: event.Name) -> b8 {
    return switch kind {
        case .mouse_moved, .mouse_wheel, .finger_moved, .text_composed, .drop_moved, .gamepad_axis: { true };
        case _: { event.is_frame_point(kind) };
    };
};

const event_heard := fn(happened: *mut event.Event) {
    let name := happened.name();
    for index in 0 .. context.hooks.rows.items.count {
        if context.hooks.rows.items[index].hook.on == name {
            hook_start(index);
        }
    }
};

/// Starts it now, or leaves it due.
const hook_start := fn(index: u64) {
    let state := &mut context.hooks;
    let row := &mut state.rows.items[index];
    let now := context.clock.elapsed();
    let is_early := if let .some(last) := row.last { now - last < INTERVAL_LEAST } else { false };
    if is_early or state.running.items.count >= RUNNING_MAX {
        if row.is_due {
            row.skipped += 1;
            context.live.add(state.object, HOOKS_SKIPPED);
        }
        row.is_due = true;
        if not is_early {
            full_tell();
        }
        return;
    }
    row.is_due = false;
    row.last = .some(now);
    let variables: environment.Variable[_] = .{
        .{ name = "NYA_HOOK_EVENT", value = f"{row.hook.on}" },
        .{ name = "NYA_HOOK_APP", value = context.app.app_id },
    };
    let mut started := switch process.start(row.hook.run, .{ streams = .discarded, environment = variables[..] }) {
        case .value(started): { started };
        case .error(refusal): {
            hook_failed(.some(row));
            // The program alone, here and below, for a word after it may be a token.
            log.warn("a user hook does not start", .{ program = row.hook.run[0], refusal });
            return;
        };
    };
    let taken: Running = .{ process = started, hook = row.id, program = row.hook.run[0], started = now };
    if state.running.push(taken) is .error(_) {
        started.abandon();
        hook_failed(.some(row));
        return;
    }
    row.started += 1;
    context.live.add(state.object, HOOKS_STARTED);
    context.live.add(state.object, HOOKS_RUNNING);
};

const hook_failed := fn(row: ?*mut HookRow) {
    if let .some(known) := row {
        known.failed += 1;
    }
    context.live.add(context.hooks.object, HOOKS_FAILED);
};

const hook_find := fn(hook: HookId) -> ?*mut HookRow {
    for row in context.hooks.rows.items {
        if row.id == hook {
            return .some(row);
        }
    }
    return .none;
};

/// Once until a place is free again.
const full_tell := fn() {
    let state := &mut context.hooks;
    if state.is_full_told {
        return;
    }
    state.is_full_told = true;
    log.warn("user hooks wait until a command ends", .{ running_max = RUNNING_MAX });
    for one in state.running.items {
        log.warn("  it runs still", .{ program = one.program, since = one.started, now = context.clock.elapsed() });
    }
};

/// Takes the ends of the commands, which would stay as dead processes otherwise, and starts what was due.
#app.System.{ phase = .frame }
const hooks_reap := fn() {
    let state := &mut context.hooks;
    let mut index: u64 = 0;
    while index < state.running.items.count {
        let one := &mut state.running.items[index];
        let has_ended := switch one.process.wait_for(.{}) {
            case .value(.none): { false };
            case .value(.some(end)): {
                if end.exit_code != 0 {
                    hook_failed(hook_find(one.hook));
                    log.warn("a user hook failed", .{ program = one.program, exit_code = end.exit_code });
                }
                true
            };
            case .error(refusal): {
                hook_failed(hook_find(one.hook));
                log.warn("a user hook is lost sight of", .{ program = one.program, refusal });
                true
            };
        };
        if has_ended {
            _ = state.running.remove_swap(index);
            state.is_full_told = false;
            context.live.subtract(state.object, HOOKS_RUNNING);
        } else {
            index += 1;
        }
    }
    let now := context.clock.elapsed();
    for number in 0 .. state.rows.items.count {
        let row := &state.rows.items[number];
        if not row.is_due or state.running.items.count >= RUNNING_MAX {
            continue;
        }
        let is_early := if let .some(last) := row.last { now - last < INTERVAL_LEAST } else { false };
        if not is_early {
            hook_start(number);
        }
    }
};

/// A command still running is left to end by itself: it is the person's, and a backup must not be cut short.
#app.System.{ phase = .stop }
const hooks_stop := fn() {
    // The last save before the end is the one a backup is for.
    for index in 0 .. context.hooks.rows.items.count {
        let row := &mut context.hooks.rows.items[index];
        if row.is_due and context.hooks.running.items.count < RUNNING_MAX {
            row.last = .none;
            hook_start(index);
        }
    }
    handlers_drop();
    context.live.close(context.hooks.object);
    context.hooks = .{};
};
