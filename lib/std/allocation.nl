//! Who holds the program's memory. In a measuring build every push into an arena and every block of a heap is counted
//! for the place that asked for it, R-188, R-259, so a program can ask what holds memory, what grows and what leaks.
//! `std/arena` and `std/heap` keep the count; a program reads it. In every other build the count is empty and costs
//! nothing: what keeps it stands behind `IS_TRACKED`, a constant, R-197. The arenas and heaps themselves stand in
//! `context.live` in every build.
//!
//! ```nya
//! let before := context.allocations.snapshot(memory)!;
//! level_load();
//! context.allocations.growth_print(10, &before);
//!
//! context.allocations.print(10, .live_bytes);
//! assert context.allocations.leaks_print(.some(&before)) == 0;
//! ```
//!
//! `context.allocating` sees each allocation before and after it is made: an observer, and the refusals a test wants.
//!
//! ```nya
//! let mut watched: allocation.Table = .{ observer = .some(action_log), inner = .some(context.allocating) };
//! with context.allocating = &mut watched { ... }
//! ```
scope allocation;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const bits := scope "std/bits";
const build := scope "std/build";
const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const memory := scope "std/memory";
const meta := scope "std/meta";
const page := scope "std/os/page";
const random := scope "std/random";
const raw := scope "std/os/raw";
const text := scope "std/text";
const thread := scope "std/thread";

/// Whether allocations are counted: the measuring builds of R-259, and `fuzz`, whose leak check R-318 needs the count.
pub const IS_TRACKED: b8 = live.IS_MEASURING or build.mode == .fuzz;

/// Whether each block of a heap, each arena and heap made or destroyed, and each push past a budget keeps its stack, for
/// the report of a leak. Without it they keep their place alone. Apart from `error.HAS_STACKS`, so either can be off.
pub const HAS_STACKS: b8 = switch build.mode {
    case .debug, .dev, .test, .fuzz: { true };
    case .release, .bench, .profile, .coverage: { false };
};

/// Whether `Table.fault` is drawn.
pub const IS_FAULTED: b8 = build.mode == .test or build.mode == .fuzz;

/// How many places one program's allocations are told apart by. What finds no row is counted together in row 0, so the
/// sums still hold. A heap keeps a row in twelve bits of each block's header.
pub const ROWS_MAX: u32 = if IS_TRACKED { 4096 } else { 0 };

/// How many runs of pushes an arena remembers. Those past them are counted in row 0.
pub const RUNS_MAX: u64 = 1048576;

/// The bytes kept of an arena's or a heap's name.
pub const NAME_BYTES_MAX: u64 = 48;

/// The most places one report prints.
pub const PRINTED_MAX: u64 = 64;

// Row 0 is no place of its own, so the search goes over the others, and leaves an eighth empty to stay short.
const ROWS_SEARCHED: u32 = if IS_TRACKED { ROWS_MAX - 1 } else { 1 };
const ROWS_FILLED_MAX: u32 = ROWS_SEARCHED / 8 * 7;

const ROW_EMPTY: u32 = 0;
const ROW_CLAIMED: u32 = 1;
const ROW_READY: u32 = 2;

/// `T` in a build that counts allocations and `void`, which takes no room, in every other.
pub const Tracked := fn(T: type) -> type {
    return if IS_TRACKED { T } else { void };
};

pub const Owner := enum u8 {
    arena;
    heap;
};

pub const Name := struct {
    bytes: u8[NAME_BYTES_MAX] = .{};
    count: u64 = 0;
};

pub const Name.of := fn(value: String) -> Name {
    let bytes := value.bytes();
    let mut name: Name = .{ count = math.min(bytes.count, NAME_BYTES_MAX) };
    while name.count > 0 and not value.is_boundary(name.count) limit iterations 4 {
        name.count -= 1;
    }
    memory.copy(name.bytes[0 .. name.count], bytes[0 .. name.count]);
    return name;
};

pub const Name.view := fn(name: *Name) -> String {
    return .{ start = &name.bytes[0], count = name.count };
};

// WHAT IS COUNTED

/// What one place of the program allocated from the arenas and heaps of one name.
pub const Tally := struct {
    owner: Owner = .arena;
    /// Of the arena or the heap.
    name: Name = .{};
    site: meta.Location = error.NOWHERE;
    /// How the program came to `site`; empty where a row counts every way together.
    stack: error.Stack = .{};
    /// Whether it counts every way together, and whether rows of their own tell those apart.
    is_whole: b8 = true;
    is_split: b8 = false;
    /// What it allocated and did not give back. An arena's bytes include the gap before each push that its alignment
    /// asked for, and a heap's the header and rounding of each block, so the rows add up to what is in use.
    live_bytes: u64 = 0;
    live_count: u64 = 0;
    /// The most `live_bytes` has been.
    peak_bytes: u64 = 0;
    /// Everything it ever allocated.
    total_bytes: u64 = 0;
    total_count: u64 = 0;
    /// The blocks still live when their heap was destroyed.
    leaked_bytes: u64 = 0;
    leaked_count: u64 = 0;
    refused_count: u64 = 0;
    /// The arenas and heaps this place made that are not destroyed.
    open_count: u64 = 0;
    /// The arenas a push from here took past `budget_bytes_per_reset`.
    overrun_count: u64 = 0;
};

/// `48.1 KiB live in 12 of 90 allocations, peak 60.0 KiB, from arena level at src/level.nl:40:18`
pub const Tally.format := fn(tally: *Tally, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    out.write(f"{Size.(tally.live_bytes)} live in {tally.live_count} of {tally.total_count} allocations")!;
    out.write(f", peak {Size.(tally.peak_bytes)}, from {tally.owner_name()} {tally.name.view()} at ")!;
    out.write(f"{tally.site.file}:{tally.site.line}:{tally.site.column}")!;
};

const Tally.owner_name := fn(tally: *Tally) -> String {
    return switch tally.owner {
        case .arena: { "arena" };
        case .heap: { "heap" };
    };
};

pub const Ranking := enum u8 {
    live_bytes;
    live_count;
    peak_bytes;
    total_bytes;
    total_count;
    refused_count;
};

const Tally.by := fn(tally: *Tally, order: Ranking) -> u64 {
    return switch order {
        case .live_bytes: { tally.live_bytes };
        case .live_count: { tally.live_count };
        case .peak_bytes: { tally.peak_bytes };
        case .total_bytes: { tally.total_bytes };
        case .total_count: { tally.total_count };
        case .refused_count: { tally.refused_count };
    };
};

/// The program's count, one for all its threads: `context.allocations`. Every number is an atomic of its own, so a
/// reader on another thread sees each one whole, and two of them perhaps a moment apart. Nothing in it moves or is
/// taken back while the program runs, so it allocates nothing and needs no lock.
@synchronizes
pub const Ledger := struct {
    rows: Row[ROWS_MAX] = .{};
    rows_count: atomic.Atomic(u32) = .{};
    /// A bit for each row that was claimed, so a reader visits those and not every one of the sparse table. Row 0, which
    /// is no place, is always read.
    claimed: atomic.Atomic(u64)[CLAIMED_WORDS] = .{};
    /// How often an allocation found no row for its place.
    unplaced_count: atomic.Atomic(u64) = .{};
};

const CLAIMED_WORDS: u64 = ROWS_MAX / 64;

/// The numbers every push moves stand first, on a line of their own: threads that allocate at one place write them all
/// at once, and the lookup of a row, which only reads the rest, is not to wait for them.
@align(64)
const Row := struct {
    live_bytes: atomic.Atomic(u64) = .{};
    live_count: atomic.Atomic(u64) = .{};
    peak_bytes: atomic.Atomic(u64) = .{};
    total_bytes: atomic.Atomic(u64) = .{};
    total_count: atomic.Atomic(u64) = .{};
    @align(64)
    state: atomic.Atomic(u32) = .{};
    key: Key = .{};
    /// 1 once a row of one stack counts into this one.
    is_split: atomic.Atomic(u32) = .{};
    leaked_bytes: atomic.Atomic(u64) = .{};
    leaked_count: atomic.Atomic(u64) = .{};
    refused_count: atomic.Atomic(u64) = .{};
    open_count: atomic.Atomic(u64) = .{};
    overrun_count: atomic.Atomic(u64) = .{};
};

/// What tells rows apart, written once before the row is ready.
const Key := struct {
    owner: Owner = .arena;
    name: Name = .{};
    site: meta.Location = error.NOWHERE;
    stack: error.Stack = .{};
    /// The row of the same place that counts every stack together, 0 in that row itself.
    parent: u32 = 0;
};

const Key.hash := fn(key: *Key) -> u64 {
    let mut mixed: u64 = (u64.(key.site.line) << 32) | u64.(key.site.column);
    mixed = mix(mixed, (key.site.file.count << 8) | key.name.count);
    // The name a word at a time, the bytes past its count being zero.
    for word in 0 .. NAME_BYTES_MAX / 8 {
        mixed = mix(mixed, name_word(&key.name, word));
    }
    for index in 0 .. key.stack.count {
        mixed = mix(mixed, key.stack.frames[index]);
    }
    return mixed;
};

/// Eight bytes of a name as one number, the first in the lowest.
const name_word := fn(name: *Name, word: u64) -> u64 {
    let mut value: u64 = 0;
    memory.copy(meta.bytes_mut(&mut value)[0 .. 8], name.bytes[word * 8 .. word * 8 + 8]);
    return value;
};

/// One round of a multiplicative hash, whose good bits are the high ones, brought down for the next.
const mix := fn(mixed: u64, value: u64) -> u64 {
    let product := (mixed ^ value) *% 0x9E3779B97F4A7C15;
    return product ^ (product >> 32);
};

/// The numbers first, since they differ most often.
const Key.is_at := fn(key: *Key, owner: Owner, name: *Name, site: *meta.Location) -> b8 {
    return key.site.line == site.line
        and key.site.column == site.column
        and key.owner == owner
        and key.site.file == site.file
        and key.name == *name;
};

/// The row of a place, claimed when it is new. With a stack, the row of that stack, whose numbers its parent counts too.
const Ledger.row_of := fn(
    ledger: *Ledger,
    owner: Owner,
    name: *Name,
    site: *meta.Location,
    stack: *error.Stack,
) -> u32 {
    let parent := ledger.row_find(&.{ owner, name = *name, site = *site });
    if stack.count == 0 or parent == 0 {
        return parent;
    }
    let number := ledger.row_find(&.{ owner, name = *name, site = *site, stack = *stack, parent });
    if number != 0 {
        ledger.rows[parent].is_split.store(1, .relaxed);
    }
    return number;
};

const Ledger.row_find := fn(ledger: *Ledger, key: *Key) -> u32 {
    let mut number := convert.truncate(u32, key.hash() % ROWS_SEARCHED) + 1;
    for _ in 0 .. ROWS_SEARCHED {
        let row := &mut ledger.rows[number];
        let mut state := row.state.load(.acquire);
        if state == ROW_EMPTY {
            if ledger.rows_count.load(.relaxed) >= ROWS_FILLED_MAX {
                break;
            }
            // As a look, so that a simulated run cannot stop the thread between the two, whose key the others would wait
            // for without end.
            state = thread.looking(fn[ledger, row, key, number]() ledger.row_claim(row, number, key));
            if state == ROW_EMPTY {
                _ = ledger.rows_count.add(1, .relaxed);
                return number;
            }
        }
        // Another thread writes the key, which may be this one.
        while state != ROW_READY limit none {
            thread.yield();
            state = row.state.load(.acquire);
        }
        if row.key.is_at(key.owner, &key.name, &key.site) and row.key.stack == key.stack {
            return number;
        }
        number = if number == ROWS_SEARCHED { 1 } else { number + 1 };
    }
    _ = ledger.unplaced_count.add(1, .relaxed);
    return 0;
};

/// `Row.claim` of the row `number`, which also marks it in `claimed` once the row is ready, in the same look.
const Ledger.row_claim := fn(ledger: *Ledger, row: *mut Row, number: u32, key: *Key) -> u32 {
    let state := row.claim(key);
    if state == ROW_EMPTY {
        _ = ledger.claimed[number / 64].or(u64.(1) << (number % 64), .release);
    }
    return state;
};

/// The first row at or after `from` that was claimed, the rows of no place first among them: row 0 is always there.
const Ledger.row_claimed := fn(ledger: *Ledger, from: u32) -> ?u32 {
    if from >= ROWS_MAX {
        return .none;
    }
    let mut word := u64.(from / 64);
    let mut pending := ledger.claimed_word(word) & (u64.maximum << (from % 64));
    while pending == 0 limit none {
        word += 1;
        if word >= CLAIMED_WORDS {
            return .none;
        }
        pending = ledger.claimed_word(word);
    }
    return .some(convert.truncate(u32, word * 64 + bits.trailing_zeros(pending)));
};

const Ledger.claimed_word := fn(ledger: *Ledger, word: u64) -> u64 {
    let claimed := ledger.claimed[word].load(.acquire);
    return if word == 0 { claimed | 1 } else { claimed };
};

/// Makes an empty row the one of `key`, and returns the state it was found in.
const Row.claim := fn(row: *mut Row, key: *Key) -> u32 {
    switch row.state.compare_exchange(ROW_EMPTY, ROW_CLAIMED, .acquire_release, .acquire) {
        case .value(_): {
            row.key = *key;
            row.state.store(ROW_READY, .release);
            return ROW_EMPTY;
        };
        case .error(actual): { return actual; };
    }
};

/// What one event does to a row and to the row that counts its place whole.
const Change := struct {
    allocated_bytes: u64 = 0;
    allocated_count: u64 = 0;
    freed_bytes: u64 = 0;
    freed_count: u64 = 0;
    leaked_bytes: u64 = 0;
    leaked_count: u64 = 0;
    refused_count: u64 = 0;
    opened_count: u64 = 0;
    closed_count: u64 = 0;
    overrun_count: u64 = 0;
};

const Ledger.change := fn(ledger: *Ledger, number: u32, change: Change) {
    let parent := ledger.rows[number].key.parent;
    ledger.rows[number].change(&change);
    if parent != 0 {
        ledger.rows[parent].change(&change);
    }
};

const Row.change := fn(row: *Row, change: *Change) {
    if change.allocated_count > 0 or change.allocated_bytes > 0 {
        let live_bytes := row.live_bytes.add(change.allocated_bytes, .relaxed) + change.allocated_bytes;
        _ = row.live_count.add(change.allocated_count, .relaxed);
        _ = row.total_bytes.add(change.allocated_bytes, .relaxed);
        _ = row.total_count.add(change.allocated_count, .relaxed);
        let mut peak_bytes := row.peak_bytes.load(.relaxed);
        while live_bytes > peak_bytes limit none {
            switch row.peak_bytes.compare_exchange_weak(peak_bytes, live_bytes, .relaxed) {
                case .value(_): { break; };
                case .error(actual): { peak_bytes = actual; };
            }
        }
    }
    if change.freed_count > 0 or change.freed_bytes > 0 {
        _ = row.live_bytes.subtract(change.freed_bytes, .relaxed);
        _ = row.live_count.subtract(change.freed_count, .relaxed);
    }
    if change.leaked_count > 0 {
        _ = row.leaked_bytes.add(change.leaked_bytes, .relaxed);
        _ = row.leaked_count.add(change.leaked_count, .relaxed);
    }
    if change.refused_count > 0 {
        _ = row.refused_count.add(change.refused_count, .relaxed);
    }
    if change.opened_count > 0 {
        _ = row.open_count.add(change.opened_count, .relaxed);
    }
    if change.closed_count > 0 {
        _ = row.open_count.subtract(change.closed_count, .relaxed);
    }
    if change.overrun_count > 0 {
        _ = row.overrun_count.add(change.overrun_count, .relaxed);
    }
};

/// The row as values, `.none` where no place stands. Row 0 stands once something was counted in it.
const Ledger.tally := fn(ledger: *Ledger, number: u32) -> ?Tally {
    let row := &ledger.rows[number];
    if number > 0 and row.state.load(.acquire) != ROW_READY {
        return .none;
    }
    let tally: Tally = .{
        owner = row.key.owner,
        name = if number > 0 { row.key.name } else { Name.of("(other places)") },
        site = row.key.site,
        stack = row.key.stack,
        is_whole = row.key.parent == 0,
        is_split = row.is_split.load(.relaxed) != 0,
        live_bytes = row.live_bytes.load(.relaxed),
        live_count = row.live_count.load(.relaxed),
        peak_bytes = row.peak_bytes.load(.relaxed),
        total_bytes = row.total_bytes.load(.relaxed),
        total_count = row.total_count.load(.relaxed),
        leaked_bytes = row.leaked_bytes.load(.relaxed),
        leaked_count = row.leaked_count.load(.relaxed),
        refused_count = row.refused_count.load(.relaxed),
        open_count = row.open_count.load(.relaxed),
        overrun_count = row.overrun_count.load(.relaxed),
    };
    return if number > 0 or tally.total_count > 0 { .some(tally) } else { .none };
};

// READING IT

/// The places that come first in `order`, each with every stack that led there, written into `out`.
pub const Ledger.sites := fn(
    ledger: *Ledger,
    out: Slice(*mut Tally),
    order: Ranking = .live_bytes,
) -> Slice(*mut Tally) {
    let mut written: u64 = 0;
    let mut next: u32 = 0;
    while let .some(number) := ledger.row_claimed(next) limit iterations ROWS_MAX {
        next = number + 1;
        if let .some(tally) := ledger.tally(number) {
            if tally.is_whole and tally.by(order) > 0 {
                written = memory.ranked_insert(
                    out,
                    written,
                    tally,
                    fn[order](first, second) first.by(order) > second.by(order),
                );
            }
        }
    }
    return out[0 .. written];
};

pub const Totals := struct {
    live_bytes: u64 = 0;
    live_count: u64 = 0;
    total_bytes: u64 = 0;
    total_count: u64 = 0;
    leaked_bytes: u64 = 0;
    refused_count: u64 = 0;
    sites_count: u64 = 0;
    /// The allocations whose place found no row, which `total_count` holds too.
    unplaced_count: u64 = 0;
};

pub const Ledger.totals := fn(ledger: *Ledger) -> Totals {
    let mut totals: Totals = .{ unplaced_count = ledger.unplaced_count.load(.relaxed) };
    let mut next: u32 = 0;
    while let .some(number) := ledger.row_claimed(next) limit iterations ROWS_MAX {
        next = number + 1;
        if let .some(tally) := ledger.tally(number) {
            if not tally.is_whole {
                continue;
            }
            totals.live_bytes += tally.live_bytes;
            totals.live_count += tally.live_count;
            totals.total_bytes += tally.total_bytes;
            totals.total_count += tally.total_count;
            totals.leaked_bytes += tally.leaked_bytes;
            totals.refused_count += tally.refused_count;
            totals.sites_count += 1;
        }
    }
    return totals;
};

/// Records the totals as metrics. A program calls it once a frame or a request.
pub const Ledger.gauge := fn(ledger: *Ledger) {
    let totals := ledger.totals();
    log.gauge("allocation.live_bytes", totals.live_bytes);
    log.gauge("allocation.live_count", totals.live_count);
    log.gauge("allocation.total_bytes", totals.total_bytes);
    log.gauge("allocation.total_count", totals.total_count);
    log.gauge("allocation.refused_count", totals.refused_count);
};

/// Prints the first `count` places in `order` to standard error, `PRINTED_MAX` at most.
pub const Ledger.print := fn(ledger: *Ledger, count: u64 = 20, order: Ranking = .live_bytes) {
    if not IS_TRACKED {
        io.eprintln("allocations are not counted in this build");
        return;
    }
    let mut tallies: Tally[PRINTED_MAX] = .{};
    let shown := ledger.sites(tallies[0 .. math.min(count, PRINTED_MAX)], order);
    let totals := ledger.totals();
    io.eprintln(
        f"allocations: {Size.(totals.live_bytes)} live in {totals.live_count}, {shown.count} of {totals.sites_count} places",
    );
    io.eprintln("        live     count         peak        total     count  refused  place");
    for tally in shown {
        io.eprint(f"{Size.(tally.live_bytes):>12} {tally.live_count:>9} {Size.(tally.peak_bytes):>12} ");
        io.eprint(f"{Size.(tally.total_bytes):>12} {tally.total_count:>9} {tally.refused_count:>8}  ");
        io.eprintln(
            f"{tally.site.file}:{tally.site.line}:{tally.site.column} in {tally.owner_name()} {tally.name.view()}",
        );
    }
    if totals.unplaced_count > 0 {
        io.eprintln(f"{totals.unplaced_count} allocations came after {ROWS_FILLED_MAX} places were told apart");
    }
};

/// Bytes, printed in the largest unit they fill.
pub const Size := distinct u64;

pub const Size.format := fn(size: *Size, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    let bytes := u64.(*size);
    let mut unit: u64 = 1;
    let mut name := "B";
    unroll for larger in .{
        (memory.KIBIBYTE, "KiB"),
        (memory.MEBIBYTE, "MiB"),
        (memory.GIBIBYTE, "GiB"),
        (memory.TEBIBYTE, "TiB"),
    } {
        let (count, larger_name) := larger;
        if bytes >= count {
            unit = count;
            name = larger_name;
        }
    }
    if unit == 1 {
        return f"{bytes} B".format(out, options);
    }
    let share := convert.round_nearest(f64, bytes) / convert.round_nearest(f64, unit);
    return f"{share:.1} {name}".format(out, options);
};

// TWO POINTS IN TIME

/// Every row at one moment, for a comparison with a later one: the rows claimed then, in ascending order, so a snapshot
/// takes room for the places there are and not for all `ROWS_MAX`. A row claimed since stood at nothing.
pub const Snapshot := struct {
    /// The numbers of the claimed rows, ascending.
    numbers: Slice(*mut u32);
    /// `counts[index]` is the row `numbers[index]`.
    counts: Slice(*mut Counts);
};

const Counts := struct {
    live_bytes: u64 = 0;
    live_count: u64 = 0;
    total_bytes: u64 = 0;
    total_count: u64 = 0;
    leaked_bytes: u64 = 0;
    leaked_count: u64 = 0;
    open_count: u64 = 0;
    overrun_count: u64 = 0;
};

const Counts.of := fn(tally: *Tally) -> Counts {
    return .{
        live_bytes = tally.live_bytes,
        live_count = tally.live_count,
        total_bytes = tally.total_bytes,
        total_count = tally.total_count,
        leaked_bytes = tally.leaked_bytes,
        leaked_count = tally.leaked_count,
        open_count = tally.open_count,
        overrun_count = tally.overrun_count,
    };
};

/// Lives in `into`, whose own pushes are the last things the snapshot does not hold yet.
pub const Ledger.snapshot := fn(
    ledger: *Ledger,
    into: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Snapshot, arena.OutOfMemory) {
    // The pushes may claim a row or two of their own, so there is room for those. Rows that other threads claim while
    // the snapshot is read can outnumber that: it is then read again with room for every row there can be.
    let room := ledger.claimed_count() + SNAPSHOT_ROWS_SPARE;
    let first := ledger.snapshot_read(
        into.push_uninitialized(u32, room, site)!,
        into.push_uninitialized(Counts, room, site)!,
    );
    if first.is_whole {
        return first.snapshot;
    }
    let numbers := into.push_uninitialized(u32, ROWS_MAX, site)!;
    let counts := into.push_uninitialized(Counts, ROWS_MAX, site)!;
    return ledger.snapshot_read(numbers, counts).snapshot;
};

/// Rooms for rows beyond those claimed when a snapshot begins.
const SNAPSHOT_ROWS_SPARE: u64 = 16;

const SnapshotRead := struct {
    snapshot: Snapshot;
    /// False where more rows stood than `room` held, and the snapshot is cut short.
    is_whole: b8;
};

/// How many rows are claimed now.
const Ledger.claimed_count := fn(ledger: *Ledger) -> u64 {
    let mut count: u64 = 0;
    for word in 0 .. CLAIMED_WORDS {
        count += bits.count_ones(ledger.claimed_word(word));
    }
    return count;
};

/// The claimed rows, as many as `numbers` holds, written into the two runs.
const Ledger.snapshot_read := fn(
    ledger: *Ledger,
    numbers: Slice(*mut u32),
    counts: Slice(*mut Counts),
) -> SnapshotRead {
    let room := numbers.count;
    let mut written: u64 = 0;
    let mut is_whole := true;
    let mut next: u32 = 0;
    while let .some(number) := ledger.row_claimed(next) limit iterations ROWS_MAX {
        if written == room {
            is_whole = false;
            break;
        }
        next = number + 1;
        let mut held: Counts = .{};
        if let .some(tally) := ledger.tally(number) {
            held = Counts.of(&tally);
        }
        numbers[written] = number;
        counts[written] = held;
        written += 1;
    }
    return .{ snapshot = .{ numbers = numbers[0 .. written], counts = counts[0 .. written] }, is_whole };
};

/// What the row `number` held when the snapshot was taken, nothing where it was not claimed yet or there is no snapshot.
const Snapshot.at := fn(snapshot: ?*Snapshot, number: u32) -> Counts {
    let .some(taken) := snapshot else {
        return .{};
    };
    let mut low: u64 = 0;
    let mut high := taken.numbers.count;
    while low < high limit iterations ROWS_BISECTIONS_MAX {
        let middle := low + (high - low) / 2;
        if taken.numbers[middle] < number {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    if low < taken.numbers.count and taken.numbers[low] == number {
        return taken.counts[low];
    }
    return .{};
};

/// Halving the rows takes at most this many steps.
const ROWS_BISECTIONS_MAX: u64 = 64;

/// What one place came to hold between two snapshots.
pub const Growth := struct {
    /// As it is now.
    tally: Tally = .{};
    /// Below zero where it gave back more than it allocated.
    live_bytes: s64 = 0;
    live_count: s64 = 0;
    /// Everything it allocated in between, given back or not.
    total_bytes: u64 = 0;
    total_count: u64 = 0;
};

/// The places that came to hold the most more since `before`, up to `after` or to now, written into `out`. One that
/// only gave back is left out.
pub const Ledger.growth := fn(
    ledger: *Ledger,
    out: Slice(*mut Growth),
    before: *Snapshot,
    after: ?*Snapshot = .none,
) -> Slice(*mut Growth) {
    let mut written: u64 = 0;
    let mut next: u32 = 0;
    while let .some(number) := ledger.row_claimed(next) limit iterations ROWS_MAX {
        next = number + 1;
        let .some(tally) := ledger.tally(number) else {
            continue;
        };
        let first := Snapshot.at(.some(before), number);
        let last := if after is .some { Snapshot.at(after, number) } else { Counts.of(&tally) };
        let growth: Growth = .{
            tally,
            live_bytes = difference(last.live_bytes, first.live_bytes),
            live_count = difference(last.live_count, first.live_count),
            total_bytes = last.total_bytes - first.total_bytes,
            total_count = last.total_count - first.total_count,
        };
        if tally.is_whole and growth.live_bytes > 0 {
            written = memory.ranked_insert(
                out,
                written,
                growth,
                fn(first, second) first.live_bytes > second.live_bytes,
            );
        }
    }
    return out[0 .. written];
};

/// A program holds less than 2^63 bytes, so neither side leaves an `s64`.
const difference := fn(after: u64, before: u64) -> s64 {
    return convert.exact(s64, after) - convert.exact(s64, before);
};

/// Prints the first `count` places of `growth` to standard error, `PRINTED_MAX` at most.
pub const Ledger.growth_print := fn(ledger: *Ledger, count: u64, before: *Snapshot, after: ?*Snapshot = .none) {
    let mut grown: Growth[PRINTED_MAX] = .{};
    let shown := ledger.growth(grown[0 .. math.min(count, PRINTED_MAX)], before, after);
    io.eprintln(f"growth: {shown.count} places hold more than before");
    for growth in shown {
        let tally := &growth.tally;
        io.eprint(f"{Size.(convert.exact(u64, growth.live_bytes)):>12} more in {growth.live_count}, ");
        io.eprint(f"{Size.(tally.live_bytes)} now, {growth.total_count} allocations since  ");
        io.eprintln(
            f"{tally.site.file}:{tally.site.line}:{tally.site.column} in {tally.owner_name()} {tally.name.view()}",
        );
    }
};

// LEAKS

pub const LeakKind := enum u8 {
    /// Blocks of a heap that were never freed.
    unfreed;
    /// Arenas or heaps that were never destroyed.
    undestroyed;
    /// Arenas pushed past the bytes they may hold from one reset to the next.
    over_budget;
};

/// A finding of the leak check, R-318, with the place, and where the build keeps it the stack, that made it.
pub const Leak := struct {
    kind: LeakKind;
    /// Blocks, or arenas and heaps.
    count: u64;
    /// Of the blocks; 0 for the other kinds.
    bytes: u64;
    tally: Tally;
};

/// Walks what leaked since `since`, or since the program began, one for each stack that leaked.
pub const Ledger.leaks := fn(ledger: *Ledger, since: ?*Snapshot = .none) -> Leaks {
    return .{ ledger, since };
};

pub const Leaks := struct {
    ledger: *Ledger;
    since: ?*Snapshot;
    /// Each row is asked for each kind.
    step: u32 = 0;
    /// The row `step` stands in, read once for its three kinds.
    row: Tally = .{};
};

pub const Leaks.Item := Leak;

pub const Leaks.next := fn(leaks: *mut Leaks) -> ?Leak {
    while leaks.step < ROWS_MAX * 3 limit none {
        let number := leaks.step / 3;
        if leaks.step % 3 == 0 and not leaks.row_begin(number) {
            continue;
        }
        let kind: LeakKind = switch leaks.step % 3 {
            case 0: { .unfreed };
            case 1: { .undestroyed };
            case _: { .over_budget };
        };
        leaks.step += 1;
        let tally: *Tally = &leaks.row;
        let before := Snapshot.at(leaks.since, number);
        let held_count := tally.live_count + tally.leaked_count;
        let held_bytes := tally.live_bytes + tally.leaked_bytes;
        let (count, bytes) := switch kind {
            case .unfreed: {
                // What an arena holds goes with the arena, which is the leak.
                if tally.owner == .heap {
                    (
                        math.subtract_saturate(held_count, before.live_count + before.leaked_count),
                        math.subtract_saturate(held_bytes, before.live_bytes + before.leaked_bytes),
                    )
                } else {
                    (u64.(0), u64.(0))
                }
            };
            case .undestroyed: { (math.subtract_saturate(tally.open_count, before.open_count), u64.(0)) };
            case .over_budget: { (tally.overrun_count - before.overrun_count, u64.(0)) };
        };
        if count > 0 {
            return .some(.{ kind, count, bytes, tally = *tally });
        }
    }
    return .none;
};

/// Reads the row `number`, the first of its three steps, into `leaks.row`. Where no row of a place is there, or one that a
/// row of its stacks counts into, the steps of it are passed, and so are those of the rows that no one claimed.
const Leaks.row_begin := fn(leaks: *mut Leaks, number: u32) -> b8 {
    let .some(claimed) := leaks.ledger.row_claimed(number) else {
        leaks.step = ROWS_MAX * 3;
        return false;
    };
    if claimed != number {
        leaks.step = claimed * 3;
        return false;
    }
    let .some(tally) := leaks.ledger.tally(number) else {
        leaks.step += 3;
        return false;
    };
    if tally.is_split {
        leaks.step += 3;
        return false;
    }
    leaks.row = tally;
    return true;
};

/// Prints each leak with its stack to standard error, R-318, and returns how many there were.
pub const Ledger.leaks_print := fn(ledger: *Ledger, since: ?*Snapshot = .none) -> u64 {
    let mut leaks_count: u64 = 0;
    for leak in ledger.leaks(since) {
        leaks_count += 1;
        let tally := &leak.tally;
        let owner := tally.owner_name();
        let name := tally.name.view();
        switch leak.kind {
            case .unfreed: { io.eprintln(
                f"leak: {leak.bytes} bytes in {leak.count} blocks of {owner} {name} not freed",
            ); };
            case .undestroyed: { io.eprintln(f"leak: {owner} {name} not destroyed, {leak.count} made here"); };
            case .over_budget: { io.eprintln(f"leak: {owner} {name} pushed past its budget between two resets"); };
        }
        place_print(&tally.site, &tally.stack);
    }
    let unplaced_count := ledger.unplaced_count.load(.relaxed);
    if unplaced_count > 0 {
        io.eprintln(f"{unplaced_count} allocations have no place, so a leak among them is not listed");
    }
    return leaks_count;
};

/// The frames, the innermost first, or only the place where there are none.
const place_print := fn(site: *meta.Location, stack: *error.Stack) {
    if stack.count > 0 {
        stack.print();
    } else {
        io.eprintln(f"{site.file}:{site.line}:{site.column}");
    }
};

// OBSERVING AND REFUSING

pub const ActionKind := enum u8 {
    created;
    destroyed;
    allocated;
    freed;
    /// A `scope_end` or a `restore` gave back everything after a mark.
    rewound;
    reset;
    /// The arena or the heap was full, the system had no memory, or a fault was drawn.
    refused;
};

/// One thing an arena or a heap did.
pub const Action := struct {
    kind: ActionKind;
    owner: Owner;
    /// Holds until the observer returns.
    name: String;
    site: meta.Location;
    /// The first byte, 0 where the action has none.
    address: u64 = 0;
    /// Allocated, given back or asked for; the capacity of what is created.
    bytes: u64 = 0;
    /// How many allocations that is.
    count: u64 = 0;
};

/// What stands between a program and its allocations: `with context.allocating = &mut table { ... }`, R-224. A table
/// that wraps another in `inner` lets it see and refuse too.
@synchronizes
pub const Table := struct {
    /// Called after each action, in a build that counts them. What it allocates itself is counted and not observed.
    observer: ?fn(action: *Action) = .none;
    /// Which allocations are refused, in `test` and `fuzz`.
    fault: ?Fault = .none;
    /// How many allocations `fault` was asked about.
    asked_count: atomic.Atomic(u64) = .{};
    inner: ?*mut Table = .none;
};

/// Refuses an allocation as a full arena does. Each field left out stands for any.
pub const Fault := struct {
    /// Out of 1000 allocations and this many more, how many are refused, drawn from the seed as `std/sim`'s faults are.
    weight: u32 = 0;
    /// Refuses this one, counted from 0. A test that raises it until nothing is refused tries every failure there is.
    at: ?u64 = .none;
    /// Only of the arenas and heaps of this name.
    name: ?String = .none;
    /// Only from this file, and with `line` only from this line.
    file: ?String = .none;
    line: ?u32 = .none;
    /// In place of `weight` and `at`, and what it is asked with: a simulation draws from its own source, so the program's
    /// random numbers stay as they are.
    asks: ?fn(state: ?meta.Any, action: *Action) -> b8 = .none;
    state: ?meta.Any = .none;
};

const Table.is_refused := fn(table: *mut Table, action: *Action) -> b8 {
    let .some(fault) := table.fault else {
        return false;
    };
    let is_meant := fault.name.or(action.name) == action.name
        and fault.file.or(action.site.file) == action.site.file
        and fault.line.or(action.site.line) == action.site.line;
    if not is_meant {
        return false;
    }
    let number := table.asked_count.add(1, .relaxed);
    if let .some(asks) := fault.asks {
        return asks(fault.state, action);
    }
    if let .some(at) := fault.at {
        return number == at;
    }
    return fault.weight > 0 and random.within(1 ..= 1000 + fault.weight) <= fault.weight;
};

/// What the calling thread allocated so far. A trace span reads it as it opens and closes, R-134.
#context.Field.{ name = "allocated" }
pub const Thread := struct {
    bytes: Tracked(u64) = meta.default(Tracked(u64));
    count: Tracked(u64) = meta.default(Tracked(u64));
    /// Set while an observer runs.
    is_observed: Tracked(b8) = meta.default(Tracked(b8));
};

/// Tells every observer. `local` is `context.allocated`, whose type keeps this body out of a build without the count.
const observe := fn(local: *mut $L, action: *Action) {
    if local.is_observed {
        return;
    }
    local.is_observed = true;
    defer local.is_observed = false;
    let mut next: ?*mut Table = .some(context.allocating);
    while let .some(table) := next limit none {
        if let .some(observer) := table.observer {
            observer(action);
        }
        next = table.inner;
    }
};

const counted := fn(local: *mut $L, bytes: u64) {
    local.bytes += bytes;
    local.count += 1;
};

const act := fn(action: *Action) {
    if IS_TRACKED {
        observe(&mut context.allocated, action);
    }
};

const thread_count := fn(bytes: u64) {
    if IS_TRACKED {
        counted(&mut context.allocated, bytes);
    }
};

const stack_capture := fn() -> error.Stack {
    return if HAS_STACKS { error.Stack.capture() } else { .{} };
};

// THE LIST
//
// What `context.live` shows of an arena and a heap, in every build. A push, a free and a reset move only the numbers
// marked `measured_only`, which a build without the count shows as unknown.

const USED: u64 = 0;
const COMMITTED: u64 = 1;
const RESERVED: u64 = 2;
const RESIDENT: u64 = 3;
const REFUSED: u64 = 4;
const ALLOCATIONS: u64 = 5;
const RESETS: u64 = 6;
const GAPS: u64 = 7;
const BUDGET: u64 = 8;
const HANDOVERS: u64 = 9;
const LEFT_OPEN: u64 = 10;
const BLOCKS: u64 = 6;
const QUARANTINED: u64 = 7;

const ARENA: live.Kind = .{
    name = "arena",
    numbers = .{
        .{ name = "used", unit = .bytes, measured_only = not IS_TRACKED },
        .{ name = "committed", unit = .bytes },
        .{ name = "reserved", unit = .bytes },
        .{ name = "resident", unit = .bytes, is_sampled = true },
        .{ name = "refused" },
        .{ name = "pushes", measured_only = not IS_TRACKED },
        .{ name = "resets", measured_only = not IS_TRACKED },
        .{ name = "gaps", unit = .bytes, measured_only = not IS_TRACKED },
        .{ name = "budget", unit = .bytes, is_sampled = true },
        .{ name = "handovers", measured_only = not IS_TRACKED },
        // 1 where the arena may stay until the process ends.
        .{ name = "left open" },
    },
    sample = .some(arena_sample),
    is_reported_apart = true,
};

const HEAP: live.Kind = .{
    name = "heap",
    numbers = .{
        .{ name = "used", unit = .bytes, measured_only = not IS_TRACKED },
        .{ name = "committed", unit = .bytes },
        .{ name = "reserved", unit = .bytes },
        .{ name = "resident", unit = .bytes, is_sampled = true },
        .{ name = "refused" },
        .{ name = "allocations", measured_only = not IS_TRACKED },
        .{ name = "blocks", measured_only = not IS_TRACKED },
        .{ name = "quarantined", unit = .bytes, measured_only = not IS_TRACKED },
    },
    sample = .some(resident_read),
    is_reported_apart = true,
};

/// An arena without a budget has none to show.
const arena_sample := fn(key: u64, readings: Slice(*mut live.Reading)) {
    resident_read(key, readings);
    readings[BUDGET].is_known = readings[BUDGET].value > 0;
};

/// `key` is where the reservation starts, which stands until the object is closed.
const resident_read := fn(key: u64, readings: Slice(*mut live.Reading)) {
    switch page.resident_bytes(.{ start = raw.at(key), count = readings[RESERVED].value }) {
        case .value(bytes): { readings[RESIDENT].value = bytes; };
        case .error(_): { readings[RESIDENT].is_known = false; };
    }
};

pub const Made := struct {
    owner: Owner;
    name: String;
    capacity_bytes: u64;
    committed_bytes: u64 = 0;
    /// Of an arena.
    budget_bytes: ?u64 = .none;
    reserved: Slice(*u8);
    site: meta.Location;
};

/// The place of an arena or a heap in the registry that listed it. The default stands for one that is not listed.
pub const Listing := struct {
    registry: ?*live.Registry = .none;
    object: live.Object = .{};
};

pub const Listing.open := fn(made: *Made) -> Listing {
    let registry := context.live;
    let kind := switch made.owner {
        case .arena: { &ARENA };
        case .heap: { &HEAP };
    };
    let object := registry.open(kind, made.name, made.site, meta.address(made.reserved.start));
    registry.capacity_set(object, USED, made.capacity_bytes);
    registry.set(object, COMMITTED, made.committed_bytes);
    registry.set(object, RESERVED, made.reserved.count);
    if let .some(budget_bytes) := made.budget_bytes {
        registry.set(object, BUDGET, budget_bytes);
    }
    return .{ registry = .some(registry), object };
};

/// Before the memory goes, since a reader asks the system about it. A second close is kept as a double release.
pub const Listing.close := fn(listing: *Listing, site: meta.Location) {
    if let .some(registry) := listing.registry {
        registry.close(listing.object, site);
    }
};

/// As a look: an arena and a heap list this in the middle of a change, where their offsets do not fit each other yet, and
/// a simulated run may stop a thread for good wherever it gives a turn.
pub const Listing.committed := fn(listing: *Listing, bytes: u64) {
    thread.looking(fn[listing, bytes]() listing.set(COMMITTED, bytes));
};

pub const Listing.refused := fn(listing: *Listing) {
    listing.add(REFUSED, 1);
};

pub const Listing.leave_open := fn(listing: *Listing) {
    listing.set(LEFT_OPEN, 1);
};

/// Whether what `context.live` shows is an arena that `Arena.leave_open` was called on, and so no leak.
pub const is_left_open := fn(resource: *live.Resource) -> b8 {
    return resource.kind.name == ARENA.name and resource.readings[LEFT_OPEN].value != 0;
};

const Listing.set := fn(listing: *Listing, number: u64, value: u64) {
    if let .some(registry) := listing.registry {
        registry.set(listing.object, number, value);
    }
};

const Listing.add := fn(listing: *Listing, number: u64, count: u64) {
    if let .some(registry) := listing.registry {
        registry.add(listing.object, number, count);
    }
};

const Listing.subtract := fn(listing: *Listing, number: u64, count: u64) {
    if let .some(registry) := listing.registry {
        registry.subtract(listing.object, number, count);
    }
};

/// What the list knows that an arena or a heap does not keep itself, each `.none` where the build does not count it and
/// for what is not listed.
pub const Numbers := struct {
    peak_bytes: ?u64 = .none;
    allocations_count: ?u64 = .none;
    refused_count: ?u64 = .none;
    /// Of an arena.
    resets_count: ?u64 = .none;
    gaps_bytes: ?u64 = .none;
    handovers_count: ?u64 = .none;
};

pub const Listing.numbers := fn(listing: *Listing) -> Numbers {
    let .some(registry) := listing.registry else {
        return .{};
    };
    let .some(resource) := registry.read(listing.object) else {
        return .{};
    };
    let readings := &resource.readings;
    let is_arena := resource.kind.name == ARENA.name;
    let numbers: Numbers = .{
        peak_bytes = if IS_TRACKED { .some(readings[USED].peak) } else { .none },
        allocations_count = if IS_TRACKED { .some(readings[ALLOCATIONS].value) } else { .none },
        refused_count = .some(readings[REFUSED].value),
        resets_count = if IS_TRACKED and is_arena { .some(readings[RESETS].value) } else { .none },
        gaps_bytes = if IS_TRACKED and is_arena { .some(readings[GAPS].value) } else { .none },
        handovers_count = if IS_TRACKED and is_arena { .some(readings[HANDOVERS].value) } else { .none },
    };
    return numbers;
};

// WHAT ARENAS AND HEAPS CALL
//
// Each takes the tracking part of an arena or a heap as a generic parameter and is called behind `IS_TRACKED`, so in a
// build without the count, where that part is `void`, no body below is instantiated.

/// What an arena or a heap carries for the count.
pub const Record := struct {
    owner: Owner = .arena;
    name: Name = .{};
    /// `.none` for what was made before the context stood, until it is listed.
    ledger: ?*Ledger = .none;
    listing: Listing = .{};
    /// The row of the place that made it, and of the place that destroyed it.
    made: u32 = 0;
    destroyed: u32 = 0;
    /// Counts as closed already, by `left_open`.
    is_left_open: b8 = false;
};

/// Counts a new arena or heap, listed or not.
pub const opened := fn(record: *mut $R, made: *Made, listing: Listing) {
    let ledger := context.allocations;
    let name := Name.of(made.name);
    let number := ledger.row_of(made.owner, &name, &made.site, &stack_capture());
    ledger.change(number, .{ opened_count = 1 });
    *record = .{ owner = made.owner, name, ledger = .some(ledger), listing, made = number };
    act(
        &.{
            kind = .created,
            owner = made.owner,
            name = made.name,
            site = made.site,
            address = meta.address(made.reserved.start),
            bytes = made.capacity_bytes,
        },
    );
};

pub const closed := fn(record: *mut $R, site: meta.Location) {
    let .some(ledger) := record.ledger else {
        return;
    };
    if not record.is_left_open {
        ledger.change(record.made, .{ closed_count = 1 });
    }
    record.destroyed = ledger.row_of(record.owner, &record.name, &site, &stack_capture());
    record.report(.destroyed, site, 0, 0, 0);
};

/// Counts an arena as closed that stays until the process ends. Another thread may push into it meanwhile.
pub const left_open := fn(pushes: *mut $P) {
    let record := &mut pushes.record;
    let .some(ledger) := record.ledger else {
        return;
    };
    record.is_left_open = true;
    ledger.change(record.made, .{ closed_count = 1 });
};

/// Whether the two arenas are counted in different ledgers, one that is not counted having none.
pub const is_counted_apart := fn(pushes: *$P, other: *$P) -> b8 {
    let (.some(ledger), .some(other_ledger)) := (pushes.record.ledger, other.record.ledger) else {
        return pushes.record.ledger is .some(_) or other.record.ledger is .some(_);
    };
    return not meta.same(ledger, other_ledger);
};

/// Counts all that the arena holds as given back and the arena as destroyed, and lets go of the ledger and of its place
/// in the list, for one that outlives both. What it holds stays readable, and nothing of it is counted any more.
pub const forgotten := fn(pushes: *mut $P, site: meta.Location) {
    pushes.rewind(0, &.{});
    closed(&mut pushes.record, site);
    pushes.record.ledger = .none;
    pushes.record.listing = .{};
    left(pushes);
};

/// Prints both releases of what is released a second time, R-318, before the trap says so.
pub const closed_twice := fn(part: *$R, site: meta.Location) {
    let record := record_of(part);
    record.double_release(record.destroyed, site);
};

const record_of := fn(record: *Record) -> *Record {
    return record;
};

const record_of := fn(pushes: *Pushes) -> *Record {
    return &pushes.record;
};

/// `first` is the row of the release before this one.
const Record.double_release := fn(record: *Record, first: u32, site: meta.Location) {
    let .some(ledger) := record.ledger else {
        return;
    };
    let owner := switch record.owner {
        case .arena: { "arena" };
        case .heap: { "heap" };
    };
    io.eprintln(f"double release: {owner} {record.name.view()}, first released at");
    // Row 0 counts the places that found no row, and no one place.
    if first != 0 and let .some(tally) := ledger.tally(first) {
        place_print(&tally.site, &tally.stack);
    } else {
        io.eprintln("a place that was not kept");
    }
    io.eprintln("and again at");
    place_print(&site, &stack_capture());
};

const Record.report := fn(
    record: *Record,
    kind: ActionKind,
    site: meta.Location,
    address: u64,
    bytes: u64,
    count: u64,
) {
    act(&.{ kind, owner = record.owner, name = record.name.view(), site, address, bytes, count });
};

/// Whether a fault refuses an allocation of `bytes`, or the creation of an arena or a heap with that capacity.
pub const is_refused := fn(owner: Owner, name: String, bytes: u64, site: meta.Location) -> b8 {
    let action: Action = .{ kind = .refused, owner, name, site, bytes };
    let mut next: ?*mut Table = .some(context.allocating);
    while let .some(table) := next limit none {
        if table.is_refused(&action) {
            return true;
        }
        next = table.inner;
    }
    return false;
};

/// The same for one that stands, which is never refused before the context does.
pub const is_refused_in := fn(part: *$R, bytes: u64, site: meta.Location) -> b8 {
    let record := record_of(part);
    return record.ledger is .some and is_refused(record.owner, record.name.view(), bytes, site);
};

/// An allocation that failed, whatever refused it.
pub const refused := fn(part: *$R, bytes: u64, site: meta.Location) {
    let record := record_of(part);
    let .some(ledger) := record.ledger else {
        return;
    };
    ledger.change(ledger.row_of(record.owner, &record.name, &site, &.{}), .{ refused_count = 1 });
    record.report(.refused, site, 0, bytes, 1);
};

/// A creation that failed, which leaves no record.
pub const creation_refused := fn(owner: Owner, name: String, bytes: u64, site: meta.Location) {
    let ledger := context.allocations;
    let number := ledger.row_of(owner, &Name.of(name), &site, &.{});
    ledger.change(number, .{ refused_count = 1 });
    act(&.{ kind = .refused, owner, name, site, bytes, count = 1 });
};

// ARENAS

/// What an arena carries beside its record. It gives its bytes back many at a time, so it remembers whose they are: the
/// runs of pushes that came from one place, in the order they stand.
pub const Pushes := struct {
    record: Record = .{};
    /// Where the runs stand, `.none` only before `pushes_create`.
    reservation: ?page.Reservation = .none;
    committed_bytes: u64 = 0;
    runs_count: u64 = 0;
    gaps_bytes: u64 = 0;
    budget_bytes: u64 = u64.maximum;
    overrun: ?Overrun = .none;
    /// Whether the arena is listed and not counted: its runs all stand for row 0, and only its listing reads them.
    is_uncounted: b8 = false;
    is_one_thread: b8 = false;
    /// The thread that changes the arena now, 0 for none: its `own_number` in the low half, and in the high one the
    /// `changes_epoch` it began in.
    changer: atomic.Atomic(u64) = .{};
    /// The `own_number` of the last thread that pushed, 0 for none, and the index it ran with, for messages.
    pusher: u32 = 0;
    pusher_index: u32 = 0;
};

/// The first push that took an arena past its budget.
pub const Overrun := struct {
    used_bytes: u64;
    budget_bytes: u64;
    site: meta.Location;
    stack: error.Stack;
};

const Run := struct {
    /// The arena's live bytes after its last push. The run before it ends where it begins.
    end_bytes: u64;
    row: u32;
    count: u32;
};

/// What an arena's mark holds beside its two offsets.
pub const Place := struct {
    runs_count: u64 = 0;
    /// The pushes of the last run, which may go on after the mark.
    run_pushes_count: u32 = 0;
    gaps_bytes: u64 = 0;
};

/// Room for the runs, of an arena not listed yet. False when the system refuses it.
pub const pushes_create := fn(pushes: *mut $P, budget_bytes: ?u64, is_one_thread: b8) -> b8 {
    let .value(reservation) := page.reserve(RUNS_MAX * meta.size_of(Run)) else {
        return false;
    };
    let .some(committed_bytes) := raw.commit(&reservation, 0, meta.size_of(Run)) else {
        let mut unused := reservation;
        unused.release();
        return false;
    };
    *pushes = .{
        reservation = .some(reservation),
        committed_bytes,
        budget_bytes = budget_bytes.or(u64.maximum),
        is_one_thread,
    };
    return true;
};

/// Counts the arena, and what was pushed before for `made.site`. One that is counted already is only listed.
pub const pushes_open := fn(pushes: *mut $P, made: *Made, used_bytes: u64, listing: Listing) {
    if pushes.record.ledger is .some {
        pushes.record.listing = listing;
        listing.set(USED, used_bytes);
        listing.set(GAPS, pushes.gaps_bytes);
        return;
    }
    opened(&mut pushes.record, made, listing);
    if used_bytes > 0 {
        pushes.push(used_bytes, used_bytes, meta.address(made.reserved.start), made.site);
    }
};

/// Lists the arena without counting it, for `Arena.list_uncounted`.
pub const pushes_open_uncounted := fn(pushes: *mut $P, made: *Made, used_bytes: u64, listing: Listing) {
    pushes.record = .{ owner = made.owner, name = Name.of(made.name), listing };
    pushes.is_uncounted = true;
    if used_bytes > 0 {
        pushes.push(used_bytes, used_bytes, meta.address(made.reserved.start), made.site);
    }
};

/// The system's id of the calling thread and one more, so that 0 is no thread. A thread that C started shares its index
/// with the main thread, and a crash report names its stacks by the id.
///
/// Two limits. In a simulation, and where the system has no slot left for the records of `std/thread`, a function
/// that C calls through `c.callback` counts as the thread whose record is in the context it was given, main or the
/// one that ran it first, whichever thread C calls it on, and a change of an arena there goes unnoticed. And the
/// system gives the id of a thread that ended to a later one, Windows within moments, which then counts as the one
/// before, and by chance only in one of two runs of the same seed.
const own_number := fn() -> u32 {
    return convert.exact(u32, thread.own_id()) + 1;
};

/// Takes the arena for a change by the calling thread, and says whether `left` has to end it. Relaxed, so that the race
/// detector, R-297, takes it for no synchronization and still finds the race where the two changes miss each other.
///
/// A trap that a boundary takes, R-334, runs no `defer`, and a simulated run that ends stops its threads where they are.
/// So a change that began before the last `changes_forget` may be one that nobody will end, and counts for none.
pub const entered := fn(pushes: *mut $P, site: meta.Location) -> b8 {
    if pushes.record.ledger is .none {
        return false;
    }
    let epoch := u64.(context.crashing.changes_epoch.load(.relaxed));
    let own := (epoch << 32) | u64.(own_number());
    let found := pushes.changer.exchange(own, .relaxed);
    if found == 0 or found >> 32 != epoch {
        return true;
    }
    if found != own {
        let name := pushes.record.name.view();
        let other := convert.truncate(u32, found) - 1;
        let index := context.thread.index;
        let id := own_number() - 1;
        if let .some(other_index) := thread.index_of(other) {
            io.eprintln(
                f"race: thread {other_index}, system id {other}, was changing arena {name} when thread {index}, system id {id}, did, at",
            );
        } else {
            io.eprintln(
                f"race: a thread of C, system id {other}, was changing arena {name} when thread {index}, system id {id}, did, at",
            );
        }
        place_print(&site, &stack_capture());
        meta.trap(.memory, "two threads changed one arena at once");
    }
    return false;
};

pub const left := fn(pushes: *mut $P) {
    pushes.changer.store(0, .relaxed);
};

/// Lets every change of an arena that has begun count for none, once some will never end: a boundary took a trap, or a
/// simulated run ended with threads still in it.
pub const changes_forget := fn() {
    // As a look, since the simulated schedule may have ended and has no turn to give.
    thread.looking(fn() { _ = context.crashing.changes_epoch.add(1, .relaxed); });
};

/// The next thread that pushes is no other one, since the arena was made for it.
pub const pusher_forget := fn(pushes: *mut $P) {
    pushes.pusher = 0;
};

pub const pushes_close := fn(pushes: *mut $P, site: meta.Location) {
    pushes.rewind(0, &.{});
    closed(&mut pushes.record, site);
    if let .some(reservation) := &mut pushes.reservation {
        reservation.release();
    }
};

/// Counts one push of `size_bytes`, after which `used_bytes` of the arena are live.
pub const pushed := fn(pushes: *mut $P, used_bytes: u64, size_bytes: u64, address: u64, site: meta.Location) {
    if pushes.record.ledger is .some or pushes.is_uncounted {
        pushes.push(used_bytes, size_bytes, address, site);
    }
};

const Pushes.push := fn(pushes: *mut Pushes, used_bytes: u64, size_bytes: u64, address: u64, site: meta.Location) {
    let record := &pushes.record;
    let before_bytes := pushes.end_bytes();
    if used_bytes == before_bytes {
        return;
    }
    let pusher := own_number();
    if before_bytes > 0 and pushes.pusher != 0 and pushes.pusher != pusher {
        record.listing.add(HANDOVERS, 1);
    }
    pushes.pusher = pusher;
    pushes.pusher_index = context.thread.index;
    pushes.gaps_bytes += used_bytes - before_bytes - size_bytes;
    record.listing.set(USED, used_bytes);
    if used_bytes - before_bytes != size_bytes {
        record.listing.set(GAPS, pushes.gaps_bytes);
    }
    record.listing.add(ALLOCATIONS, 1);
    let .some(ledger) := record.ledger else {
        pushes.run_add(pushes.run_ready(0), used_bytes);
        return;
    };

    // The place of one of the last two pushes is most often the place of this one: a loop that alternates two places
    // finds both here.
    let mut row: u32 = 0;
    for back in 1 ..= math.min(pushes.runs_count, 2) {
        let recent := pushes.run(pushes.runs_count - back).row;
        if recent != 0 and ledger.rows[recent].key.is_at(.arena, &record.name, &site) {
            row = recent;
            break;
        }
    }
    if row == 0 {
        row = ledger.row_of(.arena, &record.name, &site, &.{});
    }
    row = pushes.run_ready(row);
    // The ledger first, and in `rewind` last: a thread that a simulated run stops in between leaves it with bytes too
    // many, never with fewer than the runs give back later, which would count below zero.
    ledger.change(row, .{ allocated_bytes = used_bytes - before_bytes, allocated_count = 1 });
    pushes.run_add(row, used_bytes);
    thread_count(size_bytes);

    if used_bytes > pushes.budget_bytes and pushes.overrun is .none {
        pushes.overran(ledger, used_bytes, site);
    }
    record.report(.allocated, site, address, size_bytes, 1);
};

/// Traps where only one thread may push and this is another, before the push has changed anything. An arena that is empty
/// is anyone's.
pub const pusher_check := fn(pushes: *$P, site: meta.Location) {
    let last := pushes.pusher;
    let is_meant := pushes.is_one_thread and not pushes.is_uncounted and pushes.end_bytes() > 0;
    if not is_meant or last == 0 or last == own_number() {
        return;
    }
    let name := pushes.record.name.view();
    io.eprintln(
        f"thread {context.thread.index}, system id {own_number() - 1}, pushes into arena {name}, into which only thread {pushes.pusher_index}, system id {last - 1}, may, at",
    );
    place_print(&site, &stack_capture());
    if let .some(ledger) := pushes.record.ledger {
        if let .some(tally) := ledger.tally(pushes.run(pushes.runs_count - 1).row) {
            io.eprintln("and that thread pushed last at");
            place_print(&tally.site, &tally.stack);
        }
    }
    meta.trap(.memory, "a push into another thread's arena");
};

const Pushes.overran := fn(pushes: *mut Pushes, ledger: *Ledger, used_bytes: u64, site: meta.Location) {
    let stack := stack_capture();
    let budget_bytes := pushes.budget_bytes;
    pushes.overrun = .some(.{ used_bytes, budget_bytes, site, stack });
    let name := &pushes.record.name;
    ledger.change(ledger.row_of(.arena, name, &site, &stack), .{ overrun_count = 1 });
    log.warn("an arena went past its budget", .{ arena = name.view(), used_bytes, budget_bytes, site });
};

/// Makes room for a push of the row `wanted`, and returns the row it counts for: 0 where no room is left for another run.
const Pushes.run_ready := fn(pushes: *mut Pushes, wanted: u32) -> u32 {
    if pushes.is_run_of(wanted) {
        return wanted;
    }
    // The last place is kept for the run that stands for all the rest.
    let needed_bytes := (pushes.runs_count + 2) * meta.size_of(Run);
    if needed_bytes <= pushes.room().bytes.count {
        if let .some(committed_bytes) := raw.commit(pushes.room(), pushes.committed_bytes, needed_bytes) {
            pushes.committed_bytes = committed_bytes;
        }
    }
    return if needed_bytes <= pushes.committed_bytes { wanted } else { 0 };
};

/// Extends the last run or begins one, for the row that `run_ready` returned.
const Pushes.run_add := fn(pushes: *mut Pushes, row: u32, end_bytes: u64) {
    if pushes.is_run_of(row) {
        pushes.run_extend(end_bytes);
        return;
    }
    *pushes.run(pushes.runs_count) = .{ end_bytes, row, count = 1 };
    pushes.runs_count += 1;
};

const Pushes.is_run_of := fn(pushes: *Pushes, row: u32) -> b8 {
    return pushes.runs_count > 0 and pushes.run(pushes.runs_count - 1).row == row;
};

const Pushes.run_extend := fn(pushes: *mut Pushes, end_bytes: u64) {
    let last := pushes.run(pushes.runs_count - 1);
    last.end_bytes = end_bytes;
    last.count = math.add_saturate(last.count, 1);
};

const Pushes.run := fn(pushes: *Pushes, index: u64) -> *mut Run {
    return meta.element(raw.typed(Run, pushes.room().bytes.start), index);
};

const Pushes.room := fn(pushes: *Pushes) -> *page.Reservation {
    let .some(reservation) := &pushes.reservation else {
        unreachable;
    };
    return reservation;
};

const Pushes.end_bytes := fn(pushes: *Pushes) -> u64 {
    return if pushes.runs_count > 0 { pushes.run(pushes.runs_count - 1).end_bytes } else { 0 };
};

/// Gives back every push after `place`, where `used_bytes` were live, each for its own place, and returns how many.
const Pushes.rewind := fn(pushes: *mut Pushes, used_bytes: u64, place: *Place) -> u64 {
    let mut given_count: u64 = 0;
    while pushes.runs_count > place.runs_count limit none {
        let last := pushes.run(pushes.runs_count - 1);
        pushes.runs_count -= 1;
        let start_bytes := pushes.end_bytes();
        let freed_bytes := last.end_bytes - start_bytes;
        pushes.given(last.row, freed_bytes, last.count);
        given_count += last.count;
    }
    if pushes.end_bytes() > used_bytes {
        // The mark stands inside the last run.
        let last := pushes.run(pushes.runs_count - 1);
        let freed_bytes := last.end_bytes - used_bytes;
        let freed_count := last.count - place.run_pushes_count;
        last.end_bytes = used_bytes;
        last.count = place.run_pushes_count;
        pushes.given(last.row, freed_bytes, freed_count);
        given_count += freed_count;
    }
    pushes.gaps_bytes = place.gaps_bytes;
    pushes.record.listing.set(USED, used_bytes);
    pushes.record.listing.set(GAPS, place.gaps_bytes);
    return given_count;
};

const Pushes.given := fn(pushes: *Pushes, row: u32, freed_bytes: u64, freed_count: u64) {
    if let .some(ledger) := pushes.record.ledger {
        ledger.change(row, .{ freed_bytes, freed_count });
    }
};

pub const place_read := fn(pushes: *$P, place: *mut $Q) {
    *place = .{
        runs_count = pushes.runs_count,
        run_pushes_count = if pushes.runs_count > 0 { pushes.run(pushes.runs_count - 1).count } else { 0 },
        gaps_bytes = pushes.gaps_bytes,
    };
};

/// `scope_end`, or `reset` where `place` is the arena's beginning.
pub const rewound := fn(pushes: *mut $P, kind: ActionKind, used_bytes: u64, place: *$Q, site: meta.Location) {
    if pushes.record.ledger is .none and not pushes.is_uncounted {
        return;
    }
    let given_bytes := math.subtract_saturate(pushes.end_bytes(), used_bytes);
    // As a look, so that a simulated run cannot stop the thread with runs past what the arena holds by now, which the
    // next push would count on from.
    let given_count := thread.looking(fn[pushes, used_bytes, place]() pushes.rewind(used_bytes, place));
    if kind == .reset {
        pushes.record.listing.add(RESETS, 1);
    }
    if not pushes.is_uncounted {
        pushes.record.report(kind, site, 0, given_bytes, given_count);
    }
};

/// Everything given back, and the bytes of a snapshot put in its place, which count as one push from `site`.
pub const restored := fn(pushes: *mut $P, used_bytes: u64, address: u64, site: meta.Location) {
    rewound(pushes, .rewound, 0, &Place.{}, site);
    pushed(pushes, used_bytes, used_bytes, address, site);
};

pub const overrun_of := fn(pushes: *$P) -> ?Overrun {
    return pushes.overrun;
};

// HEAPS

/// Counts one block and returns the row its header keeps.
pub const block_allocated := fn(
    record: *$R,
    block_bytes: u64,
    size_bytes: u64,
    address: u64,
    site: meta.Location,
) -> u32 {
    let .some(ledger) := record.ledger else {
        return 0;
    };
    let row := ledger.row_of(.heap, &record.name, &site, &stack_capture());
    ledger.change(row, .{ allocated_bytes = block_bytes, allocated_count = 1 });
    thread_count(size_bytes);
    record.listing.add(USED, block_bytes);
    record.listing.add(BLOCKS, 1);
    record.listing.add(ALLOCATIONS, 1);
    record.report(.allocated, site, address, size_bytes, 1);
    return row;
};

/// Counts a freed block of the place in `row`, and returns the row of the place that freed it, which the header keeps for
/// the report of a second free.
pub const block_freed := fn(
    record: *$R,
    row: u32,
    block_bytes: u64,
    size_bytes: u64,
    address: u64,
    site: meta.Location,
) -> u32 {
    let .some(ledger) := record.ledger else {
        return 0;
    };
    ledger.change(row, .{ freed_bytes = block_bytes, freed_count = 1 });
    record.listing.subtract(USED, block_bytes);
    record.listing.subtract(BLOCKS, 1);
    record.report(.freed, site, address, size_bytes, 1);
    return ledger.row_of(.heap, &record.name, &site, &stack_capture());
};

pub const block_freed_twice := fn(record: *$R, first: u32, site: meta.Location) {
    record.double_release(first, site);
};

/// A block still live when its heap goes.
pub const block_leaked := fn(record: *$R, row: u32, block_bytes: u64) {
    if let .some(ledger) := record.ledger {
        ledger.change(
            row,
            .{ freed_bytes = block_bytes, freed_count = 1, leaked_bytes = block_bytes, leaked_count = 1 },
        );
    }
};

pub const quarantined := fn(record: *$R, bytes: u64) {
    record.listing.set(QUARANTINED, bytes);
};
