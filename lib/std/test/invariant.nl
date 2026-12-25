//! What must hold between any two steps of a program, R-135, checked while it runs: at every quiet point of a debug or
//! dev build, after every step of a simulation and after every input of the fuzzer. Each check is counted and timed,
//! and a failure says what broke, where, since when, and with which seed.
//!
//! ```nya
//! #invariant
//! const party_is_whole := fn() {
//!     for entity in ROSTER { assert entity.health <= HEALTH_MAX; }
//! };
//! ```
scope invariant;

const arena := scope "std/arena";
const build := scope "std/build";
const hash := scope "std/hash";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const draw := scope "std/test/source";
const random := scope "std/random";
const time := scope "std/time";

/// Past this a sweep of every invariant is logged, once, with the slowest named: a tenth of a frame at 60 a second.
const SWEEP_BUDGET_NANOSECONDS: s64 = 1600000;

pub const SUBJECTS_MAX: u64 = 64;

pub const Demand := enum u8 {
    /// It holds at every check, and a check that finds otherwise fails.
    always;
    /// Some check of a run meets it, `fn() -> b8`. A run that never does has not tested what it was written for.
    sometimes;
};

/// The tag `#invariant`.
pub const Invariant := struct {
    /// Checked at every `every`th quiet point of a debug or dev build. A simulation and the fuzzer check it each time.
    every: u32 = 1;
    demand: Demand = .always;
};

pub const Invariant.check := fn(tag: *Invariant, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let is_function := meta.parameters(target).count == 0;
    let answers := meta.result(target);
    if tag.demand == .always and (not is_function or answers != void) {
        return meta.refused(target.span, "`#invariant` goes on a `fn()`");
    }
    if tag.demand == .sometimes and (not is_function or answers != b8) {
        let message := "`#invariant(.{ demand = .sometimes })` goes on a `fn() -> b8`";
        return meta.refused(target.span, message);
    }
    if tag.every == 0 {
        return meta.refused(target.span, "`every` is at least 1");
    }
    return .{};
};

/// The program never calls an invariant: a check in the middle of a step sees a state between two of them.
@check
const never_called := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut found: meta.Diagnostic[] = .create(meta.arena());
    for entry in meta.tagged(Invariant) {
        for call in checked.calls(entry.target) {
            let message := f"`{entry.target.name}` is an invariant, which only a quiet point runs";
            if found.push(meta.Diagnostic.error(call.span, message)) is .error(_) {
                return found.items;
            }
        }
    }
    return found.items;
};

const INVARIANTS := meta.tagged(Invariant);

/// A moment of a run: the simulation's step, the fuzzer's input or the count of quiet points, and the clock.
pub const Moment := struct {
    tick: u64;
    elapsed: time.Duration;
};

pub const Statistics := struct {
    /// The stable symbol, or `<type>.verify` and the site of the `watch`.
    name: String;
    site: meta.Location;
    demand: Demand;
    checks: u64 = 0;
    violations: u64 = 0;
    is_met: b8 = false;
    first_met: ?Moment = .none;
    /// The last check that held, so what broke it happened after.
    last_held: ?Moment = .none;
    first_broken: ?Moment = .none;
    slowest: time.Duration = .{};
    total: time.Duration = .{};
};

/// How many quiet points of a debug or dev build pass between two checks of a watched value, unless `watch` says
/// otherwise: a check of a container reads all of it.
pub const WATCH_EVERY: u32 = 60;

/// A value checked by its own `verify` as long as it is watched.
const Subject := struct {
    value: meta.Any;
    verify: fn(value: meta.Any) -> ?String;
    object: live.Object;
    statistics: Statistics;
    every: u32;
};

const WATCHED: live.Kind = .{ name = "watched value", numbers = .{ .{ name = "checks" } } };

/// Each thread's own: a quiet point of one thread is none of another's, so it checks only what it watches itself.
#context.Field.{ name = "invariants" }
pub const State := struct {
    statistics: Statistics[INVARIANTS.count] = .{};
    subjects: list.Fixed(Subject, SUBJECTS_MAX) = .{};
    /// What the running check may leave out, `is_sampled`.
    sample_percent: u32 = 100;
    sample_key: u64 = 0;
    tick: u64 = 0;
    sweeps: u64 = 0;
    slowest_sweep: time.Duration = .{};
    is_over_budget_logged: b8 = false;
};

/// Checks `value` with its own `verify`, as the containers of `std` have, at every `every`th quiet point of a debug or dev
/// build of this thread, until `unwatch`. A simulation and the fuzzer check it each time. The value stays where it is
/// meanwhile. It stands in `context.live`, so one never given back is a leak.
pub const watch := fn(
    value: *$T,
    name: String = "",
    every: u32 = WATCH_EVERY,
    site: meta.Location = meta.caller(),
) -> live.Object
requires every > 0 and context.invariants.subjects.count < SUBJECTS_MAX
{
    let object := context.live.open(&WATCHED, if name == "" { meta.type_info(T).name } else { name }, site);
    let pushed := context.invariants.subjects.push(
        .{
            value = meta.any(value),
            verify = fn(any) {
                let .some(typed) := meta.cast(T, any) else {
                    unreachable("a watched value keeps its type");
                };
                if let .error(broken) := typed.verify() {
                    return .some(f"{broken}");
                }
                return .none;
            },
            object,
            statistics = .{ name = f"{meta.type_info(T).name}.verify", site, demand = .always },
            every,
        },
    );
    assert pushed is .value(_);
    return object;
};

pub const unwatch := fn(object: live.Object, site: meta.Location = meta.caller()) {
    let subjects := &mut context.invariants.subjects;
    for index in 0 .. subjects.count {
        if subjects[index].object == object {
            _ = subjects.remove_swap(index);
            break;
        }
    }
    context.live.close(object, site);
};

/// Whether the running check looks at item `index`, for an invariant over more items than it can walk each time: a
/// hundredth of them in a dev build, all elsewhere, chosen anew at each check and the same for the same seed.
pub const is_sampled := fn(index: u64) -> b8 {
    let state := context.invariants;
    if state.sample_percent >= 100 {
        return true;
    }
    return draw.mix(state.sample_key ^ (index *% draw.GOLDEN)) % 100 < state.sample_percent;
};

pub const RunOptions := struct {
    /// The step or the input, 0 for the next quiet point.
    tick: ?u64 = .none;
    sample_percent: u32 = 100;
    /// Only those whose `every` the tick is a multiple of.
    is_paced: b8 = false;
};

/// What `hot.safe_point()` does in a debug or dev build, R-019.
pub const quiet_point := fn() {
    const SAMPLE_PERCENT: u32 = if build.mode == .dev { 1 } else { 100 };
    run(.{ sample_percent = SAMPLE_PERCENT, is_paced = true });
};

/// Checks every invariant and every watched value once, a watched value only at its `every`th quiet point where the
/// run is paced. One that does not hold traps, which fails the test, the simulated run or the program, and stands in
/// the crash report by `broken_find` and `failure_text`.
@trace("testing.invariants")
pub const run := fn(options: RunOptions = .{}) {
    // What a check formats, a failure message among it, is not kept past the sweep.
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let state := &mut context.invariants;
    state.tick = options.tick.or(state.tick + 1);
    state.sample_percent = options.sample_percent;
    let started := context.clock.elapsed();
    let mut index: u64 = 0;
    unroll for entry in INVARIANTS {
        if not options.is_paced or state.tick % entry.tag.every == 0 {
            let statistics := &mut state.statistics[index];
            statistics.name = entry.target.symbol;
            statistics.site = entry.target.location;
            statistics.demand = entry.tag.demand;
            let check_started := began(statistics);
            if entry.tag.demand == .sometimes {
                if entry.target() and not statistics.is_met {
                    statistics.is_met = true;
                    statistics.first_met = .some(.{ tick = state.tick, elapsed = check_started });
                }
            } else {
                entry.target();
            }
            held(statistics, check_started);
        }
        index += 1;
    }
    for subject in &mut state.subjects {
        if options.is_paced and state.tick % subject.every != 0 {
            continue;
        }
        let check_started := began(&mut subject.statistics);
        if let .some(broken) := subject.verify(subject.value) {
            let made := subject.statistics.site;
            meta.trap(.assert, f"{subject.statistics.name}, watched at {made.file}:{made.line}: {broken}");
        }
        held(&mut subject.statistics, check_started);
        context.live.add(subject.object, 0);
    }

    let took := context.clock.elapsed() - started;
    state.sweeps += 1;
    state.slowest_sweep = if took > state.slowest_sweep { took } else { state.slowest_sweep };
    log.gauge("invariants.sweep_ns", took.nanoseconds());
    if took.nanoseconds() > SWEEP_BUDGET_NANOSECONDS and not state.is_over_budget_logged {
        state.is_over_budget_logged = true;
        let slowest := slowest_find();
        log.warn("checking the invariants is slow", .{ took, slowest = slowest.name, alone = slowest.slowest });
    }
};

/// Counts the check as broken until `held` takes it back, since a trap comes back to neither: whoever reads the
/// statistics after one finds it as it is, and a crash report finds it by `broken_find` and says the rest with
/// `failure_text`, formatted only then.
@trace(false)
const began := fn(statistics: *mut Statistics) -> time.Duration {
    let state := &mut context.invariants;
    let now := context.clock.elapsed();
    state.sample_key = hash.of_seeded((state.tick, statistics.name), context.random.seed[0]);
    statistics.checks += 1;
    statistics.violations += 1;
    if statistics.first_broken is .none {
        statistics.first_broken = .some(.{ tick = state.tick, elapsed = now });
    }
    return now;
};

@trace(false)
const held := fn(statistics: *mut Statistics, started: time.Duration) {
    let now := context.clock.elapsed();
    let took := now - started;
    statistics.violations -= 1;
    if statistics.violations == 0 {
        statistics.first_broken = .none;
    }
    statistics.last_held = .some(.{ tick = context.invariants.tick, elapsed = now });
    statistics.total = statistics.total + took;
    if took > statistics.slowest {
        statistics.slowest = took;
    }
};

/// `invariant <symbol> failed, seed 0x<16 hex digits>`, R-135, and since when.
pub const failure_text := fn(statistics: *Statistics) -> String {
    let head := f"invariant {statistics.name} failed, seed {random.Seed.{ words = context.random.seed }}";
    let tick := context.invariants.tick;
    let .some(before) := statistics.last_held else {
        return f"{head}, at tick {tick}, its first check";
    };
    let since := context.clock.elapsed() - before.elapsed;
    return f"{head}, at tick {tick}, held last at tick {before.tick}, {since} before, {statistics.checks} checks so far";
};

/// The invariant a trap just left, `.none` when it came from elsewhere.
pub const broken_find := fn() -> ?*Statistics {
    for statistics in context.invariants.statistics {
        if statistics.violations > 0 {
            return .some(statistics);
        }
    }
    for subject in context.invariants.subjects {
        if subject.statistics.violations > 0 {
            return .some(&subject.statistics);
        }
    }
    return .none;
};

const slowest_find := fn() -> *Statistics {
    let mut slowest := &context.invariants.statistics[0];
    for statistics in context.invariants.statistics {
        if statistics.slowest > slowest.slowest {
            slowest = statistics;
        }
    }
    for subject in context.invariants.subjects {
        if subject.statistics.slowest > slowest.slowest {
            slowest = &subject.statistics;
        }
    }
    return slowest;
};

/// Every invariant and watched value of this thread, for a program that shows them while it runs.
pub const statistics_read := fn(memory: *mut arena.Arena) -> Result(Slice(*Statistics), arena.OutOfMemory) {
    let mut all: Statistics[] = .create(memory);
    all.append(context.invariants.statistics[..])!;
    for subject in context.invariants.subjects {
        all.push(subject.statistics)!;
    }
    return all.items;
};

/// The `.sometimes` invariants that were checked and never met, which a run ends by reading.
pub const never_met := fn(memory: *mut arena.Arena) -> Result(Slice(*Statistics), arena.OutOfMemory) {
    let mut found: Statistics[] = .create(memory);
    for statistics in context.invariants.statistics {
        if statistics.demand == .sometimes and statistics.checks > 0 and not statistics.is_met {
            found.push(*statistics)!;
        }
    }
    return found.items;
};

/// Forgets every count, before a run that is judged by its own. What is watched stays watched.
pub const reset := fn() {
    context.invariants.statistics = .{};
    for subject in &mut context.invariants.subjects {
        let kept := subject.statistics;
        subject.statistics = .{ name = kept.name, site = kept.site, demand = kept.demand };
    }
    context.invariants.tick = 0;
    context.invariants.sweeps = 0;
    context.invariants.slowest_sweep = .{};
};
