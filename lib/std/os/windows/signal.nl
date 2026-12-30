//! The console's control events, which Windows hands to a function on a thread of its own. That function puts the event
//! down in the platform table and wakes the watch, and does nothing else. `std/platform/signal` is the module over it.
scope signal;

const c := scope "std/c";
const code := scope "std/os/windows/code";
const convert := scope "std/convert";
const meta := scope "std/meta";
const platform := scope "std/platform";
const signals := scope "std/platform/signal";
const time := scope "std/time";
const wait := scope "std/os/windows/thread";

const CONTROL_C: u32 = 0;
/// What `std/process` asks a program it started to end with, and Ctrl-Break sends.
const CONTROL_BREAK: u32 = 1;
const CONTROL_CLOSE: u32 = 2;
const CONTROL_LOGOFF: u32 = 5;
const CONTROL_SHUTDOWN: u32 = 6;

const SLEEP_FOREVER: u32 = u32.maximum;

/// What the system's own handler ends a program with.
const EXIT_CONTROL_C: u32 = 0xC000013A;

@c_import(.{ library = "kernel32", symbol = "SetConsoleCtrlHandler" })
const console_handler_set: fn(handler: c_fn(fn(event: u32) -> s32), is_added: s32) -> s32;

@c_import(.{ library = "kernel32", symbol = "Sleep" })
const c_sleep: fn(milliseconds: u32);

@c_import(.{ library = "kernel32", symbol = "ExitProcess" })
const process_exit: fn(exit_code: u32) -> noreturn;

/// It counts and wakes and has no span: it runs on a thread of the system's own, with the context of the thread that
/// made the first watch.
@trace(false)
@c_export("nya_console_handler")
const handler := fn(event: u32) -> s32 {
    let signal: signals.Signal = switch event {
        case CONTROL_C, CONTROL_BREAK: { .interrupt };
        case CONTROL_CLOSE: { .terminate };
        case CONTROL_LOGOFF, CONTROL_SHUTDOWN: { .hangup };
        case _: { return 0; };
    };
    let table := context.platform;
    if table.signals_watched[meta.enum_value(signal)].load(.acquire) == 0 {
        return 0;
    }
    put_down(table, signal);
    if event != CONTROL_C and event != CONTROL_BREAK {
        // The system ends the program as soon as this returns, and by itself some seconds later, which is the time the
        // program has to end on its own.
        c_sleep(SLEEP_FOREVER);
    }
    return 1;
};

@trace(false)
const put_down := fn(table: *platform.Table, signal: signals.Signal) {
    table.signals_pending[meta.enum_value(signal)].add(1, .release);
    table.signals_arrived.add(1, .release);
    wait.wake(&table.signals_arrived, u32.maximum);
};

/// The handle holds what the watch takes, one bit each.
pub const watch := fn(table: *mut platform.Table, watched: signals.Set) -> Result(u64, platform.Failure) {
    for signal in meta.values(signals.Signal) {
        let index := meta.enum_value(*signal);
        // What came for a watch that is gone is not for this one.
        if watched.has(*signal) and table.signals_watched[index].load(.acquire) == 0 {
            table.signals_pending[index].store(0, .release);
        }
    }
    let was_handled := table.signals_are_handled.exchange(true, .acquire_release);
    if not was_handled and console_handler_set(c.callback(handler, context), 1) == 0 {
        let refused := code.last();
        table.signals_are_handled.store(false, .release);
        return .error(.{ operation = .signal_watch, code = refused });
    }
    return watched.bits();
};

/// Whether one of `signal` waited.
const take := fn(table: *platform.Table, signal: signals.Signal) -> b8 {
    let pending := &table.signals_pending[meta.enum_value(signal)];
    let mut count := pending.load(.acquire);
    while count > 0 limit none {
        switch pending.compare_exchange(count, count - 1, .acquire_release) {
            case .value(_): { return true; };
            case .error(found): { count = found; };
        }
    }
    return false;
};

pub const next := fn(table: *mut platform.Table, handle: u64, timeout: ?time.Duration) -> ?signals.Signal {
    let watched := signals.Set.from_bits(convert.truncate(u32, handle));
    let deadline := if let .some(duration) := timeout { .some(context.clock.monotonic() + duration) } else { .none };
    loop limit none {
        // Before the look, so one that comes after it ends the wait.
        let arrived := table.signals_arrived.load(.acquire);
        for signal in meta.values(signals.Signal) {
            if watched.has(*signal) and take(table, *signal) {
                return .some(*signal);
            }
        }
        let mut left: ?u64 = .none;
        if let .some(end) := deadline {
            let rest := (end - context.clock.monotonic()).nanoseconds();
            if rest <= 0 {
                return .none;
            }
            left = .some(convert.exact(u64, rest));
        }
        wait.wait(&table.signals_arrived, arrived, left);
    }
};

/// The handler lets go what no watch takes any more.
pub const unwatch := fn(_: *mut platform.Table, _: u64, _: signals.Set) {};

/// The system raises none of these events in a program by itself, so a watch gets it from here, and without one the
/// program ends as the event would end it.
pub const raise := fn(table: *mut platform.Table, signal: signals.Signal) -> Result(void, platform.Failure) {
    if signal == .suspend or signal == .resume {
        return .error(.{ operation = .signal_raise, code = code.NOT_SUPPORTED });
    }
    if table.signals_watched[meta.enum_value(signal)].load(.acquire) == 0 {
        process_exit(EXIT_CONTROL_C);
    }
    put_down(table, signal);
};

/// There is no such thing here.
pub const suspend := fn(_: *mut platform.Table) -> Result(void, platform.Failure) {
    return .error(.{ operation = .signal_suspend, code = code.NOT_SUPPORTED });
};
