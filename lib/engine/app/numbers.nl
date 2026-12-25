//! What the frames cost: a ring of the last ones for a graph, and what a whole run came to.
scope numbers;

const arena := scope "std/arena";
const convert := scope "std/convert";
const log := scope "std/log";
const math := scope "std/math";
const process := scope "std/process";
const schedule := scope "engine/app/schedule";
const slice := scope "std/slice";
const time := scope "std/time";

pub const FRAMES_KEPT: u64 = 1024;
/// The first frames compile pipelines and fill caches, and say nothing of the rest.
const FRAMES_WARMING: u64 = 60;
const SYSTEMS_REPORTED: u64 = 8;

pub const FrameNumbers := struct {
    number: u64 = 0;
    /// From the start of the frame before to the start of this one.
    interval: time.Duration = .{};
    /// What the frame did before it slept.
    work: time.Duration = .{};
    /// The parts of `work`: hearing the events, the ticks, and everything that draws.
    events: time.Duration = .{};
    ticks: time.Duration = .{};
    draw: time.Duration = .{};
    slept: time.Duration = .{};
    tick_count: u32 = 0;
    /// Simulated time given up because the machine was too slow.
    dropped: time.Duration = .{};
    /// The most `context.temporary` held.
    memory_bytes: u64 = 0;
};

/// The last `FRAMES_KEPT`, the oldest first.
pub const frames := fn(memory: *mut arena.Arena) -> Result(Slice(*FrameNumbers), arena.OutOfMemory) {
    let ring := context.app.ring;
    let count := math.min(context.app.ring_count, ring.count);
    let copied := memory.push_uninitialized(FrameNumbers, count)!;
    for index in 0 .. count {
        copied[index] = ring[(context.app.ring_count - count + index) % ring.count];
    }
    return copied;
};

/// `app.frame_end` calls it.
pub const keep := fn(numbers: FrameNumbers) {
    let ring := context.app.ring;
    if ring.count > 0 {
        ring[context.app.ring_count % ring.count] = numbers;
        context.app.ring_count += 1;
    }
};

pub const Spread := struct {
    mean: time.Duration = .{};
    median: time.Duration = .{};
    /// Which 99 of 100 frames stay below.
    high: time.Duration = .{};
    worst: time.Duration = .{};
};

pub const Summary := struct {
    /// How many frames it is over: those kept, without the first ones of a run.
    frames: u64 = 0;
    interval: Spread = .{};
    work: Spread = .{};
    dropped: time.Duration = .{};
};

pub const summary := fn() -> Summary {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let .value(kept) := frames(memory) else {
        return .{};
    };
    let mut intervals := time.Duration[].create(memory);
    let mut works := time.Duration[].create(memory);
    if intervals.reserve(kept.count) is .error(_) or works.reserve(kept.count) is .error(_) {
        return .{};
    }
    let mut told: Summary = .{};
    for one in kept {
        if one.number <= FRAMES_WARMING and context.app.ring_count > FRAMES_WARMING {
            continue;
        }
        if intervals.push(one.interval) is .error(_) or works.push(one.work) is .error(_) {
            return .{};
        }
        told.dropped = told.dropped + one.dropped;
    }
    told.frames = intervals.items.count;
    told.interval = spread_of(intervals.items, memory);
    told.work = spread_of(works.items, memory);
    return told;
};

const spread_of := fn(values: Slice(*mut time.Duration), memory: *mut arena.Arena) -> Spread {
    if values.count == 0 {
        return .{};
    }
    slice.sort(values, .some(arena.scratch(memory)));
    let mut sum: s64 = 0;
    for value in values {
        sum += value.count;
    }
    return .{
        mean = time.nanoseconds(sum / convert.exact(s64, values.count)),
        median = values[values.count / 2],
        high = values[math.min(values.count * 99 / 100, values.count - 1)],
        worst = values[values.count - 1],
    };
};

/// What a run of a stated length says at its end, as a bench or a build machine reads it.
pub const report := fn() {
    let told := summary();
    if told.frames == 0 {
        return;
    }
    log.info(
        "run: frames",
        .{ frames = told.frames, interval = told.interval, work = told.work, dropped = told.dropped },
    );
    if let .value(used) := process.usage(context.environment.process_id) {
        log.info(
            "run: memory",
            .{ resident_bytes = used.resident_bytes, resident_bytes_max = used.resident_bytes_max },
        );
    }
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let rows := schedule.systems();
    let mut order := u64[].create(memory);
    let mut all: s64 = 0;
    for index in 0 .. rows.count {
        if rows[index].tag.phase.is_opening() or rows[index].total.count == 0 {
            continue;
        }
        if order.push(index) is .error(_) {
            return;
        }
        all += rows[index].total.count;
    }
    slice.sort_by(
        order.items,
        fn[rows](left, right) rows[*left].total > rows[*right].total,
        .some(arena.scratch(memory)),
    );
    for index in order.items[0 .. math.min(order.items.count, SYSTEMS_REPORTED)] {
        let row := &rows[*index];
        let share := convert.round_nearest(f64, row.total.count) / convert.round_nearest(f64, all);
        log.info(
            "run: system",
            .{ system = row.name, share_percent = share * 100.0, total = row.total, worst = row.worst_frame },
        );
    }
};
