//! A watcher over io_uring, through its two raw calls. Readiness only: one poll per socket that fires once and is armed
//! again at the next wait, so a socket read only in part is reported again, as epoll does. A watch that comes while a
//! thread waits ends that wait, and the next one arms it. What the kernel shares is its own layout, here because the
//! headers of older systems predate the timed wait of 5.11.
scope socket_ring;

const atomic := scope "std/atomic";
const build := scope "std/build";
const convert := scope "std/convert";
const linux := scope "std/os/socket_linux";
const math := scope "std/math";
const meta := scope "std/meta";
const net := scope "std/net";
const thread := scope "std/thread";
const time := scope "std/time";

@c_layout
const SubmissionOffsets := struct {
    head: u32 = 0;
    end: u32 = 0;
    mask: u32 = 0;
    count: u32 = 0;
    flags: u32 = 0;
    dropped: u32 = 0;
    array: u32 = 0;
    reserved: u32 = 0;
    user_address: u64 = 0;
};

@c_layout
const CompletionOffsets := struct {
    head: u32 = 0;
    end: u32 = 0;
    mask: u32 = 0;
    count: u32 = 0;
    overflow: u32 = 0;
    entries: u32 = 0;
    flags: u32 = 0;
    reserved: u32 = 0;
    user_address: u64 = 0;
};

@c_layout
const Parameters := struct {
    submission_count: u32 = 0;
    completion_count: u32 = 0;
    flags: u32 = 0;
    thread_processor: u32 = 0;
    thread_idle: u32 = 0;
    features: u32 = 0;
    workers: u32 = 0;
    reserved: u32[3] = .{};
    submissions: SubmissionOffsets = .{};
    completions: CompletionOffsets = .{};
};

@c_layout
const Submission := struct {
    operation: u8 = 0;
    flags: u8 = 0;
    priority: u16 = 0;
    descriptor: s32 = -1;
    offset: u64 = 0;
    address: u64 = 0;
    count: u32 = 0;
    poll_events: u32 = 0;
    user_data: u64 = 0;
    unused: u64[3] = .{};
};

@c_layout
const Timespec := struct {
    seconds: s64;
    nanoseconds: s64;
};

@c_layout
const WaitArgument := struct {
    signal_mask: u64 = 0;
    signal_mask_bytes: u32 = 0;
    minimum_wait: u32 = 0;
    timeout: ?*Timespec = .none;
};

/// One descriptor's place in the watcher. A generation of 0 is a descriptor it does not hold.
const Entry := struct {
    key: u64;
    generation: u32;
    wanted: u16;
    is_armed: b8;
    is_queued: b8;
};

@c_import(.{ library = "c", symbol = "syscall" })
const ring_setup: fn(number: s64, submission_count: u32, parameters: *mut Parameters) -> s64;

@c_import(.{ library = "c", symbol = "syscall" })
const ring_enter: fn(
    number: s64,
    ring: s32,
    submitted: u32,
    completions_least: u32,
    flags: u32,
    argument: ?*WaitArgument,
    argument_bytes: u64,
) -> s64;

@c_import(.{ library = "c", symbol = "close" })
const descriptor_close: fn(descriptor: s32) -> s32;

@c_import(.{ library = "c", symbol = "mmap" })
const words_map: fn(at: ?*u8, bytes: u64, access: s32, flags: s32, descriptor: s32, offset: s64) -> *mut Word;

@c_import(.{ library = "c", symbol = "mmap" })
const submissions_map: fn(
    at: ?*u8,
    bytes: u64,
    access: s32,
    flags: s32,
    descriptor: s32,
    offset: s64,
) -> *mut Submission;

@c_import(.{ library = "c", symbol = "mmap" })
const entries_map: fn(at: ?*u8, bytes: u64, access: s32, flags: s32, descriptor: s32, offset: s64) -> *mut Entry;

@c_import(.{ library = "c", symbol = "mmap" })
const queue_map: fn(at: ?*u8, bytes: u64, access: s32, flags: s32, descriptor: s32, offset: s64) -> *mut u32;

@c_import(.{ library = "c", symbol = "mmap" })
const cancels_map: fn(at: ?*u8, bytes: u64, access: s32, flags: s32, descriptor: s32, offset: s64) -> *mut u64;

@c_import(.{ library = "c", symbol = "munmap" })
const words_unmap: fn(start: *mut Word, bytes: u64) -> s32;

@c_import(.{ library = "c", symbol = "munmap" })
const submissions_unmap: fn(start: *mut Submission, bytes: u64) -> s32;

@c_import(.{ library = "c", symbol = "munmap" })
const entries_unmap: fn(start: *mut Entry, bytes: u64) -> s32;

@c_import(.{ library = "c", symbol = "munmap" })
const queue_unmap: fn(start: *mut u32, bytes: u64) -> s32;

@c_import(.{ library = "c", symbol = "munmap" })
const cancels_unmap: fn(start: *mut u64, bytes: u64) -> s32;

/// The memory both rings share with the kernel is read and written as words, a completion being four of them.
const Word := atomic.Atomic(u32);

const CALL_SETUP: s64 = 425;
const CALL_ENTER: s64 = 426;

const SETUP_COMPLETION_COUNT: u32 = 8;
const SETUP_CLAMP: u32 = 16;
/// One mapping for both rings, no completion ever lost, and a wait that takes a timeout.
const FEATURES: u32 = 1 | 2 | 256;
const ENTER_WAIT: u32 = 1;
const ENTER_ARGUMENT: u32 = 8;
/// The bit of the submission ring's flags that says completions wait in the kernel's own list. Only a call that asks
/// for completions moves them on.
const FLAG_OVERFLOWED: u32 = 2;
const OPERATION_NONE: u8 = 0;
const OPERATION_POLL_ADD: u8 = 6;
const OPERATION_POLL_REMOVE: u8 = 7;
const SUBMISSIONS_OFFSET: s64 = 0x1000_0000;

const ACCESS_READ_WRITE: s32 = 3;
/// Shared, and not backed at once: the kernel has the pages of a ring from the setup call on, and a ring of a watcher for
/// a few sockets is a few pages.
const MAP_RING: s32 = 0x0001;
/// Private, of no file, and backed only where it is touched.
const MAP_TABLE: s32 = 0x4022;

/// The least and the most submissions written between two waits before some are handed over early. A ring holds the
/// least power of two that holds the sockets it was asked for, 256 KiB at most.
const SUBMISSION_COUNT_MIN: u32 = 64;
const SUBMISSION_COUNT_MAX: u32 = 4096;
/// The least and the most completions the kernel holds for one wait, which is room for two for each socket: 1 MiB at
/// most. Past it they wait in a list of its own.
const COMPLETION_COUNT_MIN: u32 = 128;
const COMPLETION_COUNT_MAX: u32 = 65536;
/// The descriptors a table holds where nothing bounds them, 80 MiB of address space.
const DESCRIPTORS_UNBOUNDED: u64 = 1 << 22;

/// The hang up of the peer's sending half, which `poll` reports only when asked.
const PEER_CLOSED: u32 = 0x2000;

/// A submission's user data is its descriptor below and its generation above, and this bit marks a removal or a wake,
/// whose own completion means nothing. A completion of a generation its descriptor no longer has is a poll replaced or
/// removed after it fired, and is dropped.
const REMOVAL: u32 = 1 << 31;

/// What a cancelled poll completes with, -125 as a word.
const CANCELED: u32 = 0xFFFF_FF83;
const TIMED_OUT: s32 = 62;
const BUSY: s32 = 16;

/// What the lock of a `Ring` guards.
const State := struct {
    descriptor: s32;
    capacity: u32;
    count: u32 = 0;
    generation: u32 = 0;
    /// A thread sleeps in the kernel, and whether it was woken and is not back yet. One at most: a wake ends one wait.
    is_waiting: b8 = false;
    is_woken: b8 = false;

    words: *mut Word;
    words_bytes: u64;
    submissions: *mut Submission;
    submission_count: u32;
    submissions_bytes: u64;
    submission_offsets: SubmissionOffsets;
    completion_offsets: CompletionOffsets;
    /// One past the last submission written, the shared tail's next value.
    submission_tail: u32;

    /// By descriptor, `descriptor_count` long, and the descriptors the next wait arms, each once.
    entries: *mut Entry;
    queue: *mut u32;
    queue_count: u64 = 0;
    /// The user data of polls to cancel that the kernel refused to take, at most one for each descriptor: none is armed
    /// again before they are gone.
    cancels: *mut u64;
    cancel_count: u64 = 0;
    descriptor_count: u64;
};

/// The wait blocks outside the lock, so another thread watches and unwatches meanwhile.
pub const Ring := struct {
    descriptor: s32;
    state: thread.Mutex(State);
};

const is_unmapped := fn(start: *$T) -> b8 {
    return meta.address(start) == u64.maximum;
};

/// The least power of two from `least` that is `wanted` or more, and at most `most`, a power of two itself.
const ring_size := fn(wanted: u64, least: u32, most: u32) -> u32 {
    let mut size := u64.(least);
    while size < wanted and size < u64.(most) limit iterations 32 {
        size *= 2;
    }
    return convert.exact(u32, math.min(size, u64.(most)));
};

pub const OpenError := union {
    /// An old kernel, or a container or a setting that forbids it.
    unsupported;
    /// A limit reached, on locked memory or descriptors, with the system's code.
    exhausted: s32;
};

/// An app's filter on Android kills the process that asks, so there nothing is asked.
pub const open := fn(capacity: u32, descriptors_most: ?u64) -> Result(Ring, OpenError) {
    // The kernel's sizes, known when this compiles.
    assert meta.size_of(Parameters) == 120;
    assert meta.size_of(Submission) == 64;
    assert meta.size_of(WaitArgument) == 24;

    if build.target.os == .android {
        return .error(.unsupported);
    }

    let mut parameters: Parameters = .{
        completion_count = ring_size(2 * u64.(capacity), COMPLETION_COUNT_MIN, COMPLETION_COUNT_MAX),
        flags = SETUP_COMPLETION_COUNT | SETUP_CLAMP,
    };
    let submission_count := ring_size(u64.(capacity), SUBMISSION_COUNT_MIN, SUBMISSION_COUNT_MAX);
    let opened := ring_setup(CALL_SETUP, submission_count, &mut parameters);
    if opened < 0 {
        let code := linux.last_code();
        let is_exhausted := switch code {
            case linux.OUT_OF_MEMORY, linux.TRY_AGAIN, linux.FILES_OF_SYSTEM, linux.FILES_OF_PROCESS: { true };
            case _: { false };
        };
        return .error(if is_exhausted { .exhausted(code) } else { .unsupported });
    }
    let descriptor := convert.exact(s32, opened);
    defer(.error) descriptor_close(descriptor);
    if (parameters.features & FEATURES) != FEATURES {
        return .error(.unsupported);
    }

    let submission_offsets := parameters.submissions;
    let completion_offsets := parameters.completions;
    let words_bytes := math.max(
        u64.(submission_offsets.array) + u64.(parameters.submission_count) * 4,
        u64.(completion_offsets.entries) + u64.(parameters.completion_count) * 16,
    );
    let words := words_map(.none, words_bytes, ACCESS_READ_WRITE, MAP_RING, descriptor, 0);
    if is_unmapped(words) {
        return .error(.exhausted(linux.last_code()));
    }
    defer(.error) words_unmap(words, words_bytes);

    let submissions_bytes := parameters.submission_count * meta.size_of(Submission);
    let submissions :=
        submissions_map(.none, submissions_bytes, ACCESS_READ_WRITE, MAP_RING, descriptor, SUBMISSIONS_OFFSET);
    if is_unmapped(submissions) {
        return .error(.exhausted(linux.last_code()));
    }
    defer(.error) submissions_unmap(submissions, submissions_bytes);

    let descriptor_count := math.min(descriptors_most.or(DESCRIPTORS_UNBOUNDED), DESCRIPTORS_UNBOUNDED);
    let entries_bytes := descriptor_count * meta.size_of(Entry);
    let entries := entries_map(.none, entries_bytes, ACCESS_READ_WRITE, MAP_TABLE, -1, 0);
    if is_unmapped(entries) {
        return .error(.exhausted(linux.last_code()));
    }
    defer(.error) entries_unmap(entries, entries_bytes);

    let queue := queue_map(.none, descriptor_count * 4, ACCESS_READ_WRITE, MAP_TABLE, -1, 0);
    if is_unmapped(queue) {
        return .error(.exhausted(linux.last_code()));
    }
    defer(.error) queue_unmap(queue, descriptor_count * 4);

    let cancels := cancels_map(.none, descriptor_count * 8, ACCESS_READ_WRITE, MAP_TABLE, -1, 0);
    if is_unmapped(cancels) {
        return .error(.exhausted(linux.last_code()));
    }
    defer(.error) cancels_unmap(cancels, descriptor_count * 8);

    // Slot i of the shared array always names submission i, so submitting is the entry and a new tail.
    for index in 0 .. parameters.submission_count {
        word_at(words, submission_offsets.array + index * 4).store(index, .relaxed);
    }

    let created := thread.Mutex.create(
        State,
        .{
            descriptor,
            capacity,
            words,
            words_bytes,
            submissions,
            submission_count = parameters.submission_count,
            submissions_bytes,
            submission_offsets,
            completion_offsets,
            submission_tail = word_at(words, submission_offsets.end).load(.relaxed),
            entries,
            queue,
            cancels,
            descriptor_count,
        },
    );
    return .{ descriptor, state = created.value().or_error(.exhausted(linux.OUT_OF_MEMORY))! };
};

#resource.Release
pub const Ring.close := fn(ring: *Ring) {
    ring.state.locked(
        fn(state) {
            // Closing the ring cancels every poll in it and lets go of their sockets.
            submissions_unmap(state.submissions, state.submissions_bytes);
            words_unmap(state.words, state.words_bytes);
            descriptor_close(state.descriptor);
            entries_unmap(state.entries, state.descriptor_count * meta.size_of(Entry));
            queue_unmap(state.queue, state.descriptor_count * 4);
            cancels_unmap(state.cancels, state.descriptor_count * 8);
        },
    );
    ring.state.destroy();
};

pub const Ring.watch := fn(ring: *Ring, descriptor: u64, key: u64, interest: u32) -> Result(void, net.Error) {
    let peer_closed := if (interest & linux.READABLE) != 0 { PEER_CLOSED } else { 0 };
    let wanted := convert.exact(u16, interest | peer_closed);
    let mut result: Result(void, net.Error) = .value(.{});
    ring.state.locked(
        fn[mut result, descriptor, key, wanted](state) {
            result = state.watch(descriptor, key, wanted);
        },
    );
    return result;
};

pub const Ring.watched_count := fn(ring: *Ring) -> u64 {
    let mut count: u64 = 0;
    ring.state.locked(fn[mut count](state) { count = state.count; });
    return count;
};

pub const Ring.unwatch := fn(ring: *Ring, descriptor: u64) {
    ring.state.locked(fn[descriptor](state) { state.unwatch(descriptor); });
};

pub const Ring.wait := fn(ring: *Ring, events: Slice(*mut net.Event), timeout: ?time.Duration) -> Result(u64, s32) {
    let nanoseconds := timeout.map(fn(duration) math.max(duration.nanoseconds(), 0));
    let is_poll := nanoseconds == .some(0);
    let mut is_over: b8 = false;
    let mut count: u64 = 0;
    let mut unsubmitted: u32 = 0;
    ring.state.locked(
        fn[mut is_over, mut count, mut unsubmitted, events, is_poll](state) {
            // One thread at a time waits.
            assert not state.is_waiting;
            // What the kernel refused is not waited for, so the wait ends early and the next one tries again.
            is_over = not state.arm() or is_poll or state.has_completion();
            // Nothing to wait for, so the polls go in here rather than with the wait.
            if is_over {
                state.submit();
                count = state.reap(events);
            } else {
                state.is_waiting = true;
            }
            unsubmitted = state.unsubmitted();
        },
    );
    if is_over {
        return count;
    }

    let longest: Timespec = .{
        seconds = math.div_truncate(nanoseconds.or(0), 1_000_000_000),
        nanoseconds = math.rem_truncate(nanoseconds.or(0), 1_000_000_000),
    };
    let argument: WaitArgument = .{ timeout = if nanoseconds is .some(_) { .some(&longest) } else { .none } };
    // One call submits and waits. Another thread may hand over some of these first, and the kernel takes what is left.
    let entered := ring_enter(
        CALL_ENTER,
        ring.descriptor,
        unsubmitted,
        1,
        ENTER_WAIT | ENTER_ARGUMENT,
        .some(&argument),
        meta.size_of(WaitArgument),
    );
    let code := if entered < 0 { linux.last_code() } else { 0 };

    ring.state.locked(
        fn[mut count, events](state) {
            state.is_waiting = false;
            state.is_woken = false;
            count = state.reap(events);
        },
    );
    // The timeout, a signal and a full completion ring all end the wait with what has arrived.
    let is_ended := switch code {
        case 0, TIMED_OUT, linux.INTERRUPTED, BUSY, linux.TRY_AGAIN: { true };
        case _: { false };
    };
    if count == 0 and not is_ended {
        return .error(code);
    }
    return count;
};

/// The shared word `offset` bytes into the rings.
const word_at := fn(words: *mut Word, offset: u32) -> *mut Word {
    return meta.element(words, offset / 4);
};

const State.word := fn(state: *State, offset: u32) -> *mut Word {
    return word_at(state.words, offset);
};

const State.unsubmitted := fn(state: *State) -> u32 {
    return state.submission_tail -% state.word(state.submission_offsets.head).load(.acquire);
};

/// Whether completions wait in the kernel's own list, the ring being full.
const State.is_overflowed := fn(state: *State) -> b8 {
    return (state.word(state.submission_offsets.flags).load(.relaxed) & FLAG_OVERFLOWED) != 0;
};

const State.has_completion := fn(state: *State) -> b8 {
    let head := state.word(state.completion_offsets.head).load(.relaxed);
    return head != state.word(state.completion_offsets.end).load(.acquire) or state.is_overflowed();
};

/// Hands the kernel the written submissions, without waiting. It may refuse some while it is short of memory, and those
/// go with the next submit or wait.
const State.submit := fn(state: *mut State) {
    if state.is_overflowed() {
        ring_enter(CALL_ENTER, state.descriptor, 0, 0, ENTER_WAIT, .none, 0);
    }
    let mut left := state.unsubmitted();
    while left != 0 limit none {
        ring_enter(CALL_ENTER, state.descriptor, left, 0, 0, .none, 0);
        let now := state.unsubmitted();
        if now >= left {
            return;
        }
        left = now;
    }
};

/// Writes one submission for the next submit, `false` when the ring is full and the kernel takes nothing out of it.
const State.push := fn(state: *mut State, submission: Submission) -> b8 {
    if state.unsubmitted() >= state.submission_count {
        state.submit();
    }
    if state.unsubmitted() >= state.submission_count {
        return false;
    }

    *meta.element(state.submissions, state.submission_tail % state.submission_count) = submission;
    state.submission_tail = state.submission_tail +% 1;
    state.word(state.submission_offsets.end).store(state.submission_tail, .release);
    return true;
};

const user_data := fn(descriptor: u64, generation: u32) -> u64 {
    return (u64.(generation) << 32) | descriptor;
};

const State.cancel := fn(state: *mut State, descriptor: u64, generation: u32) {
    let target := user_data(descriptor, generation);
    if state.cancel_count == 0 and state.push_cancel(target) {
        return;
    }
    assert state.cancel_count < state.descriptor_count;
    *meta.element(state.cancels, state.cancel_count) = target;
    state.cancel_count += 1;
};

const State.push_cancel := fn(state: *mut State, target: u64) -> b8 {
    return state.push(.{ operation = OPERATION_POLL_REMOVE, address = target, user_data = user_data(0, REMOVAL) });
};

const State.enqueue := fn(state: *mut State, descriptor: u64) {
    let entry := meta.element(state.entries, descriptor);
    if entry.is_queued {
        return;
    }
    // Each descriptor once, so the queue never outgrows the table.
    assert state.queue_count < state.descriptor_count;
    entry.is_queued = true;
    *meta.element(state.queue, state.queue_count) = convert.exact(u32, descriptor);
    state.queue_count += 1;
};

/// Cancels what is still to cancel and arms every queued descriptor that is watched and not armed. `false` when the
/// kernel refused some of it, which stays queued.
const State.arm := fn(state: *mut State) -> b8 {
    while state.cancel_count > 0 {
        if not state.push_cancel(*meta.element(state.cancels, state.cancel_count - 1)) {
            return false;
        }
        state.cancel_count -= 1;
    }

    let mut taken_count: u64 = 0;
    for index in 0 .. state.queue_count {
        let descriptor: u32 = *meta.element(state.queue, index);
        let entry := meta.element(state.entries, descriptor);
        if entry.generation != 0 and not entry.is_armed {
            let is_written := state.push(
                .{
                    operation = OPERATION_POLL_ADD,
                    descriptor = convert.exact(s32, descriptor),
                    poll_events = entry.wanted,
                    user_data = user_data(descriptor, entry.generation),
                },
            );
            if not is_written {
                break;
            }
            entry.is_armed = true;
        }
        entry.is_queued = false;
        taken_count += 1;
    }

    for index in taken_count .. state.queue_count {
        *meta.element(state.queue, index - taken_count) = *meta.element(state.queue, index);
    }
    state.queue_count -= taken_count;
    return state.queue_count == 0;
};

/// Reads as many completions as `events` holds. The rest stay for the next wait.
const State.reap := fn(state: *mut State, events: Slice(*mut net.Event)) -> u64 {
    let offsets := state.completion_offsets;
    let mask := state.word(offsets.mask).load(.relaxed);
    let end := state.word(offsets.end).load(.acquire);
    let mut head := state.word(offsets.head).load(.relaxed);
    let mut count: u64 = 0;

    while head != end and count < events.count limit iterations COMPLETION_COUNT_MAX {
        let first := offsets.entries + (head & mask) * 16;
        head = head +% 1;
        let descriptor := state.word(first).load(.relaxed);
        let generation := state.word(first + 4).load(.relaxed);
        if (generation & REMOVAL) != 0 or descriptor >= state.descriptor_count {
            continue;
        }
        let entry := meta.element(state.entries, descriptor);
        if entry.generation != generation {
            continue;
        }

        // It fired once, so the next wait arms it again, and it fires at once if the socket is still ready.
        entry.is_armed = false;
        state.enqueue(descriptor);

        // A result is the bits found, or an error's code below zero.
        let result := state.word(first + 8).load(.relaxed);
        if result == CANCELED {
            continue;
        }
        let found := if (result & REMOVAL) != 0 { linux.CLOSED } else { result };
        events[count] = .{ key = entry.key, ready = linux.ready_of(found) };
        count += 1;
    }

    state.word(offsets.head).store(head, .release);
    return count;
};

/// Ends a wait that began before something was queued, `false` when the kernel had no memory for that.
const State.wake := fn(state: *mut State) -> b8 {
    if not state.is_waiting or state.is_woken {
        return true;
    }
    // A submission that does nothing completes at once. Arming the poll from here would do too, but its completion runs
    // on the thread that armed it, which would see its own sleeps interrupted.
    if not state.push(.{ operation = OPERATION_NONE, user_data = user_data(0, REMOVAL) }) {
        return false;
    }
    state.submit();
    state.is_woken = state.unsubmitted() == 0;
    return state.is_woken;
};

const State.watch := fn(state: *mut State, descriptor: u64, key: u64, wanted: u16) -> Result(void, net.Error) {
    if descriptor >= state.descriptor_count {
        return .error(.full);
    }
    let entry := meta.element(state.entries, descriptor);
    let is_new := entry.generation == 0;
    if is_new and state.count >= state.capacity {
        return .error(.full);
    }
    let is_same := not is_new and entry.wanted == wanted;
    // Before anything changes, so a refused wake leaves the set as it was. The sleeping thread needs the lock to go on
    // and so sees what is written below. An entry not armed yet needs its wake even when it already asks for the same.
    if not (is_same and entry.is_armed) and not state.wake() {
        return .error(.out_of_memory);
    }
    if is_same {
        entry.key = key;
        return .value(.{});
    }
    if is_new {
        state.count += 1;
    } else if entry.is_armed {
        // Its completion, if it already fired, no longer matches.
        state.cancel(descriptor, entry.generation);
    }

    // 31 bits, and never 0.
    state.generation = if state.generation == REMOVAL - 1 { 1 } else { state.generation + 1 };
    entry.key = key;
    entry.generation = state.generation;
    entry.wanted = wanted;
    entry.is_armed = false;
    state.enqueue(descriptor);
};

const State.unwatch := fn(state: *mut State, descriptor: u64) {
    if descriptor >= state.descriptor_count {
        return;
    }
    let entry := meta.element(state.entries, descriptor);
    if entry.generation == 0 {
        return;
    }
    // Handed over now: an armed poll holds the socket open, and a close after this would send no end of stream before
    // the next wait.
    if entry.is_armed {
        state.cancel(descriptor, entry.generation);
        state.submit();
    }
    entry.generation = 0;
    entry.is_armed = false;
    state.count -= 1;
};
