//! Signals read from a descriptor, so that no handler ever runs. `std/platform/signal` is the module over it.
scope signal;

const clock := scope "std/os/linux/time";
const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const file := scope "std/os/linux/file";
const math := scope "std/math";
const meta := scope "std/meta";
const platform := scope "std/platform";
const signals := scope "std/platform/signal";
const time := scope "std/time";

const HANGUP: s32 = 1;
const INTERRUPT: s32 = 2;
const TERMINATE: s32 = 15;
const CONTINUE: s32 = 18;
const STOP_ASKED: s32 = 20;

/// In place of a process, the group of the calling one.
const OWN_GROUP: s32 = 0;

const BLOCK: s32 = 0;
const UNBLOCK: s32 = 1;
const REPLACE: s32 = 2;

const CLOSE_ON_EXECUTE: s32 = 0o2000000;
const NOT_BLOCKING: s32 = 0o4000;
const POLL_READABLE: s16 = 1;

const NANOSECONDS_PER_MILLISECOND: s64 = 1000000;

@c_layout
const SignalSet := struct {
    words: u64[16] = .{};
};

/// One record of a signal descriptor, 128 bytes by the kernel's interface.
@c_layout
const Record := struct {
    number: u32 = 0;
    others: u32[31] = .{};
};

@c_layout
const PollEntry := struct {
    descriptor: s32;
    wanted: s16 = POLL_READABLE;
    ready: s16 = 0;
};

/// Answers the number itself.
@c_import(.{ library = "c" })
const pthread_sigmask: fn(how: s32, set: *SignalSet, before: ?*mut SignalSet) -> s32;

@c_import(.{ library = "c", symbol = "signalfd" })
const signal_descriptor: fn(descriptor: s32, set: *SignalSet, flags: s32) -> s32;

@c_import(.{ library = "c" })
const poll: fn(entries: *mut PollEntry, count: u64, timeout_milliseconds: s32) -> s32;

@c_import(.{ library = "c" })
const kill: fn(process: s32, number: s32) -> s32;

@c_import(.{ library = "c" })
const pthread_self: fn() -> u64;

/// Answers the number itself.
@c_import(.{ library = "c" })
const pthread_kill: fn(thread: u64, number: s32) -> s32;

@c_import(.{ library = "c" })
const getpid: fn() -> s32;

const number_of := fn(signal: signals.Signal) -> s32 {
    return switch signal {
        case .interrupt: { INTERRUPT };
        case .terminate: { TERMINATE };
        case .hangup: { HANGUP };
        case .suspend: { STOP_ASKED };
        case .resume: { CONTINUE };
    };
};

const set_of := fn(watched: signals.Set) -> SignalSet {
    let mut set: SignalSet = .{};
    for signal in meta.values(signals.Signal) {
        if watched.has(*signal) {
            set.words[0] |= 1 << (convert.exact(u64, number_of(*signal)) - 1);
        }
    }
    return set;
};

pub const watch := fn(_: *mut platform.Table, watched: signals.Set) -> Result(u64, platform.Failure) {
    let set := set_of(watched);
    // Blocked first, so none that arrives in between ends the program.
    let number := pthread_sigmask(BLOCK, &set, .none);
    if number != 0 {
        return .error(.{ operation = .signal_watch, code = number });
    }
    let descriptor := signal_descriptor(-1, &set, CLOSE_ON_EXECUTE | NOT_BLOCKING);
    if descriptor < 0 {
        let refused := code.last();
        pthread_sigmask(UNBLOCK, &set, .none);
        return .error(.{ operation = .signal_watch, code = refused });
    }
    return convert.exact(u64, descriptor);
};

pub const next := fn(_: *mut platform.Table, handle: u64, timeout: ?time.Duration) -> ?signals.Signal {
    let descriptor := convert.exact(s32, handle);
    let started := clock.monotonic();
    loop limit none {
        let mut record: Record = .{};
        if let .value(count) := file.read(descriptor, meta.bytes_mut(&mut record)) and count > 0 {
            return switch convert.exact(s32, record.number) {
                case INTERRUPT: { .some(.interrupt) };
                case TERMINATE: { .some(.terminate) };
                case HANGUP: { .some(.hangup) };
                case STOP_ASKED: { .some(.suspend) };
                case CONTINUE: { .some(.resume) };
                case _: { unreachable("the descriptor holds only the watched signals") };
            };
        }
        let milliseconds := switch timeout {
            case .none: { -1 };
            case .some(duration): {
                let left := duration.nanoseconds() - (clock.monotonic() - started);
                if left <= 0 {
                    return .none;
                }
                convert.saturate(s32, math.div_ceil(left, NANOSECONDS_PER_MILLISECOND))
            };
        };
        let mut entry: PollEntry = .{ descriptor };
        // Whatever it answers, the read and the clock decide.
        poll(&mut entry, 1, milliseconds);
    }
};

pub const unwatch := fn(_: *mut platform.Table, handle: u64, released: signals.Set) {
    file.close(convert.exact(s32, handle));
    let set := set_of(released);
    pthread_sigmask(UNBLOCK, &set, .none);
};

/// Leaves every signal a watch may take to the main thread, whose mask decides whether one ends the program. A thread
/// calls it as it starts, since the kernel hands a signal to any thread that lets it in.
pub const main_thread_keep := fn() {
    let set := set_of(.{ suspend = true, resume = true });
    pthread_sigmask(BLOCK, &set, .none);
};

pub const raise := fn(_: *mut platform.Table, signal: signals.Signal) -> Result(void, platform.Failure) {
    if kill(getpid(), number_of(signal)) != 0 {
        return .error(.{ operation = .signal_raise, code = code.last() });
    }
};

/// By the signal of Ctrl and Z itself, which the kernel ignores where no shell could continue the group.
pub const suspend := fn(_: *mut platform.Table) -> Result(void, platform.Failure) {
    let mut only := signals.NOTHING;
    only.suspend = true;
    let set := set_of(only);
    let mut before: SignalSet = .{};
    // To this thread and then to the group, and let in after both. So the program stops at the call that lets it in and
    // not somewhere behind it, and what is left of the two goes away as the program is continued.
    pthread_sigmask(BLOCK, &set, .some(&mut before));
    let number := pthread_kill(pthread_self(), STOP_ASKED);
    let is_sent := number == 0 and kill(OWN_GROUP, STOP_ASKED) == 0;
    let refused := if number == 0 { code.last() } else { number };
    pthread_sigmask(UNBLOCK, &set, .none);
    pthread_sigmask(REPLACE, &before, .none);
    if not is_sent {
        return .error(.{ operation = .signal_suspend, code = refused });
    }
};
