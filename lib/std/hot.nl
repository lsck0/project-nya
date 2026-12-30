//! New code in a running program, R-018, R-019: `nya watch` hands each changed function to the program's `Agent`, and the
//! agent swaps it in once every thread it knows stands at a safe point, between two frames or two jobs, never in the
//! middle of one.
//!
//! ```nya
//! while app.is_running() limit none {
//!     frame();
//!     hot.safe_point();
//! }
//! ```
//!
//! What survives a swap is everything: a patch changes entries of the call table and of the data table, and no memory of
//! the program. Code a frame still runs stays mapped until that frame returns. A changed shader or embedded file is a
//! changed constant, R-097: whoever made something from one compares `hot.revision()` and makes it again.
//!
//! The agent knows the threads that called `thread_begin`: the main one and the workers of `std/job`. A swap does not wait
//! for one of a plain `thread.start` or `thread.group`, which may then call a function's old code and its new one in one
//! run. While such a thread lives, a revision that changes a signature is not swapped in, and `main` runs again.
//!
//! In a debug or dev build a safe point also checks the invariants, R-135. In every other mode it does nothing.
//!
//! `context.live` lists the agent with what it runs and what waits, `Agent.threads` says who has not reached a safe
//! point and since when, and `Agent.events` keeps the last changes.
//!
//! Not here yet: the socket, mapping and relocating code, which are LLVM's executor until P10, and the rerun of `main`
//! with its context carried over, R-029, which the agent asks for and `std/start` has to do.
scope hot;

const atomic := scope "std/atomic";
const build := scope "std/build";
const convert := scope "std/convert";
const crash := scope "std/crash";
const invariants := scope "std/test/invariant";
const io := scope "std/io";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const secret := scope "std/crypto/secret";
const slice := scope "std/slice";
const thread := scope "std/thread";
const time := scope "std/time";
const error := scope "std/error";

/// How many threads run code of the program at once.
pub const THREADS_MAX: u64 = 256;
/// How many functions and constants may wait for one swap.
pub const PATCHES_MAX: u64 = 4096;
const PLACES: u64 = PATCHES_MAX * 2;
/// How many functions with a changed signature may wait for one swap.
pub const CALLERS_MAX: u64 = 1024;
pub const EVENTS_MAX: u64 = 64;

/// The frames kept of a thread at its safe point. One that stands deeper may run anything.
const FRAMES_MAX: u64 = 128;

/// How long a thread stays at its safe point for the others while a patch waits, an eighth of a frame at 60 a second.
/// Without it two loops that never idle would never stand still together.
const STAY_NANOSECONDS: u64 = 2000000;

/// How many safe points of a worker pass between two reads of the clock for `ThreadState.since`, while no patch waits.
const POINTS_PER_CLOCK: u64 = 64;

/// After this a patch that waits is reported as held, with the threads that hold it, R-352.
const HELD_NANOSECONDS: u64 = 1000000000;

/// The bytes of the token `nya watch` writes beside the socket.
pub const TOKEN_BYTES: u64 = 32;

/// Whether this build can be patched at all.
pub const IS_PATCHED: b8 = build.mode == .debug or build.mode == .dev;

/// A program's place in the context: the agent, `.none` in one that nobody patches, and the calling thread's part.
#context.Field.{ name = "hot" }
pub const Current := struct {
    agent: ?*mut Agent = .none;
    member: ?*mut Member = .none;
};

// What a patch is.

/// The two tables a patch writes: every call goes through the first, every constant that can change through the second.
pub const Table := enum u8 {
    calls;
    data;
};

/// One changed function or constant.
pub const Patch := struct {
    table: Table = .calls;
    /// Its place in the table.
    slot: u32;
    /// Of the new code or bytes, already mapped.
    address: u64;
    /// The stable symbol, R-025, and where it is declared.
    symbol: String;
    file: String;
    line: u32;
};

/// The code of a function that calls one whose signature changes, as it was before.
pub const Caller := struct {
    start: u64;
    end: u64;
    symbol: String;
};

/// What one save changed. Its texts stand for the session, as all data of a revision does.
pub const Revision := struct {
    /// From 1, and each above the last.
    number: u32;
    patches: Slice(*Patch);
    /// No thread may stand in one of these when the revision comes in, R-018.
    callers: Slice(*Caller) = .{};
};

pub const OfferError := union {
    /// More waits than one swap takes: `PATCHES_MAX` or `CALLERS_MAX`. `main` has to run again.
    too_many;
    /// A slot outside its table.
    no_such_slot: Patch;
    /// Its number is not above the last one's.
    out_of_order: u32;
    /// An earlier revision could not come in, so this one would run beside code it was not made with. `main` has to run
    /// again, and then `rerun_done`.
    wants_rerun;
};

/// Writes every patch into the table, each with a release store, so whoever calls through it sees the code behind it.
/// All of one revision go in at once because no thread runs meanwhile.
pub const slots_swap := fn(table: Slice(*mut atomic.Atomic(u64)), kind: Table, patches: Slice(*Patch)) {
    for patch in patches {
        if patch.table == kind {
            table[patch.slot].store(patch.address, .release);
        }
    }
};

/// Whether a connection may speak to the agent, R-353: it presented the token, compared in a time that tells nothing of
/// where the two differ. The caller closes a refused one and logs `socket_refused` with the count of bytes, never them.
pub const token_check := fn(presented: Slice(*u8), expected: Slice(*u8)) -> b8 {
    return expected.count == TOKEN_BYTES and secret.equal(.{ bytes = presented }, .{ bytes = expected });
};

// Who takes part.

const FREE: u32 = 0;
const RUNNING: u32 = 1;
/// At a safe point or idle, so its code may change under it.
const STILL: u32 = 2;

/// One thread that runs the program's code.
@synchronizes
pub const Member := struct {
    mode: atomic.Atomic(u32) = .{};
    /// `context.thread.index`, the main thread's 0.
    index: u32 = 0;
    name: String = "";
    /// When it last came to a safe point, and how often it has.
    reached: atomic.Atomic(u64) = .{};
    points: atomic.Atomic(u64) = .{};
    /// How it stands in `context.live`.
    object: live.Object = .{};
    /// Where it stands while it is `STILL`.
    frames: u64[FRAMES_MAX] = .{};
    frames_count: u64 = 0;
};

const AGENT_RUNNING: u64 = 0;
const AGENT_SOURCE: u64 = 1;
const AGENT_WAITING: u64 = 2;
const AGENT_SWAPS: u64 = 3;
const AGENT_WAITED: u64 = 4;
const AGENT_WAITED_LONGEST: u64 = 5;
const AGENT_THREADS: u64 = 6;

const IS_CURRENT: u64 = 0;
const IS_PENDING: u64 = 1;
const IS_HELD: u64 = 2;
const WANTS_RERUN: u64 = 3;

const AGENT: live.Kind = .{
    name = "hot reload",
    numbers = .{
        .{ name = "running revision" },
        .{ name = "source revision" },
        .{ name = "patches waiting" },
        .{ name = "swaps" },
        .{ name = "waited", unit = .nanoseconds },
        .{ name = "waited longest", unit = .nanoseconds },
        .{ name = "threads" },
    },
    states = .{ "current", "a patch waits", "a patch is held", "main has to run again" },
};

/// What `nya watch` tells its user, R-018.
pub const EventKind := enum u8 {
    pending;
    applied;
    /// It waited a second. `Agent.threads` names who holds it.
    held;
    /// `main` has to run again: a thread stands in the old code of a caller or in more frames than are kept, one the
    /// agent does not know runs, or the revision does not fit.
    rerun;
};

pub const Event := struct {
    kind: EventKind = .pending;
    revision: u32 = 0;
    patches: u64 = 0;
    /// What an applied or held one waited.
    waited: time.Duration = .{};
    /// Of a `rerun`: whose old code still runs, empty where a stack was too deep to tell.
    caller: String = "";
    /// Of a `rerun` and a `held`: the first such thread's index.
    thread: u32 = 0;
    /// What ran and what the source had when it happened, and the most any patch had waited.
    running: u32 = 0;
    source: u32 = 0;
    waited_longest: time.Duration = .{};
};

/// The program's side of `nya watch`. It stays where it is while a thread of the program runs.
@synchronizes
pub const Agent := struct {
    calls: Slice(*mut atomic.Atomic(u64));
    data: Slice(*mut atomic.Atomic(u64));
    members: Member[THREADS_MAX] = .{};
    /// 1 while somebody holds the others where they stand.
    stopping: atomic.Atomic(u32) = .{};
    /// The newest revision that waits, 0 for none.
    pending: atomic.Atomic(u32) = .{};
    /// Moves whenever a thread comes to a safe point while a patch waits.
    arrived: atomic.Atomic(u32) = .{};
    running: atomic.Atomic(u32) = .{};
    /// Guards everything below, which member is whose, and the order in which `context.live` hears of events.
    guard: thread.SpinLock = .{};
    source: u32 = 0;
    /// Set once a revision was lost, until `rerun_done`.
    wants_rerun: b8 = false;
    patches: list.Fixed(Patch, PATCHES_MAX) = .{};
    /// The thread that brings the revisions. It runs `offer` and what that calls, so whoever makes a revision that changes
    /// a signature in there runs `main` again instead.
    link: live.Object = .{};
    /// By table and slot: where the patch stands in `patches`, from 1.
    places: u16[PLACES] = .{};
    callers: list.Fixed(Caller, CALLERS_MAX) = .{};
    pending_since: u64 = 0;
    is_held_told: b8 = false;
    waited_longest: u64 = 0;
    /// The last ones, the next at `events_count % EVENTS_MAX`.
    events_kept: Event[EVENTS_MAX] = .{};
    events_count: u64 = 0;
    object: live.Object = .{};
};

const now := fn() -> u64 {
    return convert.exact(u64, context.clock.elapsed().nanoseconds());
};

/// Sets up an agent over the program's two tables in place, with nobody in it. It is too large to return by value.
pub const Agent.open := fn(
    agent: *mut Agent,
    calls: Slice(*mut atomic.Atomic(u64)),
    data: Slice(*mut atomic.Atomic(u64)),
    site: meta.Location = meta.caller(),
) {
    let object := context.live.open(&AGENT, "", site);
    *agent = .{ calls, data, object };
};

/// No thread may be in it any more.
#resource.Release
pub const Agent.destroy := fn(agent: *mut Agent, site: meta.Location = meta.caller()) {
    for member in &agent.members {
        meta.check(member.mode.load(.acquire) == FREE, .memory, "the hot reload agent goes while a thread is in it");
    }
    context.live.close(agent.object, site);
};

/// Counts the calling thread among those a swap waits for, until `thread_end`. Whoever starts threads that run the
/// program's code calls it on each: `std/job` does for its workers.
pub const thread_begin := fn(agent: *mut Agent) {
    if not IS_PATCHED {
        return;
    }
    context.hot = .{ agent = .some(agent) };
    let object := thread.object();
    agent.guard.acquire();
    for member in &mut agent.members {
        if member.mode.load(.relaxed) == FREE {
            member.index = context.thread.index;
            member.name = context.thread.name;
            member.object = object;
            // Still first, so that it runs only once `leave` has seen that nobody is swapping.
            member.halt();
            context.hot.member = .some(member);
            break;
        }
    }
    agent.guard.release();
    let .some(member) := context.hot.member else {
        meta.trap(.assert, f"more than {THREADS_MAX} threads run code that is patched");
    };
    member.reached.store(now(), .relaxed);
    context.live.add(agent.object, AGENT_THREADS);
    agent.leave(member);
};

pub const thread_end := fn() {
    let .some(agent) := context.hot.agent else {
        return;
    };
    let .some(member) := context.hot.member else {
        return;
    };
    context.live.subtract(agent.object, AGENT_THREADS);
    agent.rest(member);
    member.mode.store(FREE, .sequential);
    context.hot = .{};
};

// The safe point.

/// Between two frames: checks the invariants and lets a waiting patch in. The main loop calls it.
@trace(false)
pub const safe_point := fn() {
    if IS_PATCHED {
        invariants.quiet_point();
        worker_point();
    }
};

/// Between two jobs, for a thread that is not the main one: a waiting patch comes in, and no invariant is checked, since
/// other threads are in the middle of what it would look at. Without a patch it is one load.
@trace(false)
pub const worker_point := fn() {
    if IS_PATCHED and let .some(agent) := context.hot.agent and let .some(member) := context.hot.member {
        let is_pending := agent.pending.load(.acquire) != 0;
        if live.IS_MEASURING {
            // Only this thread writes `points`, so no read-modify-write. The clock is read once in `POINTS_PER_CLOCK`
            // points, and at every one while a patch waits, which is when `since` is looked at.
            let points := member.points.load(.relaxed);
            member.points.store(points + 1, .relaxed);
            if is_pending or points % POINTS_PER_CLOCK == 0 {
                member.reached.store(now(), .relaxed);
            }
        }
        if is_pending {
            agent.stand(member);
        }
    }
};

/// Runs `body`, which is one wait of `context.threads` and nothing else, as an idle worker does. A patch may come in
/// meanwhile, so whatever else belongs to the wait, a clock or a line for a report, stands around this call.
pub const still := fn($body: fn()) {
    if IS_PATCHED and let .some(agent) := context.hot.agent and let .some(member) := context.hot.member {
        agent.rest(member);
        body();
        agent.leave(member);
        member.reached.store(now(), .relaxed);
    } else {
        body();
    }
};

/// The revision that runs, 0 for the code the program started with.
pub const revision := fn() -> u32 {
    return if let .some(agent) := context.hot.agent { agent.running.load(.relaxed) } else { 0 };
};

const Member.halt := fn(member: *mut Member) {
    member.frames_count = thread.stack_read(member.frames[..]);
    member.halt_kept();
};

/// Stands still where `halt` last read the frames, for a thread whose stack below the call is the same as then.
const Member.halt_kept := fn(member: *mut Member) {
    member.mode.store(STILL, .sequential);
};

const Agent.arrive := fn(agent: *Agent) {
    agent.arrived.add(1, .sequential);
    context.threads.wake(&agent.arrived, u32.maximum);
};

/// Stands still for as long as the caller likes, with nothing left to tell.
const Agent.rest := fn(agent: *mut Agent, member: *mut Member) {
    // The stack is read once: each turn of the loop stands at the same place, `leave` and `tell` having returned.
    member.frames_count = thread.stack_read(member.frames[..]);
    loop limit none {
        member.halt_kept();
        // It may be the last one a patch waits for. It looks behind its own store, and `offer` at the modes behind its
        // own, so one of the two sees the other.
        if agent.pending.load(.sequential) == 0 {
            return;
        }
        agent.arrive();
        let .some(event) := agent.apply().told else {
            return;
        };
        // The logger is code of the program, so it runs first and then looks again.
        agent.leave(member);
        agent.tell(event);
    }
};

/// Stands at the safe point for a short while, in which the others may come to theirs.
@trace("hot.safe_point")
const Agent.stand := fn(agent: *mut Agent, member: *mut Member) {
    member.halt();
    agent.arrive();
    let since := now();
    let mut told: ?Event = .none;
    loop limit none {
        let seen := agent.arrived.load(.sequential);
        let applied := agent.apply();
        told = applied.told;
        if applied.is_done or told is .some(_) {
            break;
        }
        let waited := math.subtract_saturate(now(), since);
        if waited >= STAY_NANOSECONDS {
            break;
        }
        context.threads.wait(&agent.arrived, seen, .some(STAY_NANOSECONDS - waited));
    }
    agent.leave(member);
    // Only now, since the logger is code of the program and takes locks.
    if let .some(event) := told {
        agent.tell(event);
    }
};

/// Runs on, but not while somebody swaps: the store and the look here, and the store and the look of `apply`, are in one
/// order for all threads, so either this one sees the stop or the other sees it run.
const Agent.leave := fn(agent: *Agent, member: *Member) {
    loop limit none {
        member.mode.store(RUNNING, .sequential);
        if agent.stopping.load(.sequential) == 0 {
            return;
        }
        member.mode.store(STILL, .sequential);
        context.threads.wait(&agent.stopping, 1, .none);
    }
};

/// What became of one attempt: whether nothing waits any more, and what is to be told once the caller runs again.
const Applied := struct {
    is_done: b8 = false;
    told: ?Event = .none;
};

/// Swaps what waits, if every thread the agent knows stands still. The caller stands still itself, and has moved
/// `arrived` since. When another one is at it, that one looks again behind its attempt, so nobody's arrival is lost
/// although this one goes on.
const Agent.apply := fn(agent: *mut Agent) -> Applied {
    loop limit none {
        if agent.stopping.compare_exchange(0, 1, .sequential) is .error(_) {
            return .{};
        }
        let seen := agent.arrived.load(.sequential);
        let applied := agent.attempt();
        agent.stopping.store(0, .sequential);
        context.threads.wake(&agent.stopping, u32.maximum);
        if applied.is_done or applied.told is .some(_) or agent.arrived.load(.sequential) == seen {
            return applied;
        }
    }
};

const Agent.attempt := fn(agent: *mut Agent) -> Applied {
    agent.guard.acquire();
    defer agent.guard.release();
    let number := agent.pending.load(.sequential);
    if number == 0 {
        return .{ is_done = true };
    }
    let waited := math.subtract_saturate(now(), agent.pending_since);
    let duration := time.nanoseconds(convert.exact(s64, waited));
    let .some(runs) := agent.first_running() else {
        return .{ is_done = true, told = .some(agent.event_add(agent.swap(number, duration))) };
    };
    if waited < HELD_NANOSECONDS or agent.is_held_told {
        return .{};
    }
    agent.is_held_told = true;
    let event: Event = .{
        kind = .held,
        revision = number,
        patches = agent.patches.count,
        waited = duration,
        thread = runs.index,
    };
    return .{ told = .some(agent.event_add(event)) };
};

const Agent.first_running := fn(agent: *Agent) -> ?*Member {
    for member in &agent.members {
        if member.mode.load(.sequential) == RUNNING {
            return .some(member);
        }
    }
    return .none;
};

/// While nobody runs. What comes in or cannot is over either way: a revision that needs a rerun waits for no thread, and
/// none comes in after it.
const Agent.swap := fn(agent: *mut Agent, number: u32, waited: time.Duration) -> Event {
    let mut event: Event = .{ kind = .applied, revision = number, patches = agent.patches.count, waited };
    if let .some((caller, index)) := agent.caller_find() {
        event.kind = .rerun;
        agent.wants_rerun = true;
        event.caller = caller;
        event.thread = index;
    } else {
        slots_swap(agent.calls, .calls, agent.patches[..]);
        slots_swap(agent.data, .data, agent.patches[..]);
        agent.running.store(number, .release);
    }
    agent.waiting_clear();
    agent.waited_longest = math.max(agent.waited_longest, convert.exact(u64, waited.nanoseconds()));
    return event;
};

/// Under the guard.
const Agent.waiting_clear := fn(agent: *mut Agent) {
    agent.places_clear();
    agent.patches.clear();
    agent.callers.clear();
    agent.pending.store(0, .sequential);
};

/// Empties the places of the patches kept, newest first so that each is still found through the ones before it. The table
/// of 16 KiB is not written over.
const Agent.places_clear := fn(agent: *mut Agent) {
    let mut position := agent.patches.count;
    while position > 0 limit iterations PATCHES_MAX {
        position -= 1;
        agent.places[agent.place_of(&agent.patches[position])] = 0;
    }
};

/// The first function whose old code a thread would return into and whose callee's signature changes, with the thread.
const Agent.caller_find := fn(agent: *Agent) -> ?(String, u32) {
    if agent.callers.count == 0 {
        return .none;
    }
    if let .some(index) := agent.stranger_find(context.live) {
        return .some(("", index));
    }
    for member in &agent.members {
        if member.mode.load(.sequential) == FREE {
            continue;
        }
        if member.frames_count == FRAMES_MAX {
            return .some(("", member.index));
        }
        for frame in member.frames[..member.frames_count] {
            if let .some(caller) := agent.caller_containing(*frame) {
                return .some((caller.symbol, member.index));
            }
        }
    }
    return .none;
};

/// The caller whose old code the return address `frame` lies in. `callers` is sorted by `start` and the code of two
/// functions does not overlap, so the ends are sorted too and one binary search finds the only one that can hold it.
const Agent.caller_containing := fn(agent: *Agent, frame: u64) -> ?*Caller {
    let callers := agent.callers[..];
    let position := slice.partition_point(callers, fn[frame](caller) caller.end < frame);
    if position == callers.count {
        return .none;
    }
    let caller := &callers[position];
    return if frame > caller.start { .some(caller) } else { .none };
};

/// A thread but the link's that lives and never called `thread_begin`, so it may stand in anything. One that
/// `std/thread` did not start and that never waited, as one of a C library, is not listed and not found.
const Agent.stranger_find := fn(agent: *Agent, registry: *live.Registry) -> ?u32 {
    let found := registry.find(
        .{ kind = .some("thread") },
        fn[agent](object, state_name) agent.is_stranger(object, state_name),
    );
    return if let .some(object) := found { .some(object.index) } else { .none };
};

/// Whether a listed thread is neither the link, nor finished, nor a member. It runs under the registry's lock.
const Agent.is_stranger := fn(agent: *Agent, object: live.Object, state_name: String) -> b8 {
    if object == agent.link or state_name == "finished" {
        return false;
    }
    for member in &agent.members {
        if member.mode.load(.sequential) != FREE and member.object == object {
            return false;
        }
    }
    return true;
};

// The other side.

/// Takes a revision in, to be swapped at the next safe point. What already waits is joined with it: of two patches of one
/// slot the newer one stays, and a function only the older revision changed comes in too.
///
/// The calling thread is in no swap's way, though it runs this file, `std/log` and `std/live`: a revision that changes a
/// signature there is not offered, `main` runs again with it.
///
/// Once a revision was lost, `.too_many`, `.no_such_slot` or a `rerun`, every later one is refused with `.wants_rerun`
/// until `rerun_done`.
pub const Agent.offer := fn(agent: *mut Agent, offered: Revision) -> Result(void, OfferError) {
    let link := thread.object();
    agent.guard.acquire();
    agent.link = link;
    let refusal := agent.join(offered);
    let mut event: Event = .{ revision = offered.number, patches = agent.patches.count };
    if refusal is .none {
        agent.source = offered.number;
        if agent.pending.load(.relaxed) == 0 {
            agent.pending_since = now();
            agent.is_held_told = false;
        }
        // Told to `context.live` before a thread can swap it in, whose word then comes after this one.
        event = agent.event_add(event);
        agent.pending.store(offered.number, .sequential);
    } else if refusal is .some(.too_many) or refusal is .some(.no_such_slot(_)) {
        // What waits already would run beside what is lost.
        agent.source = offered.number;
        agent.wants_rerun = true;
        agent.waiting_clear();
        event.kind = .rerun;
        event = agent.event_add(event);
    }
    agent.guard.release();
    if let .some(why) := refusal {
        log.warn("a revision cannot come in", .{ revision = offered.number, why });
        if event.kind == .rerun {
            agent.tell(event);
        }
        return .error(why);
    }
    agent.tell(event);
    agent.arrive();
    // Every thread may be idle, and then nobody else would come by.
    if let .some(told) := agent.apply().told {
        agent.tell(told);
    }
};

/// `main` runs again, with all code as revision `number` has it. Later ones are taken from here on.
pub const Agent.rerun_done := fn(agent: *mut Agent, number: u32) {
    agent.guard.acquire();
    agent.wants_rerun = false;
    agent.source = number;
    agent.running.store(number, .release);
    agent.waiting_clear();
    let event := agent.event_add(.{ kind = .applied, revision = number });
    agent.guard.release();
    agent.tell(event);
};

/// Either all of the revision or nothing.
const Agent.join := fn(agent: *mut Agent, offered: Revision) -> ?OfferError {
    if agent.wants_rerun {
        return .some(.wants_rerun);
    }
    if offered.number <= agent.source {
        return .some(.out_of_order(offered.number));
    }
    for patch in offered.patches {
        let table := if patch.table == .calls { agent.calls } else { agent.data };
        if patch.slot >= table.count {
            return .some(.no_such_slot(*patch));
        }
    }
    let mut added: u64 = 0;
    for patch in offered.patches {
        added += if agent.patch_find(patch) is .none { 1 } else { 0 };
    }
    if agent.patches.count + added > PATCHES_MAX or agent.callers.count + offered.callers.count > CALLERS_MAX {
        return .some(.too_many);
    }
    for patch in offered.patches {
        if let .some(place) := agent.patch_find(patch) {
            agent.patches[place] = *patch;
        } else {
            _ = agent.patches.push(*patch);
            agent.places[agent.place_of(patch)] = convert.exact(u16, agent.patches.count);
        }
    }
    for caller in offered.callers {
        _ = agent.callers.push(*caller);
    }
    slice.sort_by(agent.callers[..], fn(left, right) left.start < right.start);
    return .none;
};

/// Where `places` has the patch's slot, or the free place it would take. Half of them stay free, so the search ends.
const Agent.place_of := fn(agent: *Agent, wanted: *Patch) -> u64 {
    let mut place := (u64.(wanted.slot) * 2 + u64.(meta.enum_value(wanted.table))) % PLACES;
    while agent.places[place] != 0 limit iterations PLACES {
        let patch := &agent.patches[agent.places[place] - 1];
        if patch.slot == wanted.slot and patch.table == wanted.table {
            break;
        }
        place = (place + 1) % PLACES;
    }
    return place;
};

const Agent.patch_find := fn(agent: *Agent, wanted: *Patch) -> ?u64 {
    let found := agent.places[agent.place_of(wanted)];
    return if found == 0 { .none } else { .some(u64.(found) - 1) };
};

/// Tells of a patch that has waited a second, which nobody else does while every thread is busy. The link calls it about
/// ten times a second. No patch depends on it to come in.
pub const Agent.look := fn(agent: *mut Agent) {
    if agent.pending.load(.sequential) != 0 and let .some(event) := agent.apply().told {
        agent.tell(event);
    }
};

/// Under the guard: keeps the event, shows it in `context.live`, and gives it back with what was true when it happened.
const Agent.event_add := fn(agent: *mut Agent, happened: Event) -> Event {
    let mut event := happened;
    event.running = agent.running.load(.relaxed);
    event.source = agent.source;
    event.waited_longest = time.nanoseconds(convert.exact(s64, agent.waited_longest));
    agent.events_kept[agent.events_count % EVENTS_MAX] = event;
    agent.events_count += 1;

    let object := agent.object;
    context.live.set(object, AGENT_RUNNING, event.running);
    context.live.set(object, AGENT_SOURCE, event.source);
    context.live.set(
        object,
        AGENT_WAITING,
        if event.kind == .pending or event.kind == .held { event.patches } else { 0 },
    );
    context.live.set(object, AGENT_WAITED_LONGEST, agent.waited_longest);
    if event.kind == .applied {
        context.live.add(object, AGENT_SWAPS);
        context.live.add(object, AGENT_WAITED, convert.exact(u64, event.waited.nanoseconds()));
    }
    context.live.state_set(
        object,
        switch event.kind {
            case .pending: { IS_PENDING };
            case .applied: { IS_CURRENT };
            case .held: { IS_HELD };
            case .rerun: { WANTS_RERUN };
        },
    );
    if event.kind == .rerun {
        context.live.failed(object, "main has to run again");
    }
    return event;
};

/// The names the specification gives the lines, R-352. Only while the caller runs: the logger may wait for a lock.
const Agent.tell := fn(agent: *Agent, event: Event) {
    let (number, running) := (event.revision, event.running);
    switch event.kind {
        case .pending: { log.debug("hot.pending", .{ revision = number, running, patches = event.patches }); };
        case .applied: {
            log.info("hot.applied", .{ revision = number, patches = event.patches, waited = event.waited });
            log.histogram("hot.waited_ns", convert.exact(u64, event.waited.nanoseconds()));
        };
        case .held: {
            log.warn("hot.held", .{ revision = number, running, waited = event.waited, thread = event.thread });
            for state in agent.threads() {
                if not state.is_still {
                    log.warn(
                        "a thread holds a patch",
                        .{ thread = state.name, index = state.index, since = state.since },
                    );
                }
            }
        };
        case .rerun: { log.warn(
            "hot.rerun",
            .{ revision = number, running, caller = event.caller, thread = event.thread },
        ); };
    }
    crash.note("revision", f"running {running}, source {event.source}");
};

// What a developer sees.

/// One thread of the program, as a swap sees it.
pub const ThreadState := struct {
    index: u32;
    name: String;
    /// At a safe point or idle.
    is_still: b8;
    /// How long ago it came to a safe point, and how often it has, 0 in a build that does not measure.
    since: time.Duration;
    points: u64;
};

pub const Threads := struct {
    agent: *Agent;
    place: u64 = 0;
};
pub const Threads.Item := ThreadState;

/// Every thread a patch waits for: `for state in agent.threads() { }`.
pub const Agent.threads := fn(agent: *Agent) -> Threads {
    return .{ agent };
};

pub const Threads.next := fn(threads: *mut Threads) -> ?ThreadState {
    let agent := threads.agent;
    // Under the guard a member does not become another thread's.
    agent.guard.acquire();
    defer agent.guard.release();
    while threads.place < THREADS_MAX limit iterations THREADS_MAX {
        let member := &agent.members[threads.place];
        threads.place += 1;
        let mode := member.mode.load(.acquire);
        if mode != FREE {
            let ago := math.subtract_saturate(now(), member.reached.load(.relaxed));
            return .some(
                .{
                    index = member.index,
                    name = member.name,
                    is_still = mode == STILL,
                    since = time.nanoseconds(convert.exact(s64, ago)),
                    points = member.points.load(.relaxed),
                },
            );
        }
    }
    return .none;
};

/// Copies the last events into `out`, the oldest first, and returns the part it filled.
pub const Agent.events := fn(agent: *Agent, out: Slice(*mut Event)) -> Slice(*mut Event) {
    agent.guard.acquire();
    defer agent.guard.release();
    let count := math.min(math.min(agent.events_count, EVENTS_MAX), out.count);
    for index in 0 .. count {
        out[index] = agent.events_kept[(agent.events_count - count + index) % EVENTS_MAX];
    }
    return out[..count];
};

/// What runs, what waits, for whom, and what came before, as text.
pub const Agent.write := fn(agent: *Agent, out: *mut io.Writer) -> Result(void, error.Error) {
    let waiting := agent.pending.load(.relaxed);
    out.write(f"hot reload: running {agent.running.load(.relaxed)}, waiting {waiting}\n")!;
    for state in agent.threads() {
        let stands := if state.is_still { "stands still" } else { "runs" };
        out.write(f"  thread {state.name}, index {state.index}, {stands}, last safe point {state.since} ago\n")!;
    }
    let mut kept: Event[EVENTS_MAX] = .{};
    for event in agent.events(kept[..]) {
        out.write(f"  revision {event.revision} {event.kind}, {event.patches} patches, waited {event.waited}")!;
        out.write(if event.caller.count > 0 { f", in the old code of {event.caller}\n" } else { "\n" })!;
    }
};
