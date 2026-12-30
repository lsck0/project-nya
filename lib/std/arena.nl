//! Arenas, R-188: memory given out in order and given back all at once, by `reset`, by `destroy`, or down to a mark.
//! One arena is one run of address space, reserved whole at `create` and backed by memory as it is first written.
scope arena;

const allocation := scope "std/allocation";
const build := scope "std/build";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const page := scope "std/os/page";
const raw := scope "std/os/raw";
const storage := scope "std/memory";
const thread := scope "std/thread";

/// The capacity of the second scratch arena, which each thread reserves when it first needs one.
pub const SCRATCH_CAPACITY_BYTES: u64 = 1073741824;

/// The poisoned bytes after each push, where a write past its end lands.
const REDZONE_BYTES: u64 = 16;

/// AddressSanitizer marks whole runs of eight bytes, so a sanitized push starts and ends on one.
const POISON_BYTES: u64 = 8;

/// What an uninitialized push holds until it is written, in the modes that look for a missed write, R-328.
const UNWRITTEN: u8 = 0xAA;
const FILLS_UNWRITTEN: b8 = build.mode == .debug or build.mode == .test or build.mode == .fuzz;

pub const OutOfMemory := union {
    out_of_memory;
};

pub const Options := struct {
    /// What `context.live`, the count of `std/allocation` and the report of a leak call the arena.
    name: String = "";
    /// The most live bytes the arena holds, alignment included.
    capacity_bytes: u64;
    /// The live bytes one reset to the next is expected to stay within. A push past it succeeds, is logged once, and is
    /// a finding of the leak checker, R-318. Only a build that counts allocations looks.
    budget_bytes_per_reset: ?u64 = .none;
    /// Whether only one thread may push: the first one after a reset, or after the arena was emptied. A push from another
    /// traps in a build that counts allocations. Without it an arena may go from thread to thread, which its number
    /// `handovers` counts, but two threads that change it at once trap there all the same.
    is_one_thread: b8 = false;
    /// The committed bytes a `reset` leaves backed at most: past them it hands the pages above the live bytes back to the
    /// system, as `trim` does. Without it a reset keeps what the arena's peak backed, which is right for an arena that
    /// peaks every frame and wrong for one that peaked once, on a level load.
    trim_above_bytes: ?u64 = .none;
};

pub const Arena := struct {
    reservation: page.Reservation;
    capacity_bytes: u64;
    /// The live bytes. A push takes the same count in every build mode, so an arena fills at the same push in all.
    used_bytes: u64;
    /// Where the next push stands. It is `used_bytes`, but in a sanitized build it runs ahead over redzones and the
    /// bytes in quarantine.
    position: u64;
    /// `position` at the last reset. Everything before it is already back.
    reset_position: u64;
    committed_bytes: u64;
    /// `Options.trim_above_bytes`.
    trim_above_bytes: ?u64;
    /// Its place in `context.live`.
    listing: allocation.Listing;
    /// The last arena this one took over, and goes back with.
    adopted: ?*mut Child = .none;
    /// Whose each push is.
    pushes: allocation.Tracked(allocation.Pushes);
};

/// An arena for another thread, which lives in its own bytes, so that it can be handed over without a push.
pub const Child := struct {
    memory: Arena;
    next: ?*mut Child = .none;
};

/// A point of an arena that `scope_end` returns to.
pub const Mark := struct {
    used_bytes: u64;
    position: u64;
    adopted: ?*mut Child;
    place: allocation.Tracked(allocation.Place);
};

/// Reserves the address space; no memory is used until a push is written. Fails when the system refuses.
pub const Arena.create := fn(options: Options, site: meta.Location = meta.caller()) -> Result(Arena, OutOfMemory) {
    let mut memory := Arena.create_unlisted(options, site)!;
    memory.list(options, site);
    return memory;
};

/// `create` without a place in `context.live`, whose lock an arena made and destroyed in a hot loop would take each time.
/// Its pushes are counted as any other's.
pub const Arena.create_unlisted := fn(
    options: Options,
    site: meta.Location = meta.caller(),
) -> Result(Arena, OutOfMemory) {
    let is_refused := if allocation.IS_FAULTED {
        allocation.is_refused(.arena, options.name, options.capacity_bytes, site)
    } else {
        false
    };
    let mut created: Result(Arena, OutOfMemory) = .error(.out_of_memory);
    if not is_refused {
        created = Arena.create_early(options);
    }
    if allocation.IS_TRACKED {
        switch &mut created {
            case .value(memory): {
                allocation.pushes_open(&mut memory.pushes, &memory.made(&options, site), 0, .{});
            };
            case .error(_): { allocation.creation_refused(.arena, options.name, options.capacity_bytes, site); };
        }
    }
    return created;
};

/// `create` for the arenas a context is made of, before it stands. Neither listed nor counted until `list`.
pub const Arena.create_early := fn(options: Options) -> Result(Arena, OutOfMemory) {
    let mut memory := Arena.{
        reservation = raw.reserve(options.capacity_bytes).or_error(.out_of_memory)!,
        capacity_bytes = options.capacity_bytes,
        used_bytes = 0,
        position = 0,
        reset_position = 0,
        committed_bytes = 0,
        trim_above_bytes = options.trim_above_bytes,
        listing = .{},
        pushes = meta.default(allocation.Tracked(allocation.Pushes)),
    };
    if allocation.IS_TRACKED {
        if not allocation.pushes_create(&mut memory.pushes, options.budget_bytes_per_reset, options.is_one_thread) {
            raw.release(&mut memory.reservation, 0);
            return .error(.out_of_memory);
        }
    }
    return memory;
};

/// Puts an arena of `create_unlisted` or `create_early` into `context.live`, by the options it was made with. What one of
/// `create_early` holds already is counted for `site`.
pub const Arena.list := fn(memory: *mut Arena, options: Options, site: meta.Location = meta.caller())
requires memory.listing.registry is .none
{
    let made := memory.made(&options, site);
    memory.listing = allocation.Listing.open(&made);
    if allocation.IS_TRACKED {
        allocation.pushes_open(&mut memory.pushes, &made, memory.used_bytes, memory.listing);
    }
};

/// `list` for the arena a crash is captured into. It stands in `context.live` with its numbers, but nothing on the way of
/// a push takes a lock, waits, is refused by a fault or calls an observer: its pushes are not in `context.allocations`,
/// whose rows a stopped thread may hold.
pub const Arena.list_uncounted := fn(memory: *mut Arena, options: Options, site: meta.Location = meta.caller())
requires memory.listing.registry is .none
{
    let made := memory.made(&options, site);
    memory.listing = allocation.Listing.open(&made);
    if allocation.IS_TRACKED {
        allocation.pushes_open_uncounted(&mut memory.pushes, &made, memory.used_bytes, memory.listing);
    }
};

const Arena.made := fn(memory: *Arena, options: *Options, site: meta.Location) -> allocation.Made {
    return .{
        owner = .arena,
        name = options.name,
        capacity_bytes = memory.capacity_bytes,
        committed_bytes = memory.committed_bytes,
        budget_bytes = options.budget_bytes_per_reset,
        reserved = memory.reservation.bytes,
        site,
    };
};

/// A second destroy traps with kind `memory`, after both places were printed where the build counts allocations.
#resource.Release
pub const Arena.destroy := fn(memory: *mut Arena, site: meta.Location = meta.caller()) {
    if memory.reservation.bytes.count == 0 {
        if allocation.IS_TRACKED {
            allocation.closed_twice(&memory.pushes, site);
        }
        memory.listing.close(site);
        meta.trap(.memory, "an arena destroyed twice");
    }
    let is_entered := memory.enter(site);
    defer memory.leave(is_entered);
    memory.adopted_release(.none, site);
    if allocation.IS_TRACKED {
        allocation.pushes_close(&mut memory.pushes, site);
    }
    memory.listing.close(site);
    raw.release(&mut memory.reservation, memory.committed_bytes);
    memory.capacity_bytes = 0;
    memory.used_bytes = 0;
    memory.position = 0;
    memory.reset_position = 0;
    memory.committed_bytes = 0;
};

/// An arena of the same capacity for a thread that works for this one's owner. It is given to `adopt` or destroyed.
pub const Arena.child := fn(memory: *Arena, site: meta.Location = meta.caller()) -> Result(*mut Child, OutOfMemory) {
    // `Child` stands first, so whatever its own alignment takes is beside the capacity.
    let capacity_bytes := memory.capacity_bytes + raw.PAGE_BYTES;
    let mut held := Arena.create(.{ name = "child", capacity_bytes }, site)!;
    defer(.error) held.destroy(site);
    let place := held.push_uninitialized(Child, 1, site)!.start;
    if allocation.IS_TRACKED {
        allocation.pusher_forget(&mut held.pushes);
    }
    *place = .{ memory = held };
    return place;
};

#resource.Release
pub const Child.destroy := fn(child: *mut Child, site: meta.Location = meta.caller()) {
    // The arena holds the bytes it is described in.
    let mut held := child.memory;
    held.destroy(site);
};

/// Takes the arena and all it adopted out of `context.live` and `context.allocations`, as if they were destroyed, though
/// what they hold stays: for whoever may keep it for longer than a simulated program has those two.
pub const Child.unlist := fn(child: *mut Child, site: meta.Location = meta.caller())
limit depth ADOPTED_DEPTH_MAX
{
    let memory := &mut child.memory;
    let mut next := memory.adopted;
    while let .some(inner) := next limit none {
        inner.unlist(site);
        next = inner.next;
    }
    if allocation.IS_TRACKED {
        allocation.forgotten(&mut memory.pushes, site);
    }
    memory.listing.close(site);
    memory.listing = .{};
};

/// Takes over what `child` holds: it stays readable as if it had been pushed here, and goes back with what is pushed
/// here now, at the `reset`, the `scope_end` of an earlier mark or the `destroy`. A child that is counted or listed
/// elsewhere, as one of a simulated program in the memory of its test, is no longer from here on, since it may outlive that.
pub const Arena.adopt := fn(memory: *mut Arena, child: *mut Child, site: meta.Location = meta.caller()) {
    let is_entered := memory.enter(site);
    defer memory.leave(is_entered);
    child.next = memory.adopted;
    memory.adopted = .some(child);
    if memory.is_apart(&child.memory) {
        child.unlist(site);
    }
};

/// Whether `other` is counted in another ledger or listed in another registry. Beside one ledger, an arena that is not
/// listed itself is of the same program.
const Arena.is_apart := fn(memory: *Arena, other: *Arena) -> b8 {
    let mut is_apart := false;
    if allocation.IS_TRACKED {
        is_apart = allocation.is_counted_apart(&memory.pushes, &other.pushes);
    }
    let .some(registry) := other.listing.registry else {
        return is_apart;
    };
    let .some(own) := memory.listing.registry else {
        return is_apart or not allocation.IS_TRACKED;
    };
    return is_apart or not meta.same(registry, own);
};

/// Marks the calling thread as the one that changes the arena, where the build counts allocations. False where nothing
/// was marked, as in an observer that pushes into the arena whose push it was called for.
const Arena.enter := fn(memory: *mut Arena, site: meta.Location) -> b8 {
    if allocation.IS_TRACKED {
        return allocation.entered(&mut memory.pushes, site);
    }
    return false;
};

const Arena.leave := fn(memory: *mut Arena, is_entered: b8) {
    if allocation.IS_TRACKED {
        if is_entered {
            allocation.left(&mut memory.pushes);
        }
    }
};

/// Destroys what was adopted after `kept` was.
const Arena.adopted_release := fn(memory: *mut Arena, kept: ?*mut Child, site: meta.Location) {
    while let .some(child) := memory.adopted limit none {
        if let .some(last) := kept and meta.same(child, last) {
            return;
        }
        // As a look, so that a simulated run cannot stop the thread while nobody holds the child.
        thread.looking(
            fn[memory, child, site]() {
                memory.adopted = child.next;
                child.destroy(site);
            },
        );
    }
};

/// An arena as it stands. The numbers from `peak_bytes` on are `.none` for an arena that is not listed, and all but
/// `refused_count` also in a build that does not count allocations, R-259.
pub const Statistics := struct {
    used_bytes: u64;
    capacity_bytes: u64;
    /// The address space.
    reserved_bytes: u64;
    /// The part of it the system lets the arena write.
    committed_bytes: u64;
    /// The part of it in physical memory now, `.none` where the system does not tell.
    resident_bytes: ?u64;
    /// The most `used_bytes` has been.
    peak_bytes: ?u64;
    refused_count: ?u64;
    pushes_count: ?u64;
    resets_count: ?u64;
    /// The part of `used_bytes` that only aligns the push after it.
    gaps_bytes: ?u64;
    /// How often a push came from another thread than the one before it.
    handovers_count: ?u64;
};

/// Asks the system for each page, so it is for a report and not for every frame.
pub const Arena.statistics := fn(memory: *Arena) -> Statistics {
    let numbers := memory.listing.numbers();
    return .{
        used_bytes = memory.used_bytes,
        capacity_bytes = memory.capacity_bytes,
        reserved_bytes = memory.reservation.bytes.count,
        committed_bytes = memory.committed_bytes,
        resident_bytes = raw.resident_bytes(&memory.reservation),
        peak_bytes = numbers.peak_bytes,
        pushes_count = numbers.allocations_count,
        refused_count = numbers.refused_count,
        resets_count = numbers.resets_count,
        gaps_bytes = numbers.gaps_bytes,
        handovers_count = numbers.handovers_count,
    };
};

/// The first push past the budget, `.none` while there was none and in a build that does not count allocations.
pub const Arena.overrun := fn(memory: *Arena) -> ?allocation.Overrun {
    if allocation.IS_TRACKED {
        return allocation.overrun_of(&memory.pushes);
    }
    return .none;
};

/// The arena in `context.live`, for a link from what lives in it; the default for one that is not listed.
pub const Arena.object := fn(memory: *Arena) -> live.Object {
    return memory.listing.object;
};

/// One `T`, holding `meta.default(T)`.
pub const Arena.push := fn(
    memory: *mut Arena,
    T: type,
    site: meta.Location = meta.caller(),
) -> Result(*mut T, OutOfMemory) {
    let slot := memory.place(T, 1, site)!;
    *slot = meta.default(T);
    return slot;
};

/// `count` values of `T`, each holding `meta.default(T)`.
pub const Arena.push_slice := fn(
    memory: *mut Arena,
    T: type,
    count: u64,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*mut T), OutOfMemory) {
    let start := memory.place(T, count, site)!;
    let pushed := Slice(*mut T).{ start, count };
    if default_is_zero(T) {
        raw.fill(raw.typed(u8, start), 0, count * meta.size_of(T));
        return pushed;
    }
    storage.fill(pushed, meta.default(T));
    return pushed;
};

/// Whether `meta.default(T)` is all zero bytes, which a fill writes with one `memset`. Known where `T` is.
pub const default_is_zero := fn(T: type) -> b8 {
    let value := meta.default(T);
    for byte in meta.bytes(&value) {
        if *byte != 0 {
            return false;
        }
    }
    return true;
};

/// `push_slice` without the fill, for a caller that writes every value before it reads one, R-328.
pub const Arena.push_uninitialized := fn(
    memory: *mut Arena,
    T: type,
    count: u64,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*mut T), OutOfMemory) {
    let start := memory.place(T, count, site)!;
    if FILLS_UNWRITTEN and count > 0 and meta.size_of(T) > 0 {
        raw.fill(raw.typed(u8, start), UNWRITTEN, count * meta.size_of(T));
    }
    return Slice(*mut T).{ start, count };
};

pub const Arena.copy := fn(
    memory: *mut Arena,
    values: Slice(*$T),
    site: meta.Location = meta.caller(),
) -> Result(Slice(*mut T), OutOfMemory) {
    let copied := memory.push_uninitialized(T, values.count, site)!;
    raw.copy(raw.typed(u8, copied.start), raw.typed_read(u8, values.start), values.count * meta.size_of(T));
    return copied;
};

/// A run of `count` values of `T` that begins with the first `kept_count` values of `run`, a run this arena pushed,
/// `run.count` being the count it was pushed with. The slots after the kept ones are unwritten, R-328. Where `run`
/// is the arena's last push it grows where it stands: only the new bytes are taken, nothing is copied, and the result
/// starts where `run` did. Otherwise it is a push of `count` slots and a copy of the kept ones, and `run` stays
/// behind until the arena gives it back. So a pointer into `run` is dead after the call, whichever way it went.
/// Fails with `.out_of_memory` where the arena has no room for the run.
#pure(.{ trusted = true })
pub const Arena.grow := fn(
    memory: *mut Arena,
    run: Slice(*mut $T),
    kept_count: u64,
    count: u64,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*mut T), OutOfMemory) {
    assert kept_count <= run.count and run.count <= count;
    let grown_bytes := math.multiply_saturate(count - run.count, meta.size_of(T));
    if let .some(extension) := memory.extension_of(run, grown_bytes) {
        return memory.extend(run, count, extension, site);
    }
    let moved := memory.push_uninitialized(T, count, site)!;
    raw.copy(raw.typed(u8, moved.start), raw.typed_read(u8, run.start), kept_count * meta.size_of(T));
    return moved;
};

/// Whether `run` is the last push of the arena, so that `grow` extends it in place.
pub const Arena.is_last_push := fn(memory: *Arena, run: Slice(*$T)) -> b8 {
    return memory.extension_of(run, 0) is .some;
};

/// Formats into `memory`: `arena.print(memory, f"{count} of {total}")!`, R-209.
pub const print := fn(
    memory: *mut Arena,
    text: String,
    site: meta.Location = meta.caller(),
) -> Result(String, OutOfMemory) {
    let copied := memory.copy(text.bytes(), site)!;
    return String.{ start = copied.start, count = copied.count };
};

/// Marks the arena as it stands: `let mark := memory.scope_begin(); defer memory.scope_end(mark);`.
pub const Arena.scope_begin := fn(memory: *Arena) -> Mark {
    let mut mark := Mark.{
        used_bytes = memory.used_bytes,
        position = memory.position,
        adopted = memory.adopted,
        place = meta.default(allocation.Tracked(allocation.Place)),
    };
    if allocation.IS_TRACKED {
        allocation.place_read(&memory.pushes, &mut mark.place);
    }
    return mark;
};

/// Gives back everything pushed after `mark` was taken. Marks end innermost first, and none outlives a `reset`.
pub const Arena.scope_end := fn(memory: *mut Arena, mark: Mark, site: meta.Location = meta.caller()) {
    let is_entered := memory.enter(site);
    defer memory.leave(is_entered);
    assert mark.used_bytes <= memory.used_bytes and mark.position <= memory.position;
    memory.adopted_release(mark.adopted, site);
    memory.give_back(mark.used_bytes, mark.position, mark.position);
    // Last, since an observer may push into this arena.
    if allocation.IS_TRACKED {
        allocation.rewound(&mut memory.pushes, .rewound, mark.used_bytes, &mark.place, site);
    }
};

/// Gives back everything, and begins the next budget.
pub const Arena.reset := fn(memory: *mut Arena, site: meta.Location = meta.caller()) {
    let is_entered := memory.enter(site);
    defer memory.leave(is_entered);
    memory.adopted_release(.none, site);
    let kept_bytes := memory.own_bytes();
    memory.give_back(kept_bytes, math.max(memory.reset_position, kept_bytes), kept_bytes);
    memory.reset_position = memory.position;
    if let .some(limit_bytes) := memory.trim_above_bytes {
        if memory.committed_bytes > limit_bytes {
            memory.uncommit_unused();
        }
    }
    if allocation.IS_TRACKED {
        let kept_count: u32 = if kept_bytes > 0 { 1 } else { 0 };
        let place: allocation.Place = .{ runs_count = kept_count, run_pushes_count = kept_count };
        allocation.rewound(&mut memory.pushes, .reset, kept_bytes, &place, site);
    }
};

/// Hands the pages above the live bytes back to the system, which a release build's `reset` and `scope_end` never do:
/// they only move the position, so one oversized frame leaves its peak resident for the life of the process. What is
/// pushed there next is backed again, a page fault at a time. Nothing live moves.
pub const Arena.trim := fn(memory: *mut Arena, site: meta.Location = meta.caller()) {
    let is_entered := memory.enter(site);
    defer memory.leave(is_entered);
    memory.uncommit_unused();
};

const Arena.uncommit_unused := fn(memory: *mut Arena) {
    memory.committed_bytes = raw.uncommit(&memory.reservation, memory.committed_bytes, memory.position);
    memory.listing.committed(memory.committed_bytes);
};

/// What no reset gives back: the `Child` that stands first in an arena made by `child` and describes the arena itself.
/// A thread has such an arena as `context.allocator`, and may reset it.
const Arena.own_bytes := fn(memory: *Arena) -> u64 {
    let start := meta.address(memory.reservation.bytes.start);
    let own := meta.address(memory);
    return if own >= start and own - start < meta.size_of(Child) { meta.size_of(Child) } else { 0 };
};

/// Says that the arena may stay until the process ends, so that it is no leak then.
pub const Arena.leave_open := fn(memory: *mut Arena) {
    memory.listing.leave_open();
    if allocation.IS_TRACKED {
        allocation.left_open(&mut memory.pushes);
    }
};

/// The thread's scratch arena, or a second one when that is `output`, so a function's working memory never lands in the
/// arena its result goes into, R-189. The caller takes its own mark:
/// `let mark := scratch.scope_begin(); defer scratch.scope_end(mark);`.
pub const scratch := fn(output: *mut Arena) -> *mut Arena {
    if not meta.same(context.temporary, output) {
        return context.temporary;
    }
    if context.scratch.second is .none {
        let options: Options = .{ name = "scratch", capacity_bytes = SCRATCH_CAPACITY_BYTES, is_one_thread = true };
        let .value(created) := Arena.create(options) else {
            meta.trap(.out_of_memory, "the system refused the second scratch arena");
        };
        context.scratch.second = .some(created);
    }
    let .some(second) := &mut context.scratch.second else {
        unreachable;
    };
    assert not meta.same(second, output);
    return second;
};

#context.Field.{ name = "scratch" }
pub const Scratch := struct {
    /// The arena `scratch` gives where `context.temporary` is the output.
    second: ?Arena = .none;
};

/// Releases the thread's second scratch arena, which every thread does as it ends.
#program.Shutdown
pub const scratch_release := fn() {
    if let .some(second) := &mut context.scratch.second {
        second.destroy();
    }
    context.scratch.second = .none;
};

/// Room for `count` values of `T`, their bytes unwritten.
/// Every push comes through here. What it counts and asks beside the bytes it gives out no result depends on, R-391.
#pure(.{ trusted = true })
const Arena.place := fn(memory: *mut Arena, T: type, count: u64, site: meta.Location) -> Result(*mut T, OutOfMemory) {
    let is_entered := memory.enter(site);
    defer memory.leave(is_entered);
    if allocation.IS_TRACKED {
        if count > 0 and meta.size_of(T) > 0 {
            allocation.pusher_check(&memory.pushes, site);
        }
    }
    if allocation.IS_FAULTED {
        let asked_bytes := math.multiply_saturate(count, meta.size_of(T));
        if asked_bytes > 0 and allocation.is_refused_in(&memory.pushes, asked_bytes, site) {
            return .error(memory.refused(asked_bytes, site));
        }
    }
    let start := memory.take(T, count, site)!;
    if allocation.IS_TRACKED {
        let address := meta.address(start);
        allocation.pushed(&mut memory.pushes, memory.used_bytes, count * meta.size_of(T), address, site);
    }
    return start;
};

/// What a push that finds no room returns, counted in every build, since it is the way that failed.
const Arena.refused := fn(memory: *Arena, size_bytes: u64, site: meta.Location) -> OutOfMemory {
    memory.listing.refused();
    if allocation.IS_TRACKED {
        allocation.refused(&memory.pushes, size_bytes, site);
    }
    return .out_of_memory;
};

const Arena.take := fn(memory: *mut Arena, T: type, count: u64, site: meta.Location) -> Result(*mut T, OutOfMemory) {
    let .value(size_bytes) := math.multiply_checked(count, meta.size_of(T)) else {
        return .error(memory.refused(u64.maximum, site));
    };
    if size_bytes == 0 {
        return meta.dangling(*mut T);
    }
    let alignment := meta.type_info(T).alignment;
    // A reservation is aligned to a page, so a page is as far as an offset can align.
    assert alignment <= raw.PAGE_BYTES;

    // `used_bytes` stays at most `capacity_bytes`, which fits an address space, so neither sum overflows.
    let used_start := raw.up_to(memory.used_bytes, alignment);
    if used_start > memory.capacity_bytes or size_bytes > memory.capacity_bytes - used_start {
        return .error(memory.refused(size_bytes, site));
    }
    let used_bytes := used_start + size_bytes;
    let (start, end) := memory.span(used_start, size_bytes, alignment);
    if end > memory.committed_bytes {
        let .some(committed_bytes) := raw.commit_poisoned(&memory.reservation, memory.committed_bytes, end) else {
            return .error(memory.refused(size_bytes, site));
        };
        memory.committed_bytes = committed_bytes;
        memory.listing.committed(committed_bytes);
    }
    memory.position = end;
    memory.used_bytes = used_bytes;
    let bytes := meta.element(memory.reservation.bytes.start, start);
    raw.unpoison(bytes, size_bytes);
    return raw.typed(T, bytes);
};

/// Where the last push of the arena ends, and where the position stands after it grows by `grown_bytes`.
const Extension := struct {
    run_end: u64;
    position: u64;
};

/// Where `run` ends and the position stands once it grows by `grown_bytes` bytes where it stands. `.none` where it is
/// not the last push, is none at all, or the arena has no room for the bytes.
const Arena.extension_of := fn(memory: *Arena, run: Slice(*$T), grown_bytes: u64) -> ?Extension {
    let size_bytes := run.count * meta.size_of(T);
    if size_bytes == 0 {
        return .none;
    }
    let base := meta.address(memory.reservation.bytes.start);
    let address := meta.address(run.start);
    if address < base or address - base >= memory.reservation.bytes.count {
        return .none;
    }
    let run_end := address - base + size_bytes;
    let is_close := memory.position == run_end;
    let is_spread := raw.IS_SANITIZED and memory.position == raw.up_to(run_end, POISON_BYTES) + REDZONE_BYTES;
    if not is_close and not is_spread {
        return .none;
    }
    if grown_bytes > memory.capacity_bytes - memory.used_bytes {
        return .none;
    }
    let grown_end := run_end + grown_bytes;
    if is_close {
        return .some(.{ run_end, position = grown_end });
    }
    let position := raw.up_to(grown_end, POISON_BYTES) + REDZONE_BYTES;
    // Where the redzone no longer fits, the run ends the arena's position as close as in a release build, as `span` does
    // for a push, so that an arena fills at the same push in every build.
    if not memory.fits_behind(position, memory.used_bytes + grown_bytes) {
        return .some(.{ run_end, position = grown_end });
    }
    return .some(.{ run_end, position });
};

/// `grow` where `extension_of` found `extension`: takes the bytes behind `run` as a push does, and counts them as one.
const Arena.extend := fn(
    memory: *mut Arena,
    run: Slice(*mut $T),
    count: u64,
    extension: Extension,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*mut T), OutOfMemory) {
    let is_entered := memory.enter(site);
    defer memory.leave(is_entered);
    let grown_bytes := (count - run.count) * meta.size_of(T);
    if allocation.IS_TRACKED {
        allocation.pusher_check(&memory.pushes, site);
    }
    if allocation.IS_FAULTED {
        if grown_bytes > 0 and allocation.is_refused_in(&memory.pushes, grown_bytes, site) {
            return .error(memory.refused(grown_bytes, site));
        }
    }
    if extension.position > memory.committed_bytes {
        let .some(committed_bytes) := raw.commit_poisoned(
            &memory.reservation,
            memory.committed_bytes,
            extension.position,
        ) else {
            return .error(memory.refused(grown_bytes, site));
        };
        memory.committed_bytes = committed_bytes;
        memory.listing.committed(committed_bytes);
    }
    // A partly poisoned run of eight bytes stands where the run ends, so the unpoisoning begins at its start.
    let unpoisoned_start := extension.run_end - extension.run_end % POISON_BYTES;
    let unpoisoned_bytes := extension.run_end + grown_bytes - unpoisoned_start;
    raw.unpoison(meta.element(memory.reservation.bytes.start, unpoisoned_start), unpoisoned_bytes);
    let grown_start := raw.typed(u8, meta.element(run.start, run.count));
    if FILLS_UNWRITTEN and grown_bytes > 0 {
        raw.fill(grown_start, UNWRITTEN, grown_bytes);
    }
    memory.position = extension.position;
    memory.used_bytes += grown_bytes;
    if allocation.IS_TRACKED {
        allocation.pushed(&mut memory.pushes, memory.used_bytes, grown_bytes, meta.address(grown_start), site);
    }
    return Slice(*mut T).{ start = run.start, count };
};

/// Where a push stands in the reservation, and where the next one may. A sanitized build spreads pushes apart with
/// redzones for as long as what is left of the capacity still fits behind them without any, so `capacity_bytes` is
/// always reached.
const Arena.span := fn(memory: *Arena, used_start: u64, size_bytes: u64, alignment: u64) -> (u64, u64) {
    if not raw.IS_SANITIZED {
        return (used_start, used_start + size_bytes);
    }
    let start := raw.up_to(memory.position, if alignment > POISON_BYTES { alignment } else { POISON_BYTES });
    let end := raw.up_to(start + size_bytes, POISON_BYTES) + REDZONE_BYTES;
    if memory.fits_behind(end, used_start + size_bytes) {
        return (start, end);
    }
    // From here on the pushes stand as close as in a release build. Moving to an address congruent to `used_bytes` in
    // a page, once, makes every later alignment gap the one `used_bytes` counts.
    let page_offset := memory.used_bytes % raw.PAGE_BYTES;
    let moved := raw.PAGE_BYTES + page_offset - memory.position % raw.PAGE_BYTES;
    let close_start := memory.position + moved % raw.PAGE_BYTES + (used_start - memory.used_bytes);
    return (close_start, close_start + size_bytes);
};

/// Whether the capacity left beside `used_bytes` fits behind `position`, with the page it may take to line up with it.
const Arena.fits_behind := fn(memory: *Arena, position: u64, used_bytes: u64) -> b8 {
    return position + (memory.capacity_bytes - used_bytes) + raw.PAGE_BYTES <= memory.reservation.bytes.count;
};

/// Gives back the bytes from `from` on, leaving `used_bytes` live. A sanitized build poisons them and pushes on into
/// fresh addresses, and returns to `rewound`, what a release build always does, only when the reservation runs out.
const Arena.give_back := fn(memory: *mut Arena, used_bytes: u64, from: u64, rewound: u64) {
    memory.used_bytes = used_bytes;
    if raw.IS_SANITIZED {
        raw.poison(meta.element(memory.reservation.bytes.start, from), memory.position - from);
        memory.reservation.decommit(from .. memory.position);
        if memory.fits_behind(memory.position, used_bytes) {
            return;
        }
        memory.committed_bytes = raw.uncommit(&memory.reservation, memory.committed_bytes, rewound);
        memory.listing.committed(memory.committed_bytes);
    }
    memory.position = rewound;
};

// SNAPSHOTS

/// The contents of an arena and of what it adopted, put back later in the same process, so every pointer into them reads
/// what it read then: how a program rewinds, and how a simulation compares two moments. It keeps its own memory, into
/// which one snapshot after another is taken.
pub const Snapshot := struct {
    reservation: page.Reservation;
    /// What `reservation` may grow to, as `Snapshot.remap` makes it: the whole of `create`'s capacity, or less.
    limit_bytes: u64;
    committed_bytes: u64;
    /// Where the arena's bytes stand, `.none` while nothing is held.
    start: ?*mut u8;
    /// The bytes of the sections: the arena's, then one for each arena it had adopted, each before those of its own.
    count: u64;
};

/// One arena as it was, with its runs behind it, each behind its `Run`, so that `Snapshot.view` tells the whole.
const Section := struct {
    /// The address of the arena's first byte.
    start: u64;
    used_bytes: u64;
    position: u64;
    reset_position: u64;
    /// Where the runs begin: at the last reset, and in an adopted arena behind its `Child`, which is not put back.
    from: u64;
    runs_bytes: u64;
    /// How many arenas it had adopted.
    children_count: u64;
};

/// Bytes that stand together. A release build has one for each arena; a sanitized one has a run for each push, since the
/// redzones and the freed bytes between them are not to be read.
const Run := struct {
    position: u64;
    size_bytes: u64;
};

/// How deep adopted arenas may stand inside one another, as groups of threads do.
const ADOPTED_DEPTH_MAX: u64 = 64;

/// `capacity_bytes` is what the arenas it is for may hold, together with all they adopted. All of it is reserved at once.
pub const Snapshot.create := fn(capacity_bytes: u64) -> Result(Snapshot, OutOfMemory) {
    return Snapshot.create_growing(capacity_bytes, capacity_bytes);
};

/// As `create`, but only room for `first_bytes` is reserved, and the reservation is remapped as `take` or `load` need
/// more, up to `capacity_bytes`: the address space of an image is what its arena held, not what it may hold. A remap
/// reserves the new space, copies what the snapshot holds, and releases the old, so a `view` is dead after a `take`.
pub const Snapshot.create_growing := fn(first_bytes: u64, capacity_bytes: u64) -> Result(Snapshot, OutOfMemory) {
    let limit_bytes := Snapshot.reservation_bytes(capacity_bytes);
    let .value(reservation) := page.reserve(math.min(Snapshot.reservation_bytes(first_bytes), limit_bytes)) else {
        return .error(.out_of_memory);
    };
    return Snapshot.{ reservation, limit_bytes, committed_bytes = 0, start = .none, count = 0 };
};

/// What a snapshot of arenas holding `capacity_bytes` reserves.
const Snapshot.reservation_bytes := fn(capacity_bytes: u64) -> u64 {
    // At worst every byte is a push, which takes a run and eight bytes.
    let runs_bytes: u64 = if raw.IS_SANITIZED { capacity_bytes * (meta.size_of(Run) + POISON_BYTES) } else { 0 };
    return capacity_bytes + runs_bytes + raw.PAGE_BYTES;
};

/// Remaps the reservation to hold `needed_bytes`, at least twice what it held where the limit allows, copying what the
/// snapshot holds. Fails past the limit or when the system has no memory, and the snapshot is then as it was.
const Snapshot.remap := fn(snapshot: *mut Snapshot, needed_bytes: u64) -> Result(void, OutOfMemory) {
    if needed_bytes > snapshot.limit_bytes {
        return .error(.out_of_memory);
    }
    let wanted_bytes := math.min(math.max(needed_bytes, snapshot.reservation.bytes.count * 2), snapshot.limit_bytes);
    let .value(reservation) := page.reserve(wanted_bytes) else {
        return .error(.out_of_memory);
    };
    let mut grown := reservation;
    let committed := raw.commit(&grown, 0, snapshot.count);
    let .some(committed_bytes) := committed else {
        grown.release();
        return .error(.out_of_memory);
    };
    raw.copy(grown.bytes.start, snapshot.reservation.bytes.start, snapshot.count);
    snapshot.reservation.release();
    snapshot.reservation = grown;
    snapshot.committed_bytes = committed_bytes;
};

#resource.Release
pub const Snapshot.destroy := fn(snapshot: *mut Snapshot) {
    meta.check(snapshot.reservation.bytes.count > 0, .memory, "a snapshot destroyed twice");
    snapshot.reservation.release();
    snapshot.start = .none;
    snapshot.count = 0;
};

/// Holds `memory` and what it adopted as they are now, in place of what the snapshot held. Fails when they are past the
/// capacity it was made for or the system has no memory, and then holds nothing.
pub const Snapshot.take := fn(snapshot: *mut Snapshot, memory: *Arena) -> Result(void, OutOfMemory) {
    snapshot.start = .none;
    snapshot.count = 0;
    snapshot.section_take(memory, memory.reset_position)!;
    snapshot.start = .some(memory.reservation.bytes.start);
};

const Snapshot.section_take := fn(snapshot: *mut Snapshot, memory: *Arena, from: u64) -> Result(void, OutOfMemory)
limit depth ADOPTED_DEPTH_MAX
{
    let section := snapshot.count;
    let runs := snapshot.extend(meta.size_of(Section))!;
    let first := memory.reservation.bytes.start;
    let mut position := from;
    while position < memory.position limit none {
        let size_bytes := raw.unpoisoned_bytes(meta.element(first, position), memory.position - position);
        if size_bytes == 0 {
            position = raw.up_to(position + 1, POISON_BYTES);
            continue;
        }
        let run := snapshot.count;
        _ = snapshot.extend(meta.size_of(Run) + size_bytes)!;
        *snapshot.run(run) = .{ position, size_bytes };
        raw.copy(snapshot.byte(run + meta.size_of(Run)), meta.element(first, position), size_bytes);
        position += size_bytes;
    }
    *snapshot.section(section) = .{
        start = meta.address(first),
        used_bytes = memory.used_bytes,
        position = memory.position,
        reset_position = memory.reset_position,
        from,
        runs_bytes = snapshot.count - runs,
        children_count = memory.adopted_count(),
    };
    let mut next := memory.adopted;
    while let .some(child) := next limit none {
        snapshot.section_take(&child.memory, child_from(child.memory.reset_position))!;
        next = child.next;
    }
};

/// Room for `size_bytes` more, and where the next bytes then stand.
const Snapshot.extend := fn(snapshot: *mut Snapshot, size_bytes: u64) -> Result(u64, OutOfMemory) {
    let end := raw.up_to(snapshot.count + size_bytes, meta.type_info(Section).alignment);
    if end > snapshot.reservation.bytes.count {
        snapshot.remap(end)!;
    }
    let committed := raw.commit(&snapshot.reservation, snapshot.committed_bytes, end);
    snapshot.committed_bytes = committed.or_error(.out_of_memory)!;
    snapshot.count = end;
    return end;
};

/// What the snapshot holds, to be kept elsewhere and given to `load`; nothing when it holds nothing. Pointers in it are
/// addresses, so the bytes mean something to an arena at the same address only, or where they hold no pointer.
pub const Snapshot.view := fn(snapshot: *Snapshot) -> Slice(*u8) {
    return if snapshot.start is .some(_) { snapshot.reservation.bytes[0 .. snapshot.count] } else { .{} };
};

/// Holds what `view` once gave, for `memory.restore`, in place of what the snapshot held. Bytes that no snapshot of the
/// same build wrote, that do not fit `memory` or its capacity, or that hold an adopted arena `memory` no longer has, are
/// `malformed`, but nothing tells whether the values in them are sound: load only what this program wrote.
pub const Snapshot.load := fn(
    snapshot: *mut Snapshot,
    memory: *Arena,
    bytes: Slice(*u8),
) -> Result(void, union { malformed; out_of_memory; }) {
    snapshot.start = .none;
    snapshot.count = 0;
    if bytes.count < meta.size_of(Section) or bytes.count > snapshot.limit_bytes {
        return .error(.malformed);
    }
    if bytes.count > snapshot.reservation.bytes.count and snapshot.remap(bytes.count) is .error(_) {
        return .error(.out_of_memory);
    }
    let committed := raw.commit(&snapshot.reservation, snapshot.committed_bytes, bytes.count);
    snapshot.committed_bytes = committed.or_error(.out_of_memory)!;
    raw.copy(snapshot.reservation.bytes.start, bytes.start, bytes.count);
    snapshot.count = bytes.count;

    // The arena it came from may have stood elsewhere, unlike those it adopted, which only their address tells apart.
    let first := memory.reservation.bytes.start;
    snapshot.section(0).start = meta.address(first);
    if not snapshot.fits(memory) {
        return .error(.malformed);
    }
    snapshot.start = .some(first);
};

/// Whether every section is whole and one that `memory` and what it adopted can be put back to.
const Snapshot.fits := fn(snapshot: *Snapshot, memory: *Arena) -> b8 {
    return snapshot.section_end(memory, 0, false) == .some(snapshot.count);
};

/// Where the sections of `memory` and of what it adopted end, `.none` where they do not fit it.
const Snapshot.section_end := fn(snapshot: *Snapshot, memory: *Arena, offset: u64, is_child: b8) -> ?u64
limit depth ADOPTED_DEPTH_MAX
{
    if snapshot.count - offset < meta.size_of(Section) {
        return .none;
    }
    let section := *snapshot.section(offset);
    let from := if is_child { child_from(section.reset_position) } else { section.reset_position };
    let runs := offset + meta.size_of(Section);
    let is_whole := section.start == meta.address(memory.reservation.bytes.start)
        and section.from == from
        and section.reset_position <= section.position
        and from <= section.position
        and memory.can_stand(section.position, section.used_bytes)
        and section.runs_bytes <= snapshot.count - runs
        and section.runs_bytes % meta.type_info(Section).alignment == 0
        and section.children_count <= memory.adopted_count();
    if not is_whole or not snapshot.runs_fit(&section, runs) {
        return .none;
    }
    let mut end := runs + section.runs_bytes;
    let mut next := memory.adopted_last(section.children_count);
    while let .some(child) := next limit none {
        end = snapshot.section_end(&child.memory, end, true)?;
        next = child.next;
    }
    return end;
};

/// Whether the runs of a section, which begin at `first`, fill it and stand in order inside its arena.
const Snapshot.runs_fit := fn(snapshot: *Snapshot, section: *Section, first: u64) -> b8 {
    let end := first + section.runs_bytes;
    let mut offset := first;
    let mut position := section.from;
    while offset < end limit none {
        if end - offset < meta.size_of(Run) {
            return false;
        }
        let run := *snapshot.run(offset);
        let bytes_start := offset + meta.size_of(Run);
        let is_inside := run.position >= position
            and run.position <= section.position
            and run.size_bytes > 0
            and run.size_bytes <= section.position - run.position
            and run.size_bytes <= end - bytes_start;
        if not is_inside {
            return false;
        }
        position = run.position + run.size_bytes;
        offset = raw.up_to(bytes_start + run.size_bytes, meta.type_info(Section).alignment);
    }
    return offset == end;
};

/// Puts back what `snapshot` holds of this arena and of what it had adopted. Everything pushed and adopted since is given
/// back, a mark taken since is void, and what the snapshot held counts for `site` from here on. Fails, leaving the arena
/// as it was, when the snapshot holds nothing, another arena, or an adopted one that is destroyed by now, or when the
/// system has no memory for it.
pub const Arena.restore := fn(
    memory: *mut Arena,
    snapshot: *Snapshot,
    site: meta.Location = meta.caller(),
) -> Result(void, union { other_arena; out_of_memory; }) {
    memory.restore_ready(snapshot, site)!;
    memory.restore_readied(snapshot, site);
};

/// The half of `restore` that can fail, for a program that puts back several arenas or none of them: ask each first,
/// then call `restore_readied` on each. Nothing that is live changes, only the committed bytes may grow, so stopping
/// between the two needs no undoing.
///
/// The arena stays ready until a `reset`, a `scope_end`, a `restore` or a `destroy` of it or of an arena it adopted, also
/// through the arena that adopted it, which may hand pages back or destroy what the snapshot holds, or until a `take`, a
/// `load` or a `destroy` of the snapshot. A push and an `adopt` leave it ready, and so does whatever happens to arenas
/// that neither adopted it nor were adopted by it, and to other snapshots.
pub const Arena.restore_ready := fn(
    memory: *mut Arena,
    snapshot: *Snapshot,
    site: meta.Location = meta.caller(),
) -> Result(void, union { other_arena; out_of_memory; }) {
    let is_entered := memory.enter(site);
    defer memory.leave(is_entered);
    if not snapshot.is_of(memory) {
        return .error(.other_arena);
    }
    _ = snapshot.section_commit(memory, 0).or_error(.out_of_memory)!;
};

/// The other half, which asks the system for nothing and cannot fail while the arena is ready, as `restore_ready` says. A
/// snapshot that `restore_ready` would refuse as another arena's traps, and so does one that reaches past what the arena
/// has backed. Pages that a sanitized build handed back below that are found only as they are written, as a fault.
pub const Arena.restore_readied := fn(memory: *mut Arena, snapshot: *Snapshot, site: meta.Location = meta.caller()) {
    let is_entered := memory.enter(site);
    defer memory.leave(is_entered);
    meta.check(snapshot.is_of(memory), .memory, "an arena put back from a snapshot that is not its own");
    _ = snapshot.section_restore(memory, 0, site);
};

/// Whether it was taken of `memory` and can still be put back to it.
const Snapshot.is_of := fn(snapshot: *Snapshot, memory: *Arena) -> b8 {
    let .some(start) := snapshot.start else {
        return false;
    };
    return meta.same(start, memory.reservation.bytes.start) and snapshot.fits(memory);
};

/// Backs what a section and those of what its arena adopted are put back to, and returns where they end. It changes
/// nothing that is live.
const Snapshot.section_commit := fn(snapshot: *Snapshot, memory: *mut Arena, offset: u64) -> Result(u64, OutOfMemory)
limit depth ADOPTED_DEPTH_MAX
{
    let section := *snapshot.section(offset);
    // A reset or a `scope_end` of a sanitized build handed pages back since.
    if raw.IS_SANITIZED and section.position > section.from {
        memory.reservation.commit(section.from .. section.position).or_error(.out_of_memory)!;
    }
    // A snapshot that was loaded may reach further than this arena ever has.
    let committed := raw.commit_poisoned(&memory.reservation, memory.committed_bytes, section.position);
    memory.committed_bytes = committed.or_error(.out_of_memory)!;
    memory.listing.committed(memory.committed_bytes);

    let mut end := offset + meta.size_of(Section) + section.runs_bytes;
    let mut next := memory.adopted_last(section.children_count);
    while let .some(child) := next limit none {
        end = snapshot.section_commit(&mut child.memory, end)!;
        next = child.next;
    }
    return end;
};

const Snapshot.section_restore := fn(snapshot: *Snapshot, memory: *mut Arena, offset: u64, site: meta.Location) -> u64
limit depth ADOPTED_DEPTH_MAX
{
    let section := *snapshot.section(offset);
    meta.check(
        section.position <= memory.committed_bytes,
        .memory,
        "an arena put back without `restore_ready` before it",
    );
    memory.adopted_release(memory.adopted_last(section.children_count), site);

    let first := memory.reservation.bytes.start;
    raw.poison(meta.element(first, section.from), math.max(memory.position, section.position) - section.from);
    if memory.position > section.position and raw.IS_SANITIZED {
        // The addresses pushed to since stay in quarantine, so a pointer to one still traps, for as long as the rest of
        // the capacity fits behind them.
        if not memory.fits_behind(memory.position, section.used_bytes) {
            memory.committed_bytes = raw.uncommit(&memory.reservation, memory.committed_bytes, section.position);
            memory.listing.committed(memory.committed_bytes);
            memory.position = section.position;
        }
    } else {
        memory.position = section.position;
    }
    memory.used_bytes = section.used_bytes;
    memory.reset_position = section.reset_position;

    let mut run_offset := offset + meta.size_of(Section);
    let end := run_offset + section.runs_bytes;
    while run_offset < end limit none {
        let run := *snapshot.run(run_offset);
        let bytes_start := run_offset + meta.size_of(Run);
        let target := meta.element(first, run.position);
        raw.unpoison(target, run.size_bytes);
        raw.copy(target, snapshot.byte(bytes_start), run.size_bytes);
        run_offset = raw.up_to(bytes_start + run.size_bytes, meta.type_info(Section).alignment);
    }
    if allocation.IS_TRACKED {
        allocation.restored(&mut memory.pushes, memory.used_bytes, meta.address(first), site);
    }

    let mut next := memory.adopted;
    while let .some(child) := next limit none {
        run_offset = snapshot.section_restore(&mut child.memory, run_offset, site);
        next = child.next;
    }
    return run_offset;
};

/// Whether `used_bytes` live bytes may end at `position`, so that what is left of the capacity still fits behind them.
const Arena.can_stand := fn(memory: *Arena, position: u64, used_bytes: u64) -> b8 {
    let reserved_bytes := memory.reservation.bytes.count;
    if used_bytes > memory.capacity_bytes or used_bytes > position or position > reserved_bytes {
        return false;
    }
    if not raw.IS_SANITIZED {
        return position == used_bytes;
    }
    // Pushes that stand close, as `span` moves them once the redzones no longer fit.
    let is_close := position % raw.PAGE_BYTES == used_bytes % raw.PAGE_BYTES
        and position + (memory.capacity_bytes - used_bytes) <= reserved_bytes;
    return is_close or memory.fits_behind(position, used_bytes);
};

/// Where the bytes of an adopted arena begin that a snapshot holds. Its `Child` stands before them and describes the arena
/// as it is, not as it was.
const child_from := fn(reset_position: u64) -> u64 {
    return math.max(reset_position, meta.size_of(Child));
};

const Arena.adopted_count := fn(memory: *Arena) -> u64 {
    let mut count: u64 = 0;
    let mut next := memory.adopted;
    while let .some(child) := next limit none {
        count += 1;
        next = child.next;
    }
    return count;
};

/// The last of the `count` arenas adopted first, from which `next` leads to the others.
const Arena.adopted_last := fn(memory: *Arena, count: u64) -> ?*mut Child {
    let mut last := memory.adopted;
    for _ in count .. memory.adopted_count() {
        if let .some(child) := last {
            last = child.next;
        }
    }
    return last;
};

/// Where two snapshots first differ, as an offset from the arena's last reset, `.none` where they hold the same. What the
/// arena adopted counts on from its end, one arena after another. A pointer into an arena reads differently in two arenas
/// filled alike.
pub const Snapshot.difference := fn(left: *Snapshot, right: *Snapshot) -> ?u64 {
    let mut offset: u64 = 0;
    // The bytes of the arenas before this one.
    let mut passed_bytes: u64 = 0;
    while offset < left.count and offset < right.count limit none {
        let left_section := *left.section(offset);
        let right_section := *right.section(offset);
        let runs := offset + meta.size_of(Section);
        let left_end := runs + left_section.runs_bytes;
        let right_end := runs + right_section.runs_bytes;
        offset = runs;
        while offset < left_end and offset < right_end limit none {
            let left_run := *left.run(offset);
            let right_run := *right.run(offset);
            let left_position := left_run.position - left_section.from;
            let right_position := right_run.position - right_section.from;
            if left_position != right_position {
                return .some(passed_bytes + math.min(left_position, right_position));
            }
            let shared_bytes := math.min(left_run.size_bytes, right_run.size_bytes);
            let bytes_start := offset + meta.size_of(Run);
            let left_bytes := left.reservation.bytes[bytes_start .. bytes_start + shared_bytes];
            let right_bytes := right.reservation.bytes[bytes_start .. bytes_start + shared_bytes];
            if let .some(index) := bytes_first_difference(left_bytes, right_bytes) {
                return .some(passed_bytes + left_position + index);
            }
            if left_run.size_bytes != right_run.size_bytes {
                return .some(passed_bytes + left_position + shared_bytes);
            }
            offset = raw.up_to(bytes_start + shared_bytes, meta.type_info(Section).alignment);
        }
        if left_end > right_end {
            return .some(passed_bytes + left.run(offset).position - left_section.from);
        }
        if right_end > left_end {
            return .some(passed_bytes + right.run(offset).position - right_section.from);
        }
        passed_bytes += math.min(
            left_section.position - left_section.from,
            right_section.position - right_section.from,
        );
    }
    // One of them adopted an arena more.
    return if left.count == right.count { .none } else { .some(passed_bytes) };
};

/// Where two runs of one length first differ, `.none` where they do not: eight bytes per compare, and the bytes of the
/// first word that differs one by one.
const bytes_first_difference := fn(left: Slice(*u8), right: Slice(*u8)) -> ?u64 {
    let mut offset: u64 = 0;
    while left.count - offset >= 8 limit none {
        let mut left_word: u64 = 0;
        let mut right_word: u64 = 0;
        storage.copy(meta.bytes_mut(&mut left_word)[0 .. 8], left[offset .. offset + 8]);
        storage.copy(meta.bytes_mut(&mut right_word)[0 .. 8], right[offset .. offset + 8]);
        if left_word != right_word {
            break;
        }
        offset += 8;
    }
    for index in offset .. left.count {
        if left[index] != right[index] {
            return .some(index);
        }
    }
    return .none;
};

const Snapshot.byte := fn(snapshot: *Snapshot, offset: u64) -> *mut u8 {
    return meta.element(snapshot.reservation.bytes.start, offset);
};

const Snapshot.section := fn(snapshot: *Snapshot, offset: u64) -> *mut Section {
    return raw.typed(Section, snapshot.byte(offset));
};

const Snapshot.run := fn(snapshot: *Snapshot, offset: u64) -> *mut Run {
    return raw.typed(Run, snapshot.byte(offset));
};
