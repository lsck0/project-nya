//! Processes as Linux offers them: starting one, its pipes, its end, and what `/proc` says of any other. `std/process` is
//! the module over it.
scope process;

const arena := scope "std/arena";
const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const file := scope "std/os/linux/file";
const math := scope "std/math";
const meta := scope "std/meta";
const slice := scope "std/slice";
const storage := scope "std/memory";
const text := scope "std/text";
const time := scope "std/os/linux/time";

pub const SIGNAL_INTERRUPT: s32 = 2;
pub const SIGNAL_KILL: s32 = 9;
const SIGNAL_BROKEN_PIPE: s32 = 13;
pub const SIGNAL_TERMINATE: s32 = 15;
const SIGNAL_CHILD_ENDED: s32 = 17;

/// Bit 12 of a signal set, signal 13.
const SIGNAL_SET_BROKEN_PIPE: u64 = 0x1000;
const SIGNAL_DEFAULT: u64 = 0;
const SIGNAL_IGNORE: u64 = 1;

const CLOSE_ON_EXECUTE: s32 = 0o2000000;
/// `fcntl`'s copy of a descriptor that no child inherits.
const COPY_CLOSE_ON_EXECUTE: s32 = 1030;
/// The least number a channel moves to, out of the way of a program that counts its descriptors from 3.
const CHANNEL_FIRST: s64 = 100;

/// The descriptor a child finds its channel at.
pub const CHANNEL: s32 = 3;
const POLL_READABLE: u16 = 0x1;
const POLL_WRITABLE: u16 = 0x4;

const SPAWN_SET_GROUP: s16 = 2;
const SPAWN_SET_DEFAULT_SIGNALS: s16 = 4;
const SPAWN_SET_BLOCKED_SIGNALS: s16 = 8;

const WAIT_NOW: s32 = 1;
const WAIT_EXITED: s32 = 4;
const WAIT_KEEP: s32 = 0x1000000;
const WAIT_ONE_PROCESS: s32 = 1;

/// How long a timed wait that has no `pidfd_open` sleeps between its first two looks, since the wait calls take no
/// timeout. The step doubles up to `WAIT_STEP_NANOSECONDS_MAX`, so a long wait wakes up a few times a second and not a
/// thousand.
const WAIT_STEP_NANOSECONDS: u64 = 1000000;
const WAIT_STEP_NANOSECONDS_MAX: u64 = 50000000;
const NANOSECONDS_PER_MILLISECOND: u64 = 1000000;

/// `pidfd_open`, which every architecture numbers alike.
const CALL_PIDFD_OPEN: s64 = 434;

/// What a shell and nyangine add to a signal's number for the exit code of a process it ended.
const EXIT_CODE_SIGNAL: u32 = 128;

const USAGE_CHILDREN: s32 = -1;
const RESIDENT_MAX_RESET := "5";

const KIBIBYTE: u64 = 1024;

/// `/proc` counts processor time in ticks the kernel fixes at 100 a second for every program.
const NANOSECONDS_PER_TICK: u64 = 10000000;

/// The fields of a `stat` line between the name and the time spent outside the kernel.
const STAT_FIELDS_SKIPPED: u32 = 11;

/// The first room for the list of mappings, about 700 bytes each.
const MAPS_BYTES_FIRST: u64 = 262144;

/// Room for a `stat` line, 52 numbers and a short name, and for a `status` text of about 1.5 KiB.
const PROC_BYTES_MAX: u64 = 4096;

const TERMINATOR: u8 = 0;
const TAB: u8 = 9;
const NEWLINE: u8 = 10;
const SPACE: u8 = 32;
const PARENTHESIS_CLOSE: u8 = 41;
const SLASH: u8 = 47;
/// The longest leaf `proc_path` takes, `cmdline`, and room for it behind the root, ten digits and a slash.
const PROC_LEAF_BYTES_MAX: u64 = 7;
const PROC_PATH_BYTES_MAX: u64 = 24;

const DIGIT_FIRST: u8 = 48;
const DIGIT_LAST: u8 = 57;
const STATE_DEAD: u8 = 88;
const STATE_ZOMBIE: u8 = 90;

/// Larger than glibc's and musl's `posix_spawnattr_t` of 336 bytes and `posix_spawn_file_actions_t` of 80; bionic's are
/// a pointer each.
@c_layout
const SpawnState := struct {
    words: u64[64] = .{};
};

@c_layout
const SignalSet := struct {
    words: u64[16] = .{};
};

@c_layout
const PollEntry := struct {
    descriptor: s32 = -1;
    wanted: u16 = 0;
    ready: u16 = 0;
};

@c_layout
const ResourceUsage := struct {
    /// Seconds and microseconds.
    user_time: s64[2] = .{};
    system_time: s64[2] = .{};
    resident_kibibytes_max: s64 = 0;
    /// As many as musl has, which keeps more room than the kernel and glibc.
    others: s64[29] = .{};
};

@c_layout
const SignalInformation := struct {
    number: s32 = 0;
    others: s32[31] = .{};
};

@c_import(.{ library = "c", symbol = "pipe2" })
const c_pipe: fn(ends: *mut s32, flags: s32) -> s32;

@c_import(.{ library = "c" })
const fcntl: fn(descriptor: s32, command: s32, value: s64) -> s32;

@c_import(.{ library = "c" })
const unsetenv: fn(name: *u8) -> s32;

@c_import(.{ library = "c" })
const poll: fn(entries: *mut PollEntry, count: u64, timeout_milliseconds: s32) -> s32;

// C reads every argument of `syscall` as a whole `long`, so none is given as less.
@c_import(.{ library = "c", symbol = "syscall" })
const pidfd_open_call: fn(number: s64, process: s64, flags: s64) -> s64;

@c_import(.{ library = "c" })
const posix_spawn: fn(
    child: *mut s32,
    path: *u8,
    actions: *SpawnState,
    attributes: *SpawnState,
    arguments: *?*u8,
    variables: *?*u8,
) -> s32;

@c_import(.{ library = "c" })
const posix_spawnattr_init: fn(attributes: *mut SpawnState) -> s32;

@c_import(.{ library = "c" })
const posix_spawnattr_destroy: fn(attributes: *mut SpawnState) -> s32;

@c_import(.{ library = "c" })
const posix_spawnattr_setflags: fn(attributes: *mut SpawnState, flags: s16) -> s32;

@c_import(.{ library = "c" })
const posix_spawnattr_setpgroup: fn(attributes: *mut SpawnState, group: s32) -> s32;

@c_import(.{ library = "c" })
const posix_spawnattr_setsigdefault: fn(attributes: *mut SpawnState, signals: *SignalSet) -> s32;

@c_import(.{ library = "c" })
const posix_spawnattr_setsigmask: fn(attributes: *mut SpawnState, signals: *SignalSet) -> s32;

@c_import(.{ library = "c" })
const posix_spawn_file_actions_init: fn(actions: *mut SpawnState) -> s32;

@c_import(.{ library = "c" })
const posix_spawn_file_actions_destroy: fn(actions: *mut SpawnState) -> s32;

@c_import(.{ library = "c" })
const posix_spawn_file_actions_adddup2: fn(actions: *mut SpawnState, from: s32, to: s32) -> s32;

@c_import(.{ library = "c" })
const posix_spawn_file_actions_addchdir_np: fn(actions: *mut SpawnState, path: *u8) -> s32;

@c_import(.{ library = "c" })
const wait4: fn(id: s32, status: *mut s32, options: s32, usage: *mut ResourceUsage) -> s32;

@c_import(.{ library = "c" })
const getrusage: fn(whose: s32, usage: *mut ResourceUsage) -> s32;

@c_import(.{ library = "c" })
const waitid: fn(kind: s32, id: u32, information: *mut SignalInformation, options: s32) -> s32;

@c_import(.{ library = "c" })
const kill: fn(id: s32, number: s32) -> s32;

@c_import(.{ library = "c" })
const signal: fn(number: s32, handler: u64) -> u64;

@c_import(.{ library = "c", symbol = "exit" })
const c_exit: fn(code: s32) -> noreturn;

@c_import(.{ library = "c" })
const getpid: fn() -> s32;

@c_import(.{ library = "c" })
const get_nprocs: fn() -> s32;

pub const id := fn() -> u32 {
    return convert.exact(u32, getpid());
};

/// Runs what C registered to run at exit and flushes its streams.
pub const exit := fn(exit_code: u8) -> noreturn {
    c_exit(exit_code);
};

/// The processors running now, never fewer than one.
pub const processor_count := fn() -> u32 {
    return convert.checked(u32, math.max(get_nprocs(), 1)).or(1);
};

/// Makes a write to a closed pipe or socket an error of that write instead of the end of this process, and lets the
/// system keep how a child ended until it is asked, also when whoever started this process had turned that off. `std/start`
/// calls it before anything is written; `spawn` gives a child the first signal back.
pub const signals_prepare := fn() {
    // Both signals exist on every kernel and may be set, so there is nothing to refuse.
    _ = signal(SIGNAL_BROKEN_PIPE, SIGNAL_IGNORE);
    _ = signal(SIGNAL_CHILD_ENDED, SIGNAL_DEFAULT);
};

/// The end to read and the end to write, neither passed on to a child unless `spawn` is given it.
pub const pipe := fn() -> Result((s32, s32), code.Refused) {
    let mut ends: s32[2] = .{};
    code.done(c_pipe(&mut ends[0], CLOSE_ON_EXECUTE))!;
    return (ends[0], ends[1]);
};

/// Moves the channel this process was started with to a descriptor that nothing it starts inherits, and takes
/// `variable` out of what C reads and passes on.
pub const channel_take := fn(variable: *u8) -> Result(s32, code.Refused) {
    let moved := fcntl(CHANNEL, COPY_CLOSE_ON_EXECUTE, CHANNEL_FIRST);
    if moved < 0 {
        return .error(.refused(code.last()));
    }
    file.close(CHANNEL);
    code.done(unsetenv(variable))!;
    return moved;
};

pub const Ready := struct {
    can_write: b8 = false;
    can_read: b8[3] = .{};
};

/// Waits until `writer` takes bytes or one of `readers` has some or has ended, or `timeout_milliseconds` pass; -1 waits
/// without end. A signal ends the wait early, with nothing ready.
pub const pipes_wait := fn(writer: ?s32, readers: (?s32)[3], timeout_milliseconds: s32) -> Result(Ready, code.Refused) {
    // The system skips an entry whose descriptor is negative.
    let mut entries: PollEntry[4] = .{
        .{ descriptor = writer.or(-1), wanted = POLL_WRITABLE },
        .{ descriptor = readers[0].or(-1), wanted = POLL_READABLE },
        .{ descriptor = readers[1].or(-1), wanted = POLL_READABLE },
        .{ descriptor = readers[2].or(-1), wanted = POLL_READABLE },
    };
    if poll(&mut entries[0], entries.count, timeout_milliseconds) < 0 {
        let number := code.last();
        if number == code.INTERRUPTED {
            return .value(.{});
        }
        return .error(.refused(number));
    }
    // Any answer, a hang-up or an error among them, is one the next read or write reports.
    return .{
        can_write = entries[0].ready != 0,
        can_read = .{ entries[1].ready != 0, entries[2].ready != 0, entries[3].ready != 0 },
    };
};

/// How many pipes one `ends_wait` takes.
pub const ENDS_MAX: u64 = 256;

/// This side of a pipe to another process.
pub const PipeEnd := struct {
    descriptor: s32 = -1;
    is_writer: b8 = false;
};

/// Sleeps until one of `ends` has bytes, takes some or has lost its other side, or `timeout_milliseconds` pass. A
/// signal ends the sleep early.
pub const ends_wait := fn(ends: Slice(*PipeEnd), timeout_milliseconds: s32) -> Result(void, code.Refused)
requires ends.count <= ENDS_MAX
{
    // Only the first `ends.count` entries are written, and the rest of the room never is.
    let mut room := meta.unwritten(meta.storage(PollEntry, ENDS_MAX));
    let entries := meta.storage_start(&mut room);
    for index in 0 .. ends.count {
        let wanted := if ends[index].is_writer { POLL_WRITABLE } else { POLL_READABLE };
        *meta.element(entries, index) = .{ descriptor = ends[index].descriptor, wanted };
    }
    if poll(entries, ends.count, timeout_milliseconds) < 0 {
        let number := code.last();
        if number != code.INTERRUPTED {
            return .error(.refused(number));
        }
    }
};

pub const Start := struct {
    /// A path, never searched for. A relative one is read from `directory`.
    path: *u8;
    /// Both end with `.none`.
    arguments: *?*u8;
    variables: *?*u8;
    directory: ?*u8;
    /// What the child has as standard input, output and error; `.none` keeps this process's own. The last is its
    /// `CHANNEL`, and `.none` gives it no such descriptor.
    streams: (?s32)[4];
    /// A process group of its own, so its end can be asked of all it starts.
    is_group: b8;
};

/// The id of the started process. It fails also when the program at `path` cannot run.
pub const spawn := fn(start: Start) -> Result(u32, code.Refused) {
    let mut actions: SpawnState = .{};
    answered(posix_spawn_file_actions_init(&mut actions))!;
    defer posix_spawn_file_actions_destroy(&mut actions);
    for index in 0 .. start.streams.count {
        if let .some(stream) := start.streams[index] {
            answered(posix_spawn_file_actions_adddup2(&mut actions, stream, convert.exact(s32, index)))!;
        }
    }
    if let .some(directory) := start.directory {
        answered(posix_spawn_file_actions_addchdir_np(&mut actions, directory))!;
    }

    let mut attributes: SpawnState = .{};
    answered(posix_spawnattr_init(&mut attributes))!;
    defer posix_spawnattr_destroy(&mut attributes);
    // This process ignores the signal, and a child would inherit that, so `yes | head` would complain instead of ending.
    let mut signals: SignalSet = .{};
    signals.words[0] = SIGNAL_SET_BROKEN_PIPE;
    answered(posix_spawnattr_setsigdefault(&mut attributes, &signals))!;
    // The watch of `std/platform/signal` blocks the signals it reads, and a child that inherits that could not be ended
    // with Ctrl-C or asked to end.
    let blocked: SignalSet = .{};
    answered(posix_spawnattr_setsigmask(&mut attributes, &blocked))!;
    let mut flags := SPAWN_SET_DEFAULT_SIGNALS + SPAWN_SET_BLOCKED_SIGNALS;
    if start.is_group {
        answered(posix_spawnattr_setpgroup(&mut attributes, 0))!;
        flags += SPAWN_SET_GROUP;
    }
    answered(posix_spawnattr_setflags(&mut attributes, flags))!;

    let mut child: s32 = 0;
    answered(posix_spawn(&mut child, start.path, &actions, &attributes, start.arguments, start.variables))!;
    return convert.exact(u32, child);
};

/// The spawn calls answer the number itself and leave the thread's alone.
const answered := fn(number: s32) -> Result(void, code.Refused) {
    if number != 0 {
        return .error(.refused(number));
    }
};

/// A descriptor that is readable once child `child` has ended, whose end `poll` then waits for without a look at it every
/// millisecond. Closed with `file.close`. A kernel before 5.3 and a sandbox that refuses the call fail it.
pub const pidfd_open := fn(child: u32) -> Result(s32, code.Refused) {
    let opened := pidfd_open_call(CALL_PIDFD_OPEN, convert.exact(s64, child), 0);
    if opened < 0 {
        return .error(.refused(code.last()));
    }
    return convert.exact(s32, opened);
};

/// Whether child `child` has ended, waiting up to `timeout_nanoseconds`. It is still there to be reaped. The wait is a
/// `poll` of a descriptor of the child, which wakes the thread once, when the child ends; a kernel that has none gets
/// a look every `WAIT_STEP_NANOSECONDS`, growing.
pub const has_ended := fn(child: u32, timeout_nanoseconds: u64) -> Result(b8, code.Refused) {
    let started := time.monotonic();
    if child_looked(child)! {
        return true;
    }
    if timeout_nanoseconds == 0 {
        return false;
    }
    let .value(descriptor) := pidfd_open(child) else {
        // A kernel before 5.3, or a sandbox that refuses the call.
        return has_ended_polled(child, timeout_nanoseconds, started);
    };
    defer file.close(descriptor);
    return has_ended_awaited(child, descriptor, timeout_nanoseconds, started);
};

/// One look, without waiting: whether the child has ended. A signal that cut the look short counts as no.
const child_looked := fn(child: u32) -> Result(b8, code.Refused) {
    let mut information: SignalInformation = .{};
    if waitid(WAIT_ONE_PROCESS, child, &mut information, WAIT_EXITED | WAIT_KEEP | WAIT_NOW) != 0 {
        let number := code.last();
        if number != code.INTERRUPTED {
            return .error(.refused(number));
        }
    }
    return information.number != 0;
};

const has_ended_awaited := fn(
    child: u32,
    descriptor: s32,
    timeout_nanoseconds: u64,
    started: s64,
) -> Result(b8, code.Refused) {
    loop limit none {
        let waited := convert.exact(u64, time.monotonic() - started);
        if waited >= timeout_nanoseconds {
            return child_looked(child);
        }
        // Rounded up, so that the wait is never over before the time is.
        let remaining := timeout_nanoseconds - waited;
        let milliseconds := (remaining + NANOSECONDS_PER_MILLISECOND - 1) / NANOSECONDS_PER_MILLISECOND;
        let mut entry: PollEntry = .{ descriptor, wanted = POLL_READABLE };
        if poll(&mut entry, 1, convert.saturate(s32, milliseconds)) < 0 {
            let number := code.last();
            if number != code.INTERRUPTED {
                return .error(.refused(number));
            }
            continue;
        }
        if child_looked(child)! {
            return true;
        }
    }
};

const has_ended_polled := fn(child: u32, timeout_nanoseconds: u64, started: s64) -> Result(b8, code.Refused) {
    let mut step := WAIT_STEP_NANOSECONDS;
    loop limit none {
        let waited := convert.exact(u64, time.monotonic() - started);
        if waited >= timeout_nanoseconds {
            return false;
        }
        time.sleep(math.min(step, timeout_nanoseconds - waited));
        if child_looked(child)! {
            return true;
        }
        step = math.min(step * 2, WAIT_STEP_NANOSECONDS_MAX);
    }
};

pub const End := struct {
    exit_code: u8;
    /// Of it and the children it waited for, in the kernel and outside it.
    processor_nanoseconds: u64;
    /// The most memory it or a child it waited for held at once.
    resident_bytes_max: u64;
};

/// Waits for the end of child `child` and forgets it, so its id may name another process from here on.
pub const reap := fn(child: u32) -> Result(End, code.Refused) {
    let mut answer: s32 = 0;
    let mut cost: ResourceUsage = .{};
    while wait4(convert.exact(s32, child), &mut answer, 0, &mut cost) < 0 limit none {
        let number := code.last();
        if number != code.INTERRUPTED {
            return .error(.refused(number));
        }
    }
    let bits := math.bits(answer);
    let ending := bits & 0x7F;
    let exit_code := if ending != 0 { EXIT_CODE_SIGNAL + ending } else { (bits >> 8) & 0xFF };
    return .{
        exit_code = convert.truncate(u8, exit_code),
        processor_nanoseconds = time_nanoseconds(cost.user_time) + time_nanoseconds(cost.system_time),
        resident_bytes_max = convert.exact(u64, cost.resident_kibibytes_max) * KIBIBYTE,
    };
};

const time_nanoseconds := fn(parts: s64[2]) -> u64 {
    return convert.exact(u64, parts[0] * 1000000000 + parts[1] * 1000);
};

/// The most memory any child waited for until now held at once.
pub const children_resident_bytes_max := fn() -> Result(u64, code.Refused) {
    let mut cost: ResourceUsage = .{};
    code.done(getrusage(USAGE_CHILDREN, &mut cost))!;
    return convert.exact(u64, cost.resident_kibibytes_max) * KIBIBYTE;
};

/// Lowers `resident_bytes_max` of this process to what it holds now, so a measurement that starts here has its own.
pub const resident_max_reset := fn() -> Result(void, code.Refused) {
    let opened := file.open("/proc/self/clear_refs", file.WRITE, 0)!;
    defer file.close(opened);
    _ = file.write(opened, RESIDENT_MAX_RESET.bytes())!;
};

/// `is_group` reaches all the processes of the group `child` was started as.
pub const signal_send := fn(child: u32, is_group: b8, number: s32) -> Result(void, code.Refused) {
    let target := convert.exact(s32, child);
    return code.done(kill(if is_group { -target } else { target }, number));
};

pub const Usage := struct {
    /// Of all threads together, in the kernel and outside it, so two busy processors count twice.
    processor_nanoseconds: u64;
    resident_bytes: u64;
    /// The most `resident_bytes` has been.
    resident_bytes_max: u64;
    /// Address space, backed by memory or not.
    virtual_bytes: u64;
    swapped_bytes: u64;
    thread_count: u32;
};

/// Room for one file of `/proc` that is not filled before it is read into.
const ProcRoom := meta.storage(u8, PROC_BYTES_MAX);

const proc_room_whole := fn(room: *mut ProcRoom) -> Slice(*mut u8) {
    return .{ meta.storage_start(room), count = PROC_BYTES_MAX };
};

/// What process `process` has used until now. A process that ended and waits to be reaped counts as gone.
pub const usage := fn(process: u32) -> Result(Usage, code.Refused) {
    let mut stat_room := meta.unwritten(ProcRoom);
    let mut status_room := meta.unwritten(ProcRoom);
    let stat := proc_room_whole(&mut stat_room);
    let status := proc_room_whole(&mut status_room);
    let stat_count := proc_read(process, "stat", stat)!;
    let status_count := proc_read(process, "status", status)!;
    return usage_parse(stat[..stat_count], status[..status_count]);
};

/// The name `process` was started under without its directory, or the kernel's own for a thread of the kernel. The
/// length of what it wrote; the bytes need not be UTF-8.
pub const name := fn(process: u32, into: *mut u8[file.PATH_BYTES_MAX]) -> Result(u64, code.Refused) {
    let mut count := proc_read(process, "cmdline", into[..])!;
    if count == 0 {
        count = proc_read(process, "comm", into[..])!;
        while count > 0 and into[count - 1] == NEWLINE limit iterations into.count {
            count -= 1;
        }
    }
    let first := text.find(into[..count], slice.of_one(&TERMINATOR)).or(count);
    let mut start: u64 = 0;
    for index in 0 .. first {
        if into[index] == SLASH {
            start = index + 1;
        }
    }
    for index in start .. first {
        into[index - start] = into[index];
    }
    return first - start;
};

/// `/proc/<process>/<leaf>`, written into `room` and not into an arena: `usage` is asked while the lock of
/// `context.live` is held, and an arena that grows would come back there.
const proc_path := fn(process: u32, leaf: String, room: *mut u8[PROC_PATH_BYTES_MAX]) -> String
requires leaf.count <= PROC_LEAF_BYTES_MAX
{
    let root := "/proc/";
    storage.copy(room[..root.count], root.bytes());
    let mut end := root.count;
    let mut place: u32 = 1;
    while process / place >= 10 limit iterations 10 {
        place *= 10;
    }
    while place > 0 limit iterations 10 {
        room[end] = DIGIT_FIRST + convert.exact(u8, process / place % 10);
        end += 1;
        place /= 10;
    }
    room[end] = SLASH;
    end += 1;
    storage.copy(room[end .. end + leaf.count], leaf.bytes());
    let .value(path) := text.from_utf8(room[..end + leaf.count]) else {
        unreachable;
    };
    return path;
};

/// The whole of one file of `/proc/<process>`, cut to `into`, and `NO_PROCESS` when the process is gone.
const proc_read := fn(process: u32, leaf: String, into: Slice(*mut u8)) -> Result(u64, code.Refused) {
    let mut room: u8[PROC_PATH_BYTES_MAX] = .{};
    let opened := switch file.open(proc_path(process, leaf, &mut room), file.READ, 0) {
        case .value(descriptor): { descriptor };
        case .error(.refused(number)): {
            return .error(.refused(if number == code.NO_ENTRY { code.NO_PROCESS } else { number }));
        };
    };
    defer file.close(opened);
    return descriptor_read(opened, into);
};

/// Fills `into` from where `opened` stands, less at its end.
pub const descriptor_read := fn(opened: s32, into: Slice(*mut u8)) -> Result(u64, code.Refused) {
    let mut filled: u64 = 0;
    // `/proc` gives a page at a time at most, so one read is not always the whole.
    while filled < into.count limit none {
        switch file.read(opened, into[filled..]) {
            case .value(count): {
                if count == 0 {
                    break;
                }
                filled += count;
            };
            case .error(.refused(number)): {
                if number != code.INTERRUPTED {
                    return .error(.refused(number));
                }
            };
        }
    }
    return filled;
};

/// The whole of `/proc/self/smaps`, each mapping of this process with its numbers, in `memory`. The text grows in the
/// scratch arena of `memory`, so `memory` takes the bytes read and nothing else.
pub const maps_read := fn(memory: *mut arena.Arena) -> Result(Slice(*u8), code.Refused) {
    let opened := file.open("/proc/self/smaps", file.READ, 0)!;
    defer file.close(opened);
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let mut capacity := MAPS_BYTES_FIRST;
    let mut bytes := maps_room(scratch, capacity)!;
    let mut count: u64 = 0;
    loop limit none {
        count += descriptor_read(opened, bytes[count..])!;
        if count < capacity {
            let .value(kept) := memory.copy(bytes[..count]) else {
                return .error(.refused(code.NO_MEMORY));
            };
            return kept;
        }
        capacity *= 2;
        let .value(larger) := scratch.grow(bytes, count, capacity) else {
            return .error(.refused(code.NO_MEMORY));
        };
        bytes = larger;
    }
};

const maps_room := fn(memory: *mut arena.Arena, count: u64) -> Result(Slice(*mut u8), code.Refused) {
    let .value(room) := memory.push_uninitialized(u8, count) else {
        return .error(.refused(code.NO_MEMORY));
    };
    return room;
};

/// Usage from the texts of a process's `stat` and `status`, whatever machine they were read on.
pub const usage_parse := fn(stat: Slice(*u8), status: Slice(*u8)) -> Result(Usage, code.Refused) {
    // The name stands in parentheses and may hold both spaces and parentheses, so the fields start after the last one.
    let mut position: u64 = 0;
    for index in 0 .. stat.count {
        if stat[index] == PARENTHESIS_CLOSE {
            position = index + 1;
        }
    }
    position = spaces_skip(stat, position);
    if position == 0 or position >= stat.count {
        return .error(.refused(code.INVALID));
    }
    if stat[position] == STATE_ZOMBIE or stat[position] == STATE_DEAD {
        return .error(.refused(code.NO_PROCESS));
    }
    for _ in 0 .. STAT_FIELDS_SKIPPED {
        while position < stat.count and stat[position] != SPACE limit iterations stat.count {
            position += 1;
        }
        position = spaces_skip(stat, position);
    }
    let .some((user, after_user)) := number_read(stat, position) else {
        return .error(.refused(code.INVALID));
    };
    let .some((system, _)) := number_read(stat, after_user) else {
        return .error(.refused(code.INVALID));
    };

    // A thread of the kernel has none of these lines, and no memory of its own either.
    return .{
        processor_nanoseconds = math.multiply_saturate(math.add_saturate(user, system), NANOSECONDS_PER_TICK),
        resident_bytes = field_bytes(status, "VmRSS:"),
        resident_bytes_max = field_bytes(status, "VmHWM:"),
        virtual_bytes = field_bytes(status, "VmSize:"),
        swapped_bytes = field_bytes(status, "VmSwap:"),
        thread_count = convert.saturate(u32, field_number(status, "Threads:").or(1)),
    };
};

/// A line's kibibytes as bytes, 0 where there is no such line.
const field_bytes := fn(lines: Slice(*u8), key: String) -> u64 {
    return math.multiply_saturate(field_number(lines, key).or(0), KIBIBYTE);
};

/// The position after `key` where a line of `lines` starts with it.
pub const field_find := fn(lines: Slice(*u8), key: String) -> ?u64 {
    let mut start: u64 = 0;
    while start < lines.count limit iterations lines.count {
        if text.starts_with(lines[start..], key.bytes()) {
            return .some(start + key.count);
        }
        let .some(length) := text.find(lines[start..], "\n".bytes()) else {
            return .none;
        };
        start += length + 1;
    }
    return .none;
};

pub const field_number := fn(lines: Slice(*u8), key: String) -> ?u64 {
    let position := field_find(lines, key)?;
    let (value, _) := number_read(lines, position)?;
    return .some(value);
};

const is_space := fn(byte: u8) -> b8 {
    return byte == SPACE or byte == TAB;
};

const is_digit := fn(byte: u8) -> b8 {
    return byte >= DIGIT_FIRST and byte <= DIGIT_LAST;
};

pub const spaces_skip := fn(bytes: Slice(*u8), from: u64) -> u64 {
    let mut position := from;
    while position < bytes.count and is_space(bytes[position]) limit iterations bytes.count {
        position += 1;
    }
    return position;
};

/// The number after the spaces at `from` and the position after it. The text may come from another machine, so one that
/// no `u64` holds is the largest there is, and what is counted from it has to saturate too.
pub const number_read := fn(bytes: Slice(*u8), from: u64) -> ?(u64, u64) {
    let start := spaces_skip(bytes, from);
    let mut position := start;
    let mut value: u64 = 0;
    while position < bytes.count and is_digit(bytes[position]) limit iterations bytes.count {
        value = math.add_saturate(math.multiply_saturate(value, 10), u64.(bytes[position] - DIGIT_FIRST));
        position += 1;
    }
    if position == start {
        return .none;
    }
    return .some((value, position));
};
