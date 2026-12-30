//! The signals that ask a program to end or to stand still for a while. A watch takes them from the system's default,
//! which does so at once, and hands them out as values where the program reads them, so no code ever runs inside one,
//! R-317.
//!
//! ```nya
//! let mut watch := signal.Watch.create()!;
//! defer watch.close();
//! while is_running limit none {
//!     if watch.next(.some(.{})) is .some(_) {
//!         is_running = false;
//!     }
//! }
//! ```
scope signal;

const atomic := scope "std/atomic";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const platform := scope "std/platform";
const time := scope "std/time";

pub const Signal := enum u8 {
    /// Ctrl and C: `SIGINT`, or the console's control event.
    interrupt = 0;
    /// Somebody asks for the end: `SIGTERM`, or the console window closing.
    terminate = 1;
    /// The terminal is gone: `SIGHUP`, or the user logging off and the machine shutting down.
    hangup = 2;
    /// Ctrl and Z in a shell: `SIGTSTP`. Whoever takes it calls `suspend` once the program is ready to stand still.
    /// Windows has neither this nor the next.
    suspend = 3;
    /// The program goes on after it stood still: `SIGCONT`.
    resume = 4;
};

pub const COUNT: u64 = meta.values(Signal).count;

/// Counts by `Signal`.
pub const Counts := atomic.Atomic(u32)[COUNT];

const Signal.bit := fn(signal: Signal) -> u32 {
    return 1 << meta.enum_value(signal);
};

pub const Set := struct {
    interrupt: b8 = true;
    terminate: b8 = true;
    hangup: b8 = true;
    suspend: b8 = false;
    resume: b8 = false;
};

pub const NOTHING: Set = .{ interrupt = false, terminate = false, hangup = false };

pub const Set.from_bits := fn(bits: u32) -> Set {
    return .{
        interrupt = (bits & Signal.interrupt.bit()) != 0,
        terminate = (bits & Signal.terminate.bit()) != 0,
        hangup = (bits & Signal.hangup.bit()) != 0,
        suspend = (bits & Signal.suspend.bit()) != 0,
        resume = (bits & Signal.resume.bit()) != 0,
    };
};

/// The inverse of `Set.from_bits`: one bit for each signal, by its number.
pub const Set.bits := fn(signals: Set) -> u32 {
    let mut bits: u32 = 0;
    for signal in meta.values(Signal) {
        bits |= if signals.has(*signal) { signal.bit() } else { 0 };
    }
    return bits;
};

/// Those that `counts` has at 0.
const Set.uncounted := fn(signals: Set, counts: *Counts) -> Set {
    let mut bits: u32 = 0;
    for signal in meta.values(Signal) {
        let is_counted := counts[meta.enum_value(*signal)].load(.acquire) > 0;
        bits |= if signals.has(*signal) and not is_counted { signal.bit() } else { 0 };
    }
    return Set.from_bits(bits);
};

const Set.count_in := fn(signals: Set, counts: *Counts) {
    for signal in meta.values(Signal) {
        if signals.has(*signal) {
            counts[meta.enum_value(*signal)].add(1, .acquire_release);
        }
    }
};

const Set.count_out := fn(signals: Set, counts: *Counts) {
    for signal in meta.values(Signal) {
        if signals.has(*signal) {
            counts[meta.enum_value(*signal)].subtract(1, .acquire_release);
        }
    }
};

pub const Set.has := fn(signals: Set, signal: Signal) -> b8 {
    return switch signal {
        case .interrupt: { signals.interrupt };
        case .terminate: { signals.terminate };
        case .hangup: { signals.hangup };
        case .suspend: { signals.suspend };
        case .resume: { signals.resume };
    };
};

/// The numbers of a watch, in the order of `Signal`.
const WATCH: live.Kind = .{
    name = "signal watch",
    numbers = .{
        .{ name = "interrupts" },
        .{ name = "terminates" },
        .{ name = "hangups" },
        .{ name = "suspends" },
        .{ name = "resumes" },
    },
};

/// One program has one watch of a signal at a time: a second one would take turns with the first.
@opaque
pub const Watch := struct {
    handle: u64;
    /// What it takes now, and what it would take if no other watch did.
    signals: Set;
    wanted: Set;
    is_behind: b8;
    object: live.Object;
};

/// Create it on the program's main thread: the system hands a signal to any thread that lets it in, and every thread
/// that `std/thread` starts leaves these to the main one.
pub const Watch.create := fn(
    signals: Set = .{},
    site: meta.Location = meta.caller(),
) -> Result(Watch, platform.Failure) {
    // Before the signals are taken, so that a watch behind makes way.
    let table := context.platform;
    signals.count_in(&table.signals_owned);
    defer(.error) signals.count_out(&table.signals_owned);
    let handle := take(signals, site)!;
    let object := context.live.open(&WATCH, "signals", site);
    return .{ handle, signals, wanted = signals, is_behind = false, object };
};

/// A watch for a library that has to act before the system's default does, as `std/terminal` puts the terminal back. It
/// leaves to a watch of `create` what that one takes, also when that one comes later.
pub const Watch.create_behind := fn(
    signals: Set,
    site: meta.Location = meta.caller(),
) -> Result(Watch, platform.Failure) {
    let free := signals.uncounted(&context.platform.signals_owned);
    let handle := take(free, site)!;
    let object := context.live.open(&WATCH, "signals behind", site);
    return .{ handle, signals = free, wanted = signals, is_behind = true, object };
};

const take := fn(signals: Set, site: meta.Location) -> Result(u64, platform.Failure) {
    let table := context.platform;
    let handle := switch table.signal_watch(signals) {
        case .value(handle): { handle };
        case .error(failure): {
            log.error("signals cannot be watched", .{ code = failure.code }, site);
            return .error(failure);
        };
    };
    signals.count_in(&table.signals_watched);
    return handle;
};

/// What another watch takes stays with it, and the rest goes back to the system.
const release := fn(handle: u64, signals: Set) {
    let table := context.platform;
    signals.count_out(&table.signals_watched);
    table.signal_unwatch(handle, signals.uncounted(&table.signals_watched));
};

/// Gives up what a watch of the program has taken since, and takes back what it no longer does.
const Watch.follow := fn(watch: *mut Watch, site: meta.Location = meta.caller()) {
    let free := watch.wanted.uncounted(&context.platform.signals_owned);
    if free == watch.signals {
        return;
    }
    // Refused, it keeps what it has and tries again at the next call.
    if let .value(handle) := take(free, site) {
        release(watch.handle, watch.signals);
        watch.handle = handle;
        watch.signals = free;
    }
};

/// The next signal, waiting up to `timeout` for it, without end for `.none`.
pub const Watch.next := fn(watch: *mut Watch, timeout: ?time.Duration = .none) -> ?Signal {
    if watch.is_behind {
        watch.follow();
    }
    let mut found: ?Signal = .none;
    @trace("signal.wait") {
        found = context.platform.signal_next(watch.handle, timeout);
    }
    if let .some(signal) := found {
        context.live.add(watch.object, meta.enum_value(signal));
        log.info("signal received", .{ signal });
    }
    return found;
};

/// Gives the watched signals back to the system, which ends the program by them again.
#resource.Release
pub const Watch.close := fn(watch: *mut Watch) {
    if not watch.is_behind {
        watch.signals.count_out(&context.platform.signals_owned);
    }
    release(watch.handle, watch.signals);
    context.live.close(watch.object);
};

/// Sends this program a signal as if from outside: a watch gets it, and without one the system ends the program.
pub const raise := fn(signal: Signal) -> Result(void, platform.Failure) {
    log.info("signal raised", .{ signal });
    return context.platform.signal_raise(signal);
};

/// Stops the program, and with it the others of its pipeline, as Ctrl and Z does in a shell, and returns once the shell
/// lets it go on. Where nobody could do that, the system refuses to stop it, and this returns at once.
pub const suspend := fn() -> Result(void, platform.Failure) {
    log.info("program suspended");
    let result := context.platform.signal_suspend();
    log.info("program resumed");
    return result;
};
