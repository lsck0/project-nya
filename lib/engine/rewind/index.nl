//! A world's past. Going back restores a copy and runs the ticks after it again from the inputs they had, which costs
//! little memory because a tick depends on nothing but its inputs. Whether that held is checked: every tick left a
//! digest, and a tick that comes out different is named, with the fields that differ.
//!
//! | what | keeps | for |
//! |---|---|---|
//! | `History` | a world, what stands beside it and each tick's input | time travel, a recorded bug, a replay |
//! | `Trail` | a few entities, every tick | a client that predicted wrong |
//! | `Poses` | where every entity stood, a few seconds | a host that judges a shot by what the shooter saw |
//!
//! ```nya
//! let mut past := rewind.History(Monster, Rest, Input).create(memory, &monsters, &mut rest, .{})!;
//! // In a system of the game's clock, once for each of its steps:
//! let tick := past.cursor + 1;
//! monsters_step(&mut monsters, &mut rest, tick, &input);
//! past.capture(&monsters, &mut rest, tick, input);
//! // Three seconds back, and on from there:
//! past.seek(&mut monsters, &mut rest, past.cursor - 180, monsters_step)!;
//! past.resume();
//! ```
//!
//! Handles and pointers into the world stay good over a reload of code. The copies hold data alone, so a history
//! survives one too, and an input that ran through old code runs again through the new: a fix is tried on the very
//! ticks that went wrong. A reload that changes a field of an entity or of a part is no such patch: it runs `main`
//! again, and no copy in the old layout is ever read in the new one, R-029.
scope rewind;

const app := scope "engine/app";
const arena := scope "std/arena";
const copies := scope "engine/rewind/kept";
const error := scope "std/error";
const hash := scope "std/hash";
const io := scope "std/io";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";
const value := scope "engine/world/value";
const world := scope "engine/world";

pub const .{ Kept } := scope "engine/rewind/kept";
pub const .{ Poses, PosesOptions, View, ViewError } := scope "engine/rewind/poses";
pub const .{ Trail } := scope "engine/rewind/trail";
pub const .{ Player, Mode, Marker, MarkerKind, MARKERS_KEPT } := scope "engine/rewind/player";
pub const .{ Recording, RecordingError, Replayed } := scope "engine/rewind/recording";

pub const Options := struct {
    name: String = "history";
    /// The newest ticks that have a copy each, so going to one of them runs nothing.
    recent: u32 = 64;
    /// Before them a copy stands every so many ticks, which is also the most a `seek` runs again.
    keyframe_every: u32 = 120;
    keyframes: u32 = 64;
    /// Keeps each tick's digest and checks a tick run again against it. It costs one pass over the world a tick.
    has_digests: b8 = true;
    /// A digest is taken on the ticks that are a multiple of this, so it costs one pass over the world in so many ticks.
    /// A tick that comes out different is then named by the first digest that shows it, which may be up to this many
    /// ticks after the first that ran differently. With 1 it is the tick itself.
    digest_every: u32 = 1;
};

const Moment := struct(E: type, Rest: type) {
    tick: u64;
    /// False once a copy into it has failed, whatever parts of it went well.
    is_held: b8 = false;
    world: world.Snapshot(E);
    rest: copies.CopyOf(Rest);
};

/// One tick as it ran.
pub const Record := struct(Input: type) {
    tick: u64 = 0;
    /// The step of the game's clock that ran it, 0 outside of any. After a `resume` the ticks count on from the past,
    /// and the steps never go back.
    step: u64 = 0;
    input: Input;
    /// The world's and all parts' after the tick, 0 without `has_digests` and on a tick that has none, `digest_every`.
    digest: u64 = 0;
};

const TICKS: u64 = 0;
const KEYFRAMES: u64 = 1;
const COPIES_BYTES: u64 = 2;
const SOUGHT: u64 = 3;
const RUN_AGAIN: u64 = 4;
const DIVERGED: u64 = 5;
const FAILED: u64 = 6;

const HISTORY: live.Kind = .{
    name = "rewind history",
    numbers = .{
        .{ name = "ticks", bound = .overwrites },
        .{ name = "keyframes", bound = .overwrites },
        .{ name = "newest copy", unit = .bytes },
        .{ name = "seeks" },
        .{ name = "ticks run again" },
        .{ name = "ticks that came out different" },
        .{ name = "copies that failed" },
    },
    states = .{ "live", "in the past" },
};

/// `E` is the world's entity, `Rest` what else a tick reads and writes, each field plain or a `Kept`, and `Input`
/// everything a tick is told: the players' commands, a debug console's line. A generator belongs in `Rest` as its
/// `random.State`, or is made anew each tick as a child by the tick's number.
pub const History := struct(E: type, Rest: type, Input: type) {
    options: Options;
    object: live.Object;
    recent: Slice(*mut Moment(E, Rest));
    keyframes: Slice(*mut Moment(E, Rest));
    /// How many keyframes were ever taken and not dropped, and how many of the last ones still stand.
    keyframe_count: u64 = 0;
    keyframes_standing: u64 = 0;
    records: Slice(*mut Record(Input));
    /// For each record one digest a part of `Rest`, which tells the part that ran differently. Empty without
    /// `has_digests`.
    part_digests: Slice(*mut u64);
    /// How many of the newest ticks have their record.
    count: u64 = 0;
    newest: u64 = 0;
    /// The tick the world stands at; `newest` unless it went back.
    cursor: u64 = 0;
    diverged_first: ?u64 = .none;
    /// Copies that failed so far, and whether the last one among the newest ticks did.
    failed: u64 = 0;
    is_recent_failing: b8 = false;
    /// The last keyframe that was due failed, so the next tick tries again.
    is_keyframe_missing: b8 = false;
} requires copies.is_kept(Rest) and value.is_plain_in_run(Input);

/// Fails when a part of `rest` cannot be kept, as a physics space made without room for it, or there is no memory.
pub const History.create := fn(
    memory: *mut arena.Arena,
    kept: *world.World($E),
    rest: *mut $Rest,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(History(E, Rest, $Input), error.Error)
requires options.recent > 0 and options.keyframe_every > 0 and options.keyframes > 0 and options.digest_every > 0
{
    let records_count := u64.(options.keyframe_every) * u64.(options.keyframes) + u64.(options.recent);
    let records := memory.push_uninitialized(Record(Input), records_count)!;
    let digests_kept := if options.has_digests { records_count * copies.digests_count(Rest) } else { 0 };
    let part_digests := memory.push_uninitialized(u64, digests_kept)!;
    let recent := moments_create(memory, kept, rest, options.recent)!;
    defer(.error) moments_destroy(recent);
    let keyframes := moments_create(memory, kept, rest, options.keyframes)!;
    let object := context.live.open(&HISTORY, options.name, site);
    context.live.capacity_set(object, TICKS, records_count);
    context.live.capacity_set(object, KEYFRAMES, options.keyframes);
    return .value(.{ options, object, recent, keyframes, records, part_digests });
};

const moments_create := fn(
    memory: *mut arena.Arena,
    kept: *world.World($E),
    rest: *mut $Rest,
    count: u32,
) -> Result(Slice(*mut Moment(E, Rest)), error.Error) {
    let moments := memory.push_uninitialized(Moment(E, Rest), count)!;
    let capacity := kept.statistics().capacity;
    let mut made: u64 = 0;
    defer(.error) moments_destroy(moments[0 .. made]);
    for index in 0 .. u64.(count) {
        // The parts last, since they alone have something to give back.
        let copied := world.Snapshot(E).create(memory, capacity)!;
        moments[index] = .{ tick = 0, world = copied, rest = copies.create(rest, memory)! };
        made += 1;
    }
    return .value(moments);
};

const moments_destroy := fn(moments: Slice(*mut Moment($E, $Rest))) {
    for index in 0 .. moments.count {
        copies.destroy(Rest, &mut moments[index].rest);
    }
};

/// Gives back what its copies hold outside the arena, so before any part it keeps ends. Its own memory goes with the
/// arena.
#resource.Release
pub const History.close := fn(past: *mut History($E, $Rest, $Input), site: meta.Location = meta.caller()) {
    moments_destroy(past.recent);
    moments_destroy(past.keyframes);
    past.clear();
    past.recent = .{};
    past.keyframes = .{};
    context.live.close(past.object, site);
    past.object = .{};
};

/// Forgets everything. A level that loads another world calls it.
pub const History.clear := fn(past: *mut History($E, $Rest, $Input)) {
    past.count = 0;
    past.keyframe_count = 0;
    past.keyframes_standing = 0;
    past.newest = 0;
    past.cursor = 0;
    past.diverged_first = .none;
    past.is_keyframe_missing = false;
    past.numbers_set();
};

/// Keeps the tick that has just run and the input it ran with. While the world stands in the past this drops the future
/// it had, since that never happens now. A tick that does not follow the newest starts the history over.
///
/// `tick` is the history's own count, `cursor + 1` after the first, also after a `resume`. The number of the game's
/// step is no such count, since it never goes back. Call this from the system of the game's clock that ran the step,
/// whose number is noted: `seek` runs the tick again under it, and what a step asked for is known by its number.
///
/// Where a part of `rest` cannot be copied the moment is not kept, not even in part, and `statistics` counts it. The
/// tick keeps its input, so `seek` still gets there from an older copy.
pub const History.capture := fn(
    past: *mut History($E, $Rest, $Input),
    kept: *world.World(E),
    rest: *mut Rest,
    tick: u64,
    input: Input,
) {
    @trace("rewind.capture") {
        past.resume();
        if past.count > 0 and tick != past.newest + 1 {
            log.warn("the history starts over at a gap", .{ newest = past.newest, tick });
            past.clear();
        }
        let digest := if past.is_digest_tick(tick) {
            let parts := past.part_digests_of(tick);
            copies.digests_write(rest, parts);
            whole_digest(kept.digest(), parts)
        } else {
            0
        };
        let step := if let .some(now) := app.tick_now() { now.number } else { 0 };
        past.records[tick % past.records.count] = .{ tick, step, input, digest };
        if past.count == 0 or tick % past.options.keyframe_every == 0 or past.is_keyframe_missing {
            let place := past.keyframe_count % past.keyframes.count;
            // The oldest gives way, and is gone even if the new one fails.
            past.keyframes_standing = math.min(past.keyframes_standing, past.keyframes.count - 1);
            let taken := moment_take(&mut past.keyframes[place], kept, rest, tick);
            past.copy_note(taken, tick, past.is_keyframe_missing);
            past.is_keyframe_missing = taken is .error(_);
            if not past.is_keyframe_missing {
                past.keyframe_count += 1;
                past.keyframes_standing += 1;
            }
        }
        let newest := &mut past.recent[tick % past.recent.count];
        let taken := moment_take(newest, kept, rest, tick);
        past.copy_note(taken, tick, past.is_recent_failing);
        past.is_recent_failing = taken is .error(_);
        past.count = math.min(past.count + 1, past.records.count);
        past.newest = tick;
        past.cursor = tick;
        context.live.set(past.object, COPIES_BYTES, newest.world.bytes());
        past.numbers_set();
    }
};

const moment_take := fn(
    moment: *mut Moment($E, $Rest),
    kept: *world.World(E),
    rest: *mut Rest,
    tick: u64,
) -> Result(void, copies.Failure) {
    moment.is_held = false;
    moment.tick = tick;
    moment.world.take(kept);
    copies.take(rest, &mut moment.rest)!;
    moment.is_held = true;
    return .value(.{});
};

/// Logs the first failure of a row, since the ones after it say the same every tick. The keyframes and the newest ticks
/// have a row each, `is_failing` when it goes on.
const History.copy_note := fn(
    past: *mut History($E, $Rest, $Input),
    taken: Result(void, copies.Failure),
    tick: u64,
    is_failing: b8,
) {
    if let .error(failure) := taken {
        past.failed += 1;
        context.live.add(past.object, FAILED);
        if not is_failing {
            context.live.failed(past.object, f"tick {tick} has no copy: {failure}");
            log.error("a tick could not be copied", .{ history = past.options.name, tick, reason = failure });
        }
    }
};

/// The digest of a tick, of the world's and those of the parts.
const whole_digest := fn(of_world: u64, of_parts: Slice(*u64)) -> u64 {
    let mut hasher := hash.Hasher.create(0);
    hasher.write_word(of_world);
    for digest in of_parts {
        hasher.write_word(*digest);
    }
    return hasher.finish();
};

/// Whether `tick` has a digest.
const History.is_digest_tick := fn(past: *History($E, $Rest, $Input), tick: u64) -> b8 {
    return past.options.has_digests and tick % u64.(past.options.digest_every) == 0;
};

/// Where the parts' digests of `tick` stand.
const History.part_digests_of := fn(past: *History($E, $Rest, $Input), tick: u64) -> Slice(*mut u64)
requires past.options.has_digests
{
    const EACH := copies.digests_count(Rest);
    let place := tick % past.records.count * EACH;
    return past.part_digests[place .. place + EACH];
};

const History.numbers_set := fn(past: *History($E, $Rest, $Input)) {
    context.live.set(past.object, TICKS, past.count);
    context.live.set(past.object, KEYFRAMES, past.keyframes_standing);
    context.live.state_set(past.object, if past.is_behind() { 1 } else { 0 });
};

/// Whether the world stands before the newest tick kept.
pub const History.is_behind := fn(past: *History($E, $Rest, $Input)) -> b8 {
    return past.cursor != past.newest;
};

/// The first tick that `seek` reaches, `.none` for a history without a copy.
pub const History.oldest := fn(past: *History($E, $Rest, $Input)) -> ?u64 {
    if past.count == 0 {
        return .none;
    }
    let mut oldest: ?u64 = .none;
    for back in 0 .. past.keyframes_standing {
        let tick := past.keyframes[(past.keyframe_count - 1 - back) % past.keyframes.count].tick;
        if tick + past.count > past.newest {
            oldest = .some(tick);
        }
    }
    for tick in past.newest + 1 - math.min(past.count, past.recent.count) ..= past.newest {
        if past.recent_at(tick) is .some(_) {
            return .some(math.min(tick, oldest.or(tick)));
        }
    }
    return oldest;
};

pub const History.contains := fn(past: *History($E, $Rest, $Input), tick: u64) -> b8 {
    return tick <= past.newest and past.moment_before(tick) is .some(_);
};

/// The input and the digest of one tick, `.none` once forgotten.
pub const History.record := fn(past: *History($E, $Rest, $Input), tick: u64) -> ?*Record(Input) {
    if tick > past.newest or tick + past.count <= past.newest {
        return .none;
    }
    return .some(&past.records[tick % past.records.count]);
};

/// The copy of exactly `tick` among the newest. Its place may hold another tick's, one from a future that was dropped,
/// or none where the copy failed.
const History.recent_at := fn(past: *History($E, $Rest, $Input), tick: u64) -> ?*mut Moment(E, Rest) {
    let moment := &mut past.recent[tick % past.recent.count];
    return if moment.is_held and moment.tick == tick { .some(moment) } else { .none };
};

/// The latest copy taken at `tick` or before it from which every tick on has its record.
const History.moment_before := fn(past: *History($E, $Rest, $Input), tick: u64) -> ?*mut Moment(E, Rest) {
    if past.count == 0 {
        return .none;
    }
    let recent_first := past.newest + 1 - math.min(past.count, past.recent.count);
    let last := math.min(tick, past.newest);
    if last >= recent_first {
        for back in 0 ..= last - recent_first {
            if let .some(moment) := past.recent_at(last - back) {
                return .some(moment);
            }
        }
    }
    for back in 0 .. past.keyframes_standing {
        let moment := &mut past.keyframes[(past.keyframe_count - 1 - back) % past.keyframes.count];
        if moment.tick <= tick {
            return if moment.tick + past.count > past.newest { .some(moment) } else { .none };
        }
    }
    return .none;
};

pub const SeekError := union {
    /// The tick is ahead of the newest or older than the oldest kept.
    not_kept: struct { oldest: ?u64; newest: u64; };
    /// A part beside the world cannot go back, and so nothing did.
    not_ready: copies.Failure;
};

pub const SeekError.format := fn(
    failure: *SeekError,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *failure {
        case .not_kept(range): {
            if let .some(oldest) := range.oldest {
                out.write(f"the history holds ticks {oldest} to {range.newest}")!;
            } else {
                out.write("the history holds no copy to go back to")!;
            }
        };
        case .not_ready(cause): { out.write(f"a part beside the world cannot go back, {cause}")!; };
    }
};

/// What a `seek` did.
pub const Sought := struct {
    from: u64;
    to: u64;
    /// The copy it restored, `.none` when it went on from where the world stood.
    restored: ?u64;
    run_again: u64;
    /// The first tick with a digest that came out different from when it ran before, which is the tick that ran
    /// differently when `digest_every` is 1. From there on this is another past.
    diverged: ?u64 = .none;
};

/// Puts the world where it stood after `tick`: restores the copy before it and runs the ticks between with `step`, the
/// function the game's own loop runs. It takes the inputs from the history and sends, saves and plays nothing by
/// itself. The future is kept, so a later `seek` goes there again.
///
/// `app.is_running_again` holds while `step` runs, so `engine/input` tells it nothing: all it goes by is `input`.
pub const History.seek := fn(
    past: *mut History($E, $Rest, $Input),
    kept: *mut world.World(E),
    rest: *mut Rest,
    tick: u64,
    $step: fn(kept: *mut world.World(E), rest: *mut Rest, tick: u64, input: *Input),
) -> Result(Sought, SeekError) {
    if not past.contains(tick) {
        return .error(.not_kept(.{ oldest = past.oldest(), newest = past.newest }));
    }
    let .some(moment) := past.moment_before(tick) else {
        return .error(.not_kept(.{ oldest = past.oldest(), newest = past.newest }));
    };
    @trace("rewind.seek") {
        let mut sought: Sought = .{ from = past.cursor, to = tick, restored = .none, run_again = 0 };
        // Forwards it may be cheaper to go on from here.
        if past.cursor > tick or moment.tick > past.cursor {
            // All that can fail comes before the first change.
            if let .error(failure) := copies.ready(rest, &mut moment.rest) {
                return .error(.not_ready(failure));
            }
            kept.restore(&moment.world);
            copies.restore(rest, &mut moment.rest);
            past.cursor = moment.tick;
            sought.restored = .some(moment.tick);
        }
        let mut parts: u64[copies.digests_count(Rest)] = .{};
        for next in past.cursor + 1 ..= tick {
            let .some(record) := past.record(next) else {
                break;
            };
            step_again(kept, rest, record, step);
            sought.run_again += 1;
            if sought.diverged is .none and past.is_digest_tick(next) {
                copies.digests_write(rest, parts[..]);
                if record.digest != whole_digest(kept.digest(), parts[..]) {
                    sought.diverged = .some(next);
                    past.divergence_note(kept, next, parts[..]);
                }
            }
        }
        past.cursor = tick;
        context.live.add(past.object, SOUGHT);
        context.live.add(past.object, RUN_AGAIN, sought.run_again);
        past.numbers_set();
        return sought;
    }
};

/// Runs a tick again as the step of the game it was.
const step_again := fn(
    kept: *mut world.World($E),
    rest: *mut $Rest,
    record: *Record($Input),
    $step: fn(kept: *mut world.World(E), rest: *mut Rest, tick: u64, input: *Input),
) {
    let before := app.running_again_set(.some(record.step));
    defer _ = app.running_again_set(before);
    step(kept, rest, record.tick, &record.input);
};

const DIFFERENCES_LOGGED: u64 = 8;

/// A tick that runs differently the second time is a bug in the game: something it reads is no input. The parts and
/// the fields named here lead to it. `parts` are the digests of `Rest` as it came out now.
const History.divergence_note := fn(
    past: *mut History($E, $Rest, $Input),
    kept: *world.World(E),
    tick: u64,
    parts: Slice(*u64),
) {
    context.live.add(past.object, DIVERGED);
    context.live.failed(past.object, f"tick {tick} ran differently");
    past.diverged_first = .some(past.diverged_first.or(tick));
    log.error("a tick ran differently the second time", .{ history = past.options.name, tick });
    let before := past.part_digests_of(tick);
    for index in 0 .. parts.count {
        if parts[index] != before[index] {
            log.error("  a part beside the world differs", .{ part = copies.part_name(Rest, index) });
        }
    }
    if let .some(record) := past.record(tick) and record.digest != whole_digest(kept.digest(), before) {
        log.error("  the world differs", .{ history = past.options.name });
    }
    let mut found: world.Difference(E)[DIFFERENCES_LOGGED] = .{};
    let .some(count) := past.differences(kept, tick, found[..]) else {
        return;
    };
    for index in 0 .. math.min(count, DIFFERENCES_LOGGED) {
        log.error("  it differs here", .{ slot = found[index].slot, what = f"{found[index].what:?}" });
    }
};

/// How the world now differs from how it stood after `tick`, `.none` where no copy of exactly that tick is left. It
/// fills `out` and returns how many differences there are.
pub const History.differences := fn(
    past: *History($E, $Rest, $Input),
    kept: *world.World(E),
    tick: u64,
    out: Slice(*mut world.Difference(E)),
) -> ?u64 {
    let .some(moment) := past.moment_before(tick) else {
        return .none;
    };
    return if moment.tick == tick { .some(kept.compare(&moment.world, out)) } else { .none };
};

/// Goes on from the tick the world stands at and forgets the ones after it.
pub const History.resume := fn(past: *mut History($E, $Rest, $Input)) {
    if not past.is_behind() {
        return;
    }
    let dropped := past.newest - past.cursor;
    past.count -= math.min(dropped, past.count);
    past.newest = past.cursor;
    while past.keyframes_standing > 0 limit iterations past.keyframes.count {
        if past.keyframes[(past.keyframe_count - 1) % past.keyframes.count].tick <= past.newest {
            break;
        }
        past.keyframe_count -= 1;
        past.keyframes_standing -= 1;
    }
    log.info("the history goes on from the past", .{ tick = past.cursor, dropped });
    past.numbers_set();
};

pub const Statistics := struct {
    oldest: ?u64;
    newest: u64;
    cursor: u64;
    count: u64;
    keyframes: u64;
    /// One copy of the world as it is now.
    copy_bytes: u64;
    /// What the copies, the inputs and the digests may take of the arena. Without what a part's copy points to, since
    /// `Kept` has no way to ask for that.
    capacity_bytes: u64;
    diverged_first: ?u64;
    /// Copies that failed, whose ticks `seek` reaches from an older one.
    failed: u64;
};

pub const History.statistics := fn(past: *History($E, $Rest, $Input)) -> Statistics {
    let copy_bytes := past.recent[past.newest % past.recent.count].world.bytes();
    return .{
        oldest = past.oldest(),
        newest = past.newest,
        cursor = past.cursor,
        count = past.count,
        keyframes = past.keyframes_standing,
        copy_bytes,
        capacity_bytes = (past.recent.count + past.keyframes.count) * (copy_bytes + meta.size_of(Moment(E, Rest)))
            + past.records.count * meta.size_of(Record(Input)) + past.part_digests.count * meta.size_of(u64),
        diverged_first = past.diverged_first,
        failed = past.failed,
    };
};
