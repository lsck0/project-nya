//! `sim.run`, R-264: a model's actions and faults drawn step by step from one source, and its checks, every clause and
//! every invariant after each. A failing run is shrunk to its shortest form and written out as a test, R-339, and beside it
//! goes a timeline of that run: every switch, call, fault, packet and draw, with its moment and its thread.
//!
//! A run finds what its asserts, clauses, invariants and traps tell. It does not look for races on plain memory, which
//! takes instrumentation the compiler does not write yet, R-297: `Outcome.looked_for_races` says so.
scope model;

const arena := scope "std/arena";
const build := scope "std/build";
const contexts := scope "std/context";
const convert := scope "std/convert";
const digest := scope "std/sim/digest";
const file := scope "std/file";
const hash := scope "std/hash";
const iter := scope "std/iter";
const invariants := scope "std/test/invariant";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const platform := scope "std/sim/platform";
const schedule := scope "std/sim/schedule";
const property := scope "std/test/property";
const sources := scope "std/test/source";
const text := scope "std/text";
const time := scope "std/time";
const timelines := scope "std/sim/timeline";
const worlds := scope "std/sim/world";

/// Address space of what the model's state may hold.
const STATE_CAPACITY_BYTES: u64 = 1 << 32;

const TEMPORARY_CAPACITY_BYTES: u64 = 1 << 30;

/// How often one step starts again after a power loss, before that counts as a failure.
const RESTARTS_MAX: u32 = 64;

const ARTIFACT_DIRECTORY := "out/sim";

/// How many of a timeline's last events go into the log.
const EVENTS_TOLD: u64 = 40;

pub const Action := struct(S: type) {
    name: String;
    /// Its share of the steps, against the sum of all weights.
    weight: u32;
    function: fn(state: *mut S, run: *mut Run);
};

pub const Check := struct(S: type) {
    name: String;
    function: fn(state: *mut S, run: *mut Run);
};

/// What a simulation does. No two actions and faults share a name.
pub const Model := struct(S: type) {
    actions: Slice(*Action(S));
    /// Drawn with the actions, until the run heals.
    faults: Slice(*Action(S)) = .{};
    /// Run in this order after every step.
    checks: Slice(*Check(S)) = .{};
    /// Runs each time a host lost its power and is up again, before anything else, with the host's number. What a program
    /// does at its start goes here: read the disk back, end what was half done, start the threads again.
    ///
    /// With one host the state and `context.state` stand as they did when the step began, and the action runs again after
    /// it. With several they stay as they are, since what the others did stands: this function then has to make anew what
    /// the lost host held in memory, a model without it fails, and the step ends there.
    restarted: ?fn(state: *mut S, run: *mut Run, host: u32) = .none;
    /// Runs on a host whose program left by itself, by `process.exit` on a thread of its own or by a signal it does not
    /// watch, with its exit code: start it again, or note in the state that it is gone. A model without it fails there,
    /// as it does when the program of the first host leaves. It is told once more where a loss of power ended it. What leaves within `Platform.on` is told by that instead.
    exited: ?fn(state: *mut S, run: *mut Run, host: u32, exit_code: u8) = .none;
};

pub const ShrinkOptions := struct {
    /// Whichever is over first, R-339. No runs report the failure as it was found.
    duration: time.Duration = time.seconds(10);
    runs: u32 = 10000;
};

pub const Options := struct {
    seed: u64;
    step_count: u64;
    /// The steps at the end without faults, a tenth of all for `.none`.
    heal_steps: ?u64 = .none;
    /// In place of `platform.schedule.thread_step_budget`, R-314.
    thread_step_budget: ?u64 = .none;
    /// The machine the model runs on. Its `seed` is not read, since `seed` above fixes it too.
    platform: platform.PlatformOptions = .{};
    shrink: ShrinkOptions = .{};
};

pub const FailureKind := enum u8 {
    /// `run.fail`, in a check, an action or a fault.
    check;
    /// A type's or a variable's own clause, R-240.
    clause;
    invariant;
    trap;
    /// The program left in the middle of a step.
    exit;
    /// The program did what the system lets pass and no program should, as closing a file twice.
    misuse;
    /// The run broke off before its last step, so that nothing else failed says nothing.
    incomplete;
};

pub const Failure := struct {
    kind: FailureKind;
    /// The check, action, fault or type it was found in.
    name: String;
    message: String;
    step: u64;
    /// Where a trap was, on which thread and with which calls above it.
    trap: ?schedule.Trapped = .none;
};

/// The same failure for the shrinker is one of the same kind found at the same place, whatever its text.
const Failure.is_like := fn(failure: *Failure, other: *Failure) -> b8 {
    return failure.kind == other.kind and failure.name == other.name;
};

/// One step as it went and as `replay` runs it again.
pub const Step := struct {
    /// Of an action or a fault.
    name: String;
    /// Every value drawn within the step, in order: the action's own, the platform's faults and the schedule's.
    draws: Slice(*u64) = .{};
};

/// A run as `replay` takes it.
pub const Steps := struct {
    /// What was drawn before the first step, R-332. Left out, every one is 0.
    start: Slice(*u64) = .{};
    steps: Slice(*Step);
    /// How many steps run before the faults stop, none after them for `.none`.
    healed_after: ?u64 = .none;
    /// The machine the run had.
    platform: platform.PlatformOptions = .{};
};

pub const Outcome := struct {
    /// Recorded failures. A run ends at the first step that has one.
    failures: u64 = 0;
    /// Of the state after every step, one after the other.
    digest: u64 = 0;
    /// What failed, and in the shortest run found.
    failure: ?Failure = .none;
    steps: Slice(*Step) = .{};
    steps_run: u64 = 0;
    /// Where the shortest run stands as a test, `.none` without one.
    artifact: ?String = .none;
    /// What happened in the shortest run, and where that is written down for a person.
    timeline: Slice(*timelines.Event) = .{};
    timeline_path: ?String = .none;
    /// The first step that went otherwise when the shortest run ran once more, so something is outside of the seed.
    parts_at: ?u64 = .none;
    /// How the machine fared in the first run.
    faults: u64 = 0;
    crossings: u64 = 0;
    restarts: u32 = 0;
    elapsed: time.Duration = .{};
    /// What the program opened and had not closed at the end.
    left_open: u64 = 0;
    /// The threads that still ran at the end, by name.
    left_threads: Slice(*String) = .{};
    /// Never, until the compiler tells the simulation of each plain load and store, R-297.
    looked_for_races: b8 = false;
    shrink_runs: u32 = 0;
};

/// The run an action, a fault or a check is part of.
pub const Run := struct {
    /// From 0.
    step: u64 = 0;
    seed: u64;
    source: *mut sources.Source;
    /// The machine under it, whose disk, wires and clock a model may read, cut and move.
    platform: *mut platform.Platform;
    /// The function that runs, which a failure is told with.
    at: String = "";
    failures: Failure[];
    memory: *mut arena.Arena;
    /// How many times each host had lost its power when the step's action last looked, one for each host, written for each
    /// step anew.
    seen: Slice(*mut u32) = .{};
};

/// A number from the range, its start the simplest.
pub const Run.within := fn(run: *mut Run, range: Range($T)) -> T
requires T: Integer and range.start < range.end
{
    return run.source.within(range);
};

pub const Run.within := fn(run: *mut Run, range: RangeInclusive($T)) -> T
requires T: Integer and range.start <= range.end
{
    return run.source.within(range);
};

pub const Run.chance := fn(run: *mut Run, percent: u32) -> b8
requires percent <= 100
{
    return run.source.chance(percent);
};

pub const Run.pick := fn(run: *mut Run, items: Slice(*$T)) -> *T
requires items.count > 0
{
    return run.source.pick(items);
};

/// Any value of `T`, `.none` where none meets its clause.
pub const Run.any := fn(run: *mut Run, T: type) -> ?T {
    return run.source.any(T);
};

/// Records a failure with the seed and the step. The function goes on, and the run ends after the step.
pub const Run.fail := fn(run: *mut Run, message: String) {
    run.failed(.check, run.at, message);
};

const Run.failed := fn(
    run: *mut Run,
    kind: FailureKind,
    name: String,
    message: String,
    trap: ?schedule.Trapped = .none,
) {
    let world := run.platform.world;
    let said := world.quietly(fn[run, message]() worlds.kept(message.copy(run.memory)));
    world.happened(.failure, fn[kind, name, said](memory) arena.print(memory, f"{kind} {name}: {said}"));
    world.quietly(
        fn[run, kind, name, said, trap]() {
            let mut kept: Failure = .{
                kind,
                name = worlds.kept(name.copy(run.memory)),
                message = said,
                step = run.step,
                trap,
            };
            if let .some(found) := &mut kept.trap {
                // The world it stands in goes with the run.
                found.message = said;
                found.thread = worlds.kept(found.thread.copy(run.memory));
            }
            worlds.kept(run.failures.push(kept));
        },
    );
};

/// Runs the model from its state's defaults. Under `nya test` a failure fails the test, R-339.
pub const run_written := fn(model: meta.Expression, $options: meta.Code) -> meta.Code {
    let name := meta.source(model);
    return quote { model_run($model, $options, $name) };
};

/// Runs written steps again, as the test `sim.run` writes for a failing run does.
pub const replay := fn(model: *Model($S), steps: Steps, site: meta.Location = meta.caller()) -> Outcome {
    let memory := context.allocator;
    let attempt := attempt_run(model, 0, steps.platform, .{ steps = .some(&steps) }, memory);
    let result := attempt.result(memory);
    if let .some(failure) := result.failure {
        failure_tell(&failure, 0, .none, site);
    }
    return result;
};

/// Where an attempt's choices come from.
const Plan := struct {
    /// Drawn anew by weight from the seed or the fuzzer's input.
    drawn: ?*Options = .none;
    /// Taken from an earlier run.
    steps: ?*Steps = .none;
};

/// How many steps there are, and after how many the faults stop.
const Plan.extent := fn(plan: *Plan) -> (u64, ?u64) {
    if let .some(steps) := plan.steps {
        return (steps.steps.count, steps.healed_after);
    }
    let .some(options) := plan.drawn else {
        unreachable("a plan is drawn or taken from steps");
    };
    let heal_steps := math.min(options.heal_steps.or(options.step_count / 10), options.step_count);
    return (options.step_count, .some(options.step_count - heal_steps));
};

const Taken := struct {
    step: Step;
    /// Of the state after the step.
    digest: u64;
    /// Of every call until then, with its thread, moment and fault, and of what was written and sent.
    trail: u64;
};

const Attempt := struct {
    start: Slice(*u64) = .{};
    steps: Taken[];
    healed_after: ?u64 = .none;
    failures: Slice(*Failure) = .{};
    digest: u64 = 0;
    faults: u64 = 0;
    crossings: u64 = 0;
    restarts: u32 = 0;
    elapsed: time.Duration = .{};
    left_open: u64 = 0;
    left_threads: Slice(*String) = .{};
    timeline: Slice(*timelines.Event) = .{};
    timeline_dropped: u64 = 0;
};

const Attempt.result := fn(attempt: *Attempt, memory: *mut arena.Arena) -> Outcome {
    return .{
        failures = attempt.failures.count,
        digest = attempt.digest,
        failure = if attempt.failures.count > 0 { .some(attempt.failures[0]) } else { .none },
        steps = attempt.steps_read(memory),
        steps_run = attempt.steps.items.count,
        faults = attempt.faults,
        crossings = attempt.crossings,
        restarts = attempt.restarts,
        elapsed = attempt.elapsed,
        left_open = attempt.left_open,
        left_threads = attempt.left_threads,
    };
};

const Attempt.steps_read := fn(attempt: *Attempt, memory: *mut arena.Arena) -> Slice(*Step) {
    let steps := worlds.kept(memory.push_uninitialized(Step, attempt.steps.items.count));
    for index in 0 .. steps.count {
        steps[index] = attempt.steps[index].step;
    }
    return steps;
};

const model_run := fn(
    model: *Model($S),
    options: Options,
    name: String,
    site: meta.Location = meta.caller(),
) -> Outcome {
    let memory := context.allocator;
    let mut machine := options.platform;
    if let .some(budget) := options.thread_step_budget {
        machine.schedule.thread_step_budget = budget;
    }
    let first := attempt_run(model, options.seed, machine, .{ drawn = .some(&options) }, memory);
    let mut result := first.result(memory);
    if result.left_threads.count > 0 {
        log.info(
            "a simulated run ended with threads",
            .{ model = name, seed = options.seed, threads = result.left_threads },
        );
    }
    log.debug("a simulated run does not look for races", .{ model = name, seed = options.seed });
    if result.left_open > 0 {
        log.warn(
            "a simulated run left something open",
            .{ model = name, seed = options.seed, left = result.left_open },
        );
    }
    let .some(failure) := result.failure else {
        return result;
    };

    let mut shortest: Steps = .{
        start = first.start,
        steps = result.steps,
        healed_after = first.healed_after,
        platform = machine,
    };
    // A fuzzer shrinks its own inputs, R-166.
    if build.mode != .fuzz and options.shrink.runs > 0 {
        let mut shrinker := Shrinker(S).create(model, &options, shortest, &first, failure, memory);
        shrinker.run();
        shrinker.finish();
        shortest = shrinker.best;
        result.failure = .some(shrinker.failure);
        result.steps = shortest.steps;
        result.shrink_runs = shrinker.runs;
        shrinker.destroy();
    }
    let stem := stem_of(name, options.seed, memory);
    result.artifact = artifact_write(stem, name, options.seed, &shortest, &result, site, memory);
    if build.mode != .fuzz {
        last_run(model, options.seed, &shortest, &mut result, memory);
        result.timeline_path = timeline_write(stem, options.seed, &result, memory);
    }
    if let .some(told) := result.failure {
        failure_tell(&told, options.seed, result.artifact, site);
        steps_tell(&result);
    }
    return result;
};

/// Runs the shortest run once more, with the program's own lines in the log and everything that happens written down.
const last_run := fn(model: *Model($S), seed: u64, steps: *Steps, result: *mut Outcome, memory: *mut arena.Arena) {
    log.info("the shortest failing run, once more", .{ seed, steps = steps.steps.count });
    let mut machine := steps.platform;
    machine.keeps_timeline = true;
    let again := silent_run(model, seed, machine, steps, memory, false);
    result.timeline = again.timeline;
    if again.timeline_dropped > 0 {
        log.warn("the timeline is cut short", .{ dropped = again.timeline_dropped });
    }
    // A second one tells whether the choices fix the run.
    let other := silent_run(model, seed, steps.platform, steps, memory, true);
    result.parts_at = parting_find(&again, &other);
    if let .some(step) := result.parts_at {
        let at := if step < steps.steps.count { steps.steps[step].name } else { "the end" };
        log.error("one run went two ways, so something in it is outside of the seed", .{ seed, step, name = at });
    }
};

/// The first step after which two attempts at one run differ, by the state or by any call.
const parting_find := fn(left: *Attempt, right: *Attempt) -> ?u64 {
    let count := math.min(left.steps.items.count, right.steps.items.count);
    for index in 0 .. count {
        let (one, other) := (&left.steps[index], &right.steps[index]);
        if one.digest != other.digest or one.trail != other.trail {
            return .some(index);
        }
    }
    return if left.steps.items.count != right.steps.items.count { .some(count) } else { .none };
};

/// A run of written steps, with nothing but errors in the log where it `is_silent`.
const silent_run := fn(
    model: *Model($S),
    seed: u64,
    machine: platform.PlatformOptions,
    steps: *Steps,
    memory: *mut arena.Arena,
    is_silent: b8,
) -> Attempt {
    let body := fn[model, seed, machine, steps, memory]() attempt_run(
        model,
        seed,
        machine,
        .{ steps = .some(steps) },
        memory,
    );
    return if is_silent { silently(body) } else { body() };
};

/// Fails the test that runs, and without one tells it to the log alone.
const failure_tell := fn(failure: *Failure, seed: u64, artifact: ?String, site: meta.Location) {
    log.error(
        "a simulated run failed",
        .{
            kind = failure.kind,
            at = failure.name,
            message = failure.message,
            seed,
            step = failure.step,
            artifact = artifact.or("none"),
            site,
        },
    );
    if let .some(trap) := failure.trap {
        log.error(
            "the trap of the simulated run",
            .{
                kind = trap.kind,
                thread = trap.thread,
                host = trap.host,
                program = trap.program,
                site = trap.site,
                stack = trap.stack,
            },
        );
    }
    if context.test.findings is .some(_) {
        let message := f"{failure.kind} {failure.name}: {failure.message}, seed 0x{seed:0>16x}, step {failure.step}";
        property.finding_add(
            .simulation,
            if let .some(path) := artifact { f"{message}, kept in {path}" } else { message },
            site,
        );
    }
};

const steps_tell := fn(result: *Outcome) {
    for (step, index) in result.steps {
        log.info("shortest run", .{ step = index, name = step.name, draws = step.draws });
    }
    // The turns after the last switches are what a person asks for first. The rest stands in the file.
    let start := math.subtract_saturate(result.timeline.count, EVENTS_TOLD);
    for event in result.timeline[start..] {
        log.info("shortest run", .{ event = f"{event}" });
    }
    if let .some(path) := result.timeline_path {
        log.info("the whole timeline is written", .{ path, events = result.timeline.count });
    }
};

// One attempt.

const values_of := fn(choices: Slice(*sources.Choice), memory: *mut arena.Arena) -> Slice(*u64) {
    let values := worlds.kept(memory.push_uninitialized(u64, choices.count));
    for index in 0 .. choices.count {
        values[index] = choices[index].value;
    }
    return values;
};

const choices_of := fn(values: Slice(*u64), memory: *mut arena.Arena) -> Slice(*sources.Choice) {
    let choices := worlds.kept(memory.push_uninitialized(sources.Choice, values.count));
    for index in 0 .. values.count {
        // Only the value is read of a choice that is taken again.
        choices[index] = .{ value = values[index], most = u64.maximum };
    }
    return choices;
};

const created := fn(name: String, capacity_bytes: u64) -> arena.Arena {
    return worlds.kept(arena.Arena.create_unlisted(.{ name, capacity_bytes }));
};

/// The model's state and all it may reach, which a power loss sets back to where the step began.
const Room := struct {
    state: arena.Arena;
    temporary: arena.Arena;
    before: arena.Snapshot;
    /// Where `globals` stand.
    kept: arena.Arena;
    globals: platform.Globals;
};

const Room.create := fn() -> Room {
    let state := created("simulated state", STATE_CAPACITY_BYTES);
    // In memory of their own, which goes back with nothing.
    let mut kept := created("simulated globals", STATE_CAPACITY_BYTES);
    let globals := platform.Globals.create(&mut kept);
    return .{
        state,
        kept,
        temporary = created("simulated temporary", TEMPORARY_CAPACITY_BYTES),
        before = worlds.kept(arena.Snapshot.create_growing(state.used_bytes, STATE_CAPACITY_BYTES)),
        globals,
    };
};

const Room.destroy := fn(room: *mut Room) {
    room.before.destroy();
    room.kept.destroy();
    room.temporary.destroy();
    room.state.destroy();
};

/// Taken for every step, since an action may cut the power itself.
const Room.keep := fn(room: *mut Room) {
    worlds.kept(room.before.take(&room.state));
    room.globals.keep();
};

const Room.go_back := fn(room: *mut Room) {
    if room.state.restore(&room.before) is .error(_) {
        meta.trap(.out_of_memory, "no memory is left to set the simulated state back");
    }
    room.globals.put_back();
};

const attempt_run := fn(
    model: *Model($S),
    seed: u64,
    options: platform.PlatformOptions,
    plan: Plan,
    memory: *mut arena.Arena,
) -> Attempt {
    let mut own_source := if let .some(steps) := plan.steps {
        sources.Source.from_choices(choices_of(steps.start, memory), memory)
    } else {
        sources.Source.from_seed(seed, memory)
    };
    let source := if build.mode == .fuzz and plan.drawn is .some(_) and let .some(given) := context.test.source {
        given
    } else {
        &mut own_source
    };
    let begun := source.taken.items.count;
    // Before the platform draws its first.
    source.limit_lift();
    // What the threads of the run were started with stands in the room, so it goes after them.
    let mut room := Room.create();
    defer room.destroy();
    let mut simulated := platform.create_on(source, options);
    defer simulated.destroy();
    let state := worlds.kept(room.state.push(S));

    let mut attempt: Attempt = .{ start = values_of(source.taken.items[begun..], memory), steps = .create(memory) };
    let mut current: Run = .{ seed, source, platform = &mut simulated, failures = .create(memory), memory };
    current.seen = worlds.kept(memory.push_uninitialized(u32, simulated.hosts.count));
    let (step_count, healed_after) := plan.extent();
    attempt.healed_after = healed_after;
    let mut whole := hash.Hasher.create(0);

    with context.allocator = &mut room.state {
        with context.temporary = &mut room.temporary {
            with context.invariants = .{} {
                with_fresh_state(
                    fn[model, state, plan, step_count, memory, mut attempt, mut current, mut room, mut whole]() {
                        for step in 0 .. step_count {
                            current.step = step;
                            if attempt.healed_after == .some(step) {
                                current.platform.heal();
                            }
                            let taken := step_run(model, state, &plan, &mut current, &mut room, memory);
                            whole.write_word(taken.digest);
                            whole.write_word(taken.trail);
                            worlds.kept(attempt.steps.push(taken));
                            if let .some(clause) := current.source.rejected_by {
                                current.failed(.incomplete, "the choices", f"no value was found for {clause}");
                            }
                            if current.failures.items.count > 0 {
                                break;
                            }
                        }
                    },
                );
            }
        }
    }

    let world := simulated.world;
    attempt.digest = whole.finish();
    attempt.failures = current.failures.items;
    attempt.faults = world.faults.struck.items.count;
    attempt.crossings = world.faults.crossing;
    attempt.restarts = simulated.restarts;
    attempt.elapsed = world.time.passed();
    let mut left: String[] = .create(memory);
    for entry in world.schedule.living.items[1..] {
        worlds.kept(left.push(worlds.kept(entry.name.copy(memory))));
    }
    attempt.left_threads = left.items;
    // What a thread that still runs has open is no leak.
    for host in simulated.hosts {
        attempt.left_open += if left.items.count == 0 { open_count(host.registry) } else { 0 };
    }
    attempt.timeline = worlds.kept(world.timeline.copy(memory));
    attempt.timeline_dropped = world.timeline.dropped;
    return attempt;
};

const open_count := fn(registry: *live.Registry) -> u64 {
    let mut count: u64 = 0;
    let mut open := registry.walk();
    while open.next() is .some(_) limit none {
        count += 1;
    }
    return count;
};

/// Runs `body` with `context.state` as a program begins with, where the program has one, R-332.
const with_fresh_state := fn($body: fn()) {
    if platform.HAS_STATE {
        with context.state = .{} {
            body();
        }
    } else {
        body();
    }
};

/// The action or fault of the step, and how it is named.
const step_choose := fn(model: *Model($S), plan: *Plan, run: *mut Run) -> *Action(S) {
    if let .some(steps) := plan.steps {
        let wanted := steps.steps[run.step].name;
        for group in .{ model.actions, model.faults } {
            for action in group {
                if action.name == wanted {
                    return action;
                }
            }
        }
        meta.trap(.assert, f"the model has no action or fault named {wanted}, so these steps are of another");
    }
    let has_faults := not run.platform.world.faults.is_healed;
    let mut total := weight_of(model.actions);
    if has_faults {
        total += weight_of(model.faults);
    }
    meta.check(total > 0, .assert, "a model needs an action with a weight");
    let mut drawn := run.source.within(0 .. total);
    for group in .{ model.actions, model.faults } {
        for action in group {
            if drawn < action.weight {
                return action;
            }
            drawn -= action.weight;
        }
    }
    unreachable("the weights add up to their total");
};

const weight_of := fn(actions: Slice(*Action($S))) -> u64 {
    let mut total: u64 = 0;
    for action in actions {
        total += action.weight;
    }
    return total;
};

/// Runs one step with all its checks and reads what it drew.
const step_run := fn(
    model: *Model($S),
    state: *mut S,
    plan: *Plan,
    run: *mut Run,
    room: *mut Room,
    memory: *mut arena.Arena,
) -> Taken {
    let action := step_choose(model, plan, run);
    if let .some(steps) := plan.steps {
        run.source.origin = .choices(choices_of(steps.steps[run.step].draws, memory));
        run.source.position = 0;
    }
    let first := run.source.taken.items.count;
    let world := run.platform.world;
    let step := run.step;
    world.happened(.step, fn[step, action](memory) arena.print(memory, f"step {step}: {action.name}"));
    room.keep();
    world.step_begin();
    action_run(model, action, state, run, room);
    exits_tell(model, run);

    // What looks at the state is no part of the program, so nothing goes wrong with it and nobody interrupts it.
    world.checks_begin();
    for check in model.checks {
        run.at = check.name;
        world.happened(.step, fn[check](memory) arena.print(memory, f"check {check.name}"));
        let ending := run.platform.bounded(fn[check, state, run]() { check.function(state, run); });
        run.ended(ending, check.name, .trap);
    }
    let reached := digest_take(state, run, room);
    if reached.broken is .none {
        let ending := run.platform.bounded(fn() { invariants.run(); });
        let name := if ending is .returned { "" } else if let .some(broken) := invariants.broken_find() {
            broken.name
        } else {
            "invariants"
        };
        run.ended(ending, name, .invariant);
    }
    world.checks_end();
    exits_tell(model, run);
    for told in world.misuses.items {
        run.failed(.misuse, action.name, *told);
    }
    world.misuses.clear();
    room.temporary.reset();
    log.debug("simulated step", .{ step = run.step, name = action.name, digest = reached.digest });
    return .{
        step = .{ name = action.name, draws = values_of(run.source.taken.items[first..], memory) },
        digest = reached.digest,
        trail = world.trail.finish(),
    };
};

/// Fails for each program that left by itself, where the model does not say what then happens.
const exits_tell := fn(model: *Model($S), run: *mut Run) {
    if model.exited is .some(_) {
        return;
    }
    let exits := &mut run.platform.world.exits;
    for left in exits.items {
        run.failed(
            .exit,
            "exited",
            f"the program of host {left.host} left with {left.exit_code} by itself, and the model has no `exited`",
        );
    }
    exits.clear();
};

/// Runs the action, and after each power loss and each exit what the model does then. A program on one host starts again from the
/// step's beginning. Among several hosts the others went on, so nothing goes back and the action does not run again.
const action_run := fn(model: *Model($S), action: *Action(S), state: *mut S, run: *mut Run, room: *mut Room) {
    let hosts := run.platform.hosts;
    let seen := run.seen;
    for index in 0 .. hosts.count {
        seen[index] = hosts[index].power_losses;
    }
    let mut is_done := false;
    for _ in 0 ..= RESTARTS_MAX {
        let failures := run.failures.items.count;
        let mut ending: platform.Ending = .returned;
        for index in 0 .. hosts.count {
            if ending is .returned and seen[index] < hosts[index].power_losses {
                seen[index] = hosts[index].power_losses;
                ending = restarted_run(model, state, run, index);
            }
        }
        if ending is .returned {
            ending = exited_run(model, state, run);
        }
        if ending is .returned and not is_done {
            run.at = action.name;
            ending = run.platform.bounded(fn[action, state, run]() { action.function(state, run); });
            is_done = not (ending is .power_lost);
        }
        if ending is .power_lost {
            // A failure that was found before the power went is one all the same.
            if run.failures.items.count > failures {
                return;
            }
            run.platform.restarts += 1;
            is_done = hosts.count > 1;
            if hosts.count == 1 {
                room.go_back();
            }
            continue;
        }
        run.ended(ending, run.at, .trap);
        let mut is_up := model.exited is .none or run.platform.world.exits.items.count == 0;
        for index in 0 .. hosts.count {
            is_up = is_up and seen[index] == hosts[index].power_losses;
        }
        if run.failures.items.count > failures or is_up {
            return;
        }
    }
    run.failed(.trap, action.name, "the power went or a program left each time the step went on");
};

const restarted_run := fn(model: *Model($S), state: *mut S, run: *mut Run, host: u64) -> platform.Ending {
    let .some(restarted) := model.restarted else {
        let lost_count := run.platform.world.schedule.lost_count;
        if run.platform.hosts.count > 1 or lost_count > 0 {
            run.failed(
                .incomplete,
                "restarted",
                f"host {host} lost its memory and {lost_count} threads of earlier steps, and the model has no `restarted`",
            );
        }
        return .returned;
    };
    run.at = "restarted";
    let number := convert.exact(u32, host);
    return hook_run(run, number, fn[restarted, state, run, number]() { restarted(state, run, number); });
};

/// What the model does about the first exit that nobody was told of, on the host it was on.
const exited_run := fn(model: *Model($S), state: *mut S, run: *mut Run) -> platform.Ending {
    let world := run.platform.world;
    let (.some(exited), .some(left)) := (model.exited, world.exits.items |> iter.first()) else {
        return .returned;
    };
    let told := *left;
    let mut ending: platform.Ending = .returned;
    // After a power loss since then `restarted` has begun the host anew.
    if world.up_at(told.host) <= told.at {
        run.at = "exited";
        ending = hook_run(
            run,
            told.host,
            fn[exited, state, run, told]() { exited(state, run, told.host, told.exit_code); },
        );
    }
    if not (ending is .power_lost) {
        _ = world.exits.remove(0);
    }
    return ending;
};

const hook_run := fn(run: *mut Run, number: u32, $body: fn()) -> platform.Ending {
    if number == 0 {
        return run.platform.bounded(body);
    }
    let mut ended: platform.Ending = .returned;
    let whole := run.platform.bounded(fn[run, number, mut ended]() { ended = run.platform.on(number, body); });
    // The host lost its power once more, which the next round finds.
    return if whole is .returned and not (ended is .power_lost) { ended } else { whole };
};

/// Records an ending that is a failure.
const Run.ended := fn(run: *mut Run, ending: platform.Ending, name: String, kind: FailureKind) {
    switch ending {
        case .returned: {};
        case .trapped(trap): {
            // A clause that is checked where it is written traps as `predicate`, R-240.
            let found: FailureKind = if trap.kind == .predicate { .clause } else { kind };
            run.failed(found, name, trap.message, .some(trap));
        };
        case .exited(exit_code): { run.failed(.exit, name, f"the program left with {exit_code}"); };
        // No fault strikes a check, so it cut the power itself.
        case .power_lost: { run.failed(kind, name, "it cut the power, which is for an action to do"); };
    }
};

const Reached := struct {
    digest: u64;
    broken: ?digest.Broken;
};

/// Hashes the state and checks every clause on the way.
const digest_take := fn(state: *mut $S, run: *mut Run, room: *mut Room) -> Reached {
    let mut walker := digest.Walker.create(&mut room.temporary);
    run.platform.world.quietly(
        fn[state, mut walker]() {
            worlds.kept(walker.walk(state));
            if platform.HAS_STATE {
                worlds.kept(walker.walk(&context.state));
            }
        },
    );
    if let .some(broken) := walker.broken {
        run.failed(.clause, broken.type_name, broken.clause);
    }
    return .{ digest = walker.hasher.finish(), broken = walker.broken };
};

// Shrinking.

/// Looks for a shorter run with the same failure: without the steps that changed nothing, then without whole stretches
/// from the front, then with smaller draws.
const Shrinker := struct(S: type) {
    model: *Model(S);
    options: *Options;
    best: Steps;
    /// Of the state after each of `best`'s steps.
    digests: Slice(*u64);
    failure: Failure;
    runs: u32 = 0;
    deadline: time.Duration;
    /// The caller's, where `finish` leaves the best.
    memory: *mut arena.Arena;
    /// Where a candidate and its run stand, empty again for the next.
    trial: arena.Arena;
    /// Where the best run stands once there is one found: one of these two, the other empty, so that the one it replaces
    /// is given back and the arena of the caller does not hold every best there was. `holding` is the one in use.
    holds: arena.Arena[2];
    holding: u64 = 0;
    is_held: b8 = false;
};

const Shrinker.create := fn(
    model: *Model($S),
    options: *Options,
    found: Steps,
    first: *Attempt,
    failure: Failure,
    memory: *mut arena.Arena,
) -> Shrinker(S) {
    return .{
        model,
        options,
        best = found,
        digests = digests_of(first, memory),
        failure,
        deadline = context.clock.elapsed() + options.shrink.duration,
        memory,
        trial = created("shrinking", STATE_CAPACITY_BYTES),
        holds = .{ created("shrinking best", STATE_CAPACITY_BYTES), created("shrinking best", STATE_CAPACITY_BYTES) },
    };
};

const Shrinker.destroy := fn(shrinker: *mut Shrinker($S)) {
    shrinker.trial.destroy();
    shrinker.holds[0].destroy();
    shrinker.holds[1].destroy();
};

/// Leaves the best, and what goes with it, in the arena of the caller, which outlives the shrinker.
const Shrinker.finish := fn(shrinker: *mut Shrinker($S)) {
    if not shrinker.is_held {
        return;
    }
    let memory := shrinker.memory;
    shrinker.failure = failure_copy(&shrinker.failure, shrinker.failure.name, memory);
    shrinker.best = steps_copy(&shrinker.best, memory);
    shrinker.is_held = false;
};

/// The failure with its texts in `memory`, under another name.
const failure_copy := fn(failure: *Failure, name: String, memory: *mut arena.Arena) -> Failure {
    return .{
        kind = failure.kind,
        name,
        message = worlds.kept(failure.message.copy(memory)),
        step = failure.step,
        trap = if let .some(found) := failure.trap {
            let mut trap := found;
            trap.message = worlds.kept(found.message.copy(memory));
            trap.thread = worlds.kept(found.thread.copy(memory));
            .some(trap)
        } else {
            .none
        },
    };
};

const steps_copy := fn(source: *Steps, memory: *mut arena.Arena) -> Steps {
    let kept := worlds.kept(memory.push_uninitialized(Step, source.steps.count));
    for index in 0 .. kept.count {
        kept[index] = .{ name = source.steps[index].name, draws = worlds.kept(memory.copy(source.steps[index].draws)) };
    }
    return .{
        start = worlds.kept(memory.copy(source.start)),
        steps = kept,
        healed_after = source.healed_after,
        platform = source.platform,
    };
};

const digests_of := fn(attempt: *Attempt, memory: *mut arena.Arena) -> Slice(*u64) {
    let digests := worlds.kept(memory.push_uninitialized(u64, attempt.steps.items.count));
    for index in 0 .. digests.count {
        digests[index] = attempt.steps[index].digest;
    }
    return digests;
};

const Shrinker.is_done := fn(shrinker: *Shrinker($S)) -> b8 {
    return shrinker.runs >= shrinker.options.shrink.runs or context.clock.elapsed() >= shrinker.deadline;
};

const Shrinker.run := fn(shrinker: *mut Shrinker($S)) {
    shrinker.idle_drop();
    let mut width := math.max(shrinker.best.steps.count / 2, 1);
    while not shrinker.is_done() limit none {
        let is_shorter := shrinker.stretches_drop(width);
        if width == 1 and not is_shorter {
            break;
        }
        width = if width > 1 { width / 2 } else { 1 };
    }
    shrinker.draws_lower();
    log.info("simulation shrunk", .{ runs = shrinker.runs, steps = shrinker.best.steps.count });
};

/// Tries the run without the steps the state was the same after as before.
const Shrinker.idle_drop := fn(shrinker: *mut Shrinker($S)) {
    let memory := &mut shrinker.trial;
    let mut kept: Step[] = .create(memory);
    let mut healed_after := shrinker.best.healed_after;
    let last := math.subtract_saturate(shrinker.best.steps.count, 1);
    for index in 0 .. shrinker.best.steps.count {
        let is_idle := index > 0 and index < last and shrinker.digests[index] == shrinker.digests[index - 1];
        if is_idle {
            healed_after = healed_without(healed_after, shrinker.best.healed_after, index, 1);
        } else {
            worlds.kept(kept.push(shrinker.best.steps[index]));
        }
    }
    if kept.items.count < shrinker.best.steps.count {
        _ = shrinker.is_kept(shrinker.best.start, kept.items, healed_after);
    } else {
        shrinker.trial.reset();
    }
};

/// Where the faults stop once `count` steps from `first` on are gone. `original` is where they stopped with them.
const healed_without := fn(healed_after: ?u64, original: ?u64, first: u64, count: u64) -> ?u64 {
    let (.some(now), .some(was)) := (healed_after, original) else {
        return healed_after;
    };
    let before := math.min(math.subtract_saturate(was, first), count);
    return .some(math.subtract_saturate(now, before));
};

/// Tries the run without each stretch of `width` steps, from the front. Returns whether one could go.
const Shrinker.stretches_drop := fn(shrinker: *mut Shrinker($S), width: u64) -> b8 {
    let mut is_shorter := false;
    let mut first: u64 = 0;
    while first < shrinker.best.steps.count and not shrinker.is_done() limit none {
        let end := math.min(first + width, shrinker.best.steps.count);
        let mut kept: Step[] = .create(&mut shrinker.trial);
        worlds.kept(kept.append(shrinker.best.steps[..first]));
        worlds.kept(kept.append(shrinker.best.steps[end..]));
        let healed_after := healed_without(shrinker.best.healed_after, shrinker.best.healed_after, first, end - first);
        if shrinker.is_kept(shrinker.best.start, kept.items, healed_after) {
            is_shorter = true;
        } else {
            first = end;
        }
    }
    return is_shorter;
};

/// Tries 0, half and one less for every draw.
const Shrinker.draws_lower := fn(shrinker: *mut Shrinker($S)) {
    let mut has_changed := true;
    while has_changed and not shrinker.is_done() limit none {
        has_changed = false;
        for index in 0 .. shrinker.best.start.count {
            has_changed = shrinker.draw_lower(.none, index) or has_changed;
        }
        for step in 0 .. shrinker.best.steps.count {
            // A kept candidate may have fewer steps and draws than the one before it.
            let mut index: u64 = 0;
            while step < shrinker.best.steps.count and index < shrinker.best.steps[step].draws.count limit none {
                has_changed = shrinker.draw_lower(.some(step), index) or has_changed;
                index += 1;
            }
        }
    }
};

/// Lowers one draw of a step, or of the start for `.none`, as far as the failure stays.
const Shrinker.draw_lower := fn(shrinker: *mut Shrinker($S), step: ?u64, index: u64) -> b8 {
    let mut has_changed := false;
    for _ in 0 .. 64 {
        let draws := if let .some(at) := step { shrinker.best.steps[at].draws } else { shrinker.best.start };
        if index >= draws.count or draws[index] == 0 or shrinker.is_done() {
            return has_changed;
        }
        let value := draws[index];
        let mut is_lower := false;
        for candidate in .{ 0, value / 2, value - 1 } {
            // The first is the seed of how long everything takes, and no seed but 0 is simpler than another.
            let is_simpler := candidate < value and (candidate == 0 or index > 0);
            if is_simpler and shrinker.is_kept_with(step, index, candidate) {
                is_lower = true;
                break;
            }
        }
        if not is_lower {
            return has_changed;
        }
        has_changed = true;
    }
    return has_changed;
};

const Shrinker.is_kept_with := fn(shrinker: *mut Shrinker($S), step: ?u64, index: u64, value: u64) -> b8 {
    let memory := &mut shrinker.trial;
    let best := &shrinker.best;
    let .some(at) := step else {
        let start := worlds.kept(memory.copy(best.start));
        start[index] = value;
        return shrinker.is_kept(start, best.steps, best.healed_after);
    };
    let steps := worlds.kept(memory.copy(best.steps));
    let draws := worlds.kept(memory.copy(best.steps[at].draws));
    draws[index] = value;
    steps[at].draws = draws;
    return shrinker.is_kept(best.start, steps, best.healed_after);
};

/// Runs a candidate, and takes it as the best when it fails as the first did.
const Shrinker.is_kept := fn(
    shrinker: *mut Shrinker($S),
    start: Slice(*u64),
    steps: Slice(*Step),
    healed_after: ?u64,
) -> b8 {
    defer shrinker.trial.reset();
    if shrinker.is_done() {
        return false;
    }
    shrinker.runs += 1;
    let candidate: Steps = .{ start, steps, healed_after, platform = shrinker.best.platform };
    // The reruns say nothing: their lines would bury those of the run that failed.
    let attempt := silently(
        fn[shrinker, candidate]() attempt_run(
            shrinker.model,
            shrinker.options.seed,
            candidate.platform,
            .{ steps = .some(&candidate) },
            &mut shrinker.trial,
        ),
    );
    if attempt.failures.count == 0 or not attempt.failures[0].is_like(&shrinker.failure) {
        return false;
    }
    // What the attempt took may be less than it was offered, so its own record is what is kept, in the arena of the two
    // that is empty. The one that held the best until now is given back.
    let target := &mut shrinker.holds[1 - shrinker.holding];
    shrinker.failure = failure_copy(&attempt.failures[0], shrinker.failure.name, target);
    let kept := worlds.kept(target.push_uninitialized(Step, attempt.steps.items.count));
    for index in 0 .. kept.count {
        let taken := attempt.steps[index].step;
        kept[index] = .{ name = taken.name, draws = worlds.kept(target.copy(taken.draws)) };
    }
    shrinker.best = .{
        start = worlds.kept(target.copy(attempt.start)),
        steps = kept,
        healed_after = attempt.healed_after,
        platform = candidate.platform,
    };
    shrinker.digests = digests_of(&attempt, target);
    shrinker.holds[shrinker.holding].reset();
    shrinker.holding = 1 - shrinker.holding;
    shrinker.is_held = true;
    return true;
};

/// Runs `body` with a logger that keeps nothing, its threads too.
const silently := fn($body: fn() -> $R) -> R {
    let mut levels: log.Levels = .{ level = .error };
    let mut quiet: log.Logger = .{
        write = fn(_, _) {},
        flush = fn(_) {},
        levels = &mut levels,
        state = context.logger.state,
    };
    let mut defaults: contexts.Defaults = .{ logger = &mut quiet, profiler = context.defaults.profiler };
    with context.logger = &mut quiet {
        with context.defaults = &mut defaults {
            return body();
        }
    }
};

// The artifact.

/// Writes the run as a test that needs no seed. A machine without a disk to write to keeps the finding alone.
const artifact_write := fn(
    stem: String,
    name: String,
    seed: u64,
    steps: *Steps,
    result: *Outcome,
    site: meta.Location,
    memory: *mut arena.Arena,
) -> ?String {
    let path := worlds.kept(arena.print(memory, f"{stem}.nl"));
    let mut lines := text.Buffer.create(memory);
    worlds.kept(artifact_text(&mut lines, name, symbol_of(name), seed, steps, result, site));
    return file_put(path, lines.view());
};

const symbol_of := fn(name: String) -> String {
    return if context.test.symbol.count > 0 { context.test.symbol } else { name };
};

/// The path of what a failing run leaves, but for its ending, R-339.
const stem_of := fn(name: String, seed: u64, memory: *mut arena.Arena) -> String {
    let file_name := worlds.kept(text.replace(memory, symbol_of(name), "/", "."));
    return worlds.kept(arena.print(memory, f"{ARTIFACT_DIRECTORY}/{file_name}-{seed:0>16x}"));
};

const file_put := fn(path: String, contents: String) -> ?String {
    let made := file.Directory.create(ARTIFACT_DIRECTORY, .{});
    if made is .error(_) or file.write(path, contents) is .error(_) {
        log.warn("what a failing run leaves could not be written", .{ path });
        return .none;
    }
    return .some(path);
};

/// The whole timeline of the shortest run, a line for each event, for a person to read from its end.
const timeline_write := fn(stem: String, seed: u64, result: *Outcome, memory: *mut arena.Arena) -> ?String {
    let mut lines := text.Buffer.create(memory);
    worlds.kept(timeline_text(&mut lines, seed, result));
    return file_put(worlds.kept(arena.print(memory, f"{stem}.txt")), lines.view());
};

const timeline_text := fn(lines: *mut text.Buffer, seed: u64, result: *Outcome) -> Result(void, arena.OutOfMemory) {
    lines.write(f"seed 0x{seed:0>16x}, {result.steps.count} steps. Races on plain memory were not looked for.\n")!;
    if let .some(failure) := result.failure {
        lines.write(f"{failure.kind} {failure.name} in step {failure.step}: {failure.message}\n")!;
        if let .some(trap) := failure.trap {
            lines.write(f"trapped as {trap.kind} at {trap.site} on thread {trap.thread} of host {trap.host}\n")!;
            lines.write(f"{trap.stack}\n")!;
        }
    }
    if let .some(step) := result.parts_at {
        lines.write(f"The run went another way in step {step} when it ran again, so its seed does not fix it.\n")!;
    }
    lines.write("\ncrossing  since the start  thread  what\n")!;
    for event in result.timeline {
        lines.write(f"{event}\n")!;
    }
};

const artifact_text := fn(
    lines: *mut text.Buffer,
    name: String,
    symbol: String,
    seed: u64,
    steps: *Steps,
    result: *Outcome,
    site: meta.Location,
) -> Result(void, arena.OutOfMemory) {
    lines.write(f"// {symbol}, seed 0x{seed:0>16x}\n")!;
    if let .some(failure) := result.failure {
        let first_line := text.lines(failure.message).next().or("");
        lines.write(f"// {failure.kind} {failure.name}: {first_line}\n")!;
    }
    lines.write(f"// It belongs into {site.file}, whose `{name}` it runs, with these two among its imports.\n")!;
    lines.write("const sim := scope \"std/sim\";\nconst time := scope \"std/time\";\n\n")!;
    let mut has_programs := steps.platform.programs.count > 0;
    for host in steps.platform.hosts {
        has_programs = has_programs or host.programs.count > 0;
    }
    if has_programs {
        lines.write("// The `programs` are functions, which have to be named by hand.\n")!;
    }
    lines.write("#test\nconst simulation_regression := fn() \{\n")!;
    lines.write(f"    let replayed := sim.replay(\n        {name},\n        .\{\n            start = .\{")!;
    draws_write(lines, steps.start)!;
    lines.write("},\n            steps = .{\n")!;
    for step in steps.steps {
        lines.write(f"                .\{ name = {step.name:?}, draws = .\{")!;
        draws_write(lines, step.draws)!;
        lines.write("} },\n")!;
    }
    lines.write("            },\n")!;
    if let .some(healed_after) := steps.healed_after {
        lines.write(f"            healed_after = {healed_after},\n")!;
    }
    machine_write(lines, &steps.platform)!;
    lines.write("        },\n    );\n    assert replayed.failures == 0;\n};\n")!;
};

const draws_write := fn(lines: *mut text.Buffer, draws: Slice(*u64)) -> Result(void, arena.OutOfMemory) {
    let mut separator := " ";
    for draw in draws {
        lines.write(f"{separator}{draw}")!;
        separator = ", ";
    }
    lines.write(if draws.count > 0 { " " } else { "" })!;
};

/// The options of the machine that differ from its defaults, as fields of one literal.
const machine_write := fn(
    lines: *mut text.Buffer,
    machine: *platform.PlatformOptions,
) -> Result(void, arena.OutOfMemory) {
    let plain: platform.PlatformOptions = .{ seed = machine.seed };
    lines.write("            platform = .{\n")!;
    fields_write(lines, machine, &plain, "                ")!;
    lines.write("            },\n")!;
};

/// Each field that is not as in `plain`, on a line of its own.
const fields_write := fn(
    lines: *mut text.Buffer,
    value: *$T,
    plain: *T,
    indent: String,
) -> Result(void, arena.OutOfMemory) {
    unroll for field in meta.fields(T) {
        if field.name != "programs" {
            let part := meta.field_get(*value, field);
            let default := meta.field_get(*plain, field);
            if f"{part:?}" != f"{default:?}" {
                lines.write(f"{indent}{field.name} = ")!;
                literal_write(lines, &part)!;
                lines.write(",\n")!;
            }
        }
    }
};

/// The value as source that reads back as it. `{value:?}` names types by names the reader's file does not have.
const literal_write := fn(lines: *mut text.Buffer, value: *$T) -> Result(void, arena.OutOfMemory) {
    if T == time.Duration {
        return lines.write(f"time.nanoseconds({value.nanoseconds()})");
    }
    if T == String {
        return lines.write(f"{*value:?}");
    }
    if meta.generic(T) == Slice {
        lines.write(".{ ")!;
        for index in 0 .. value.count {
            literal_write(lines, &value[index])!;
            lines.write(", ")!;
        }
        return lines.write("}");
    }
    if meta.generic(T) == Range {
        literal_write(lines, &value.start)!;
        lines.write(" .. ")!;
        return literal_write(lines, &value.end);
    }
    switch meta.kind(T) {
        case .struct: {
            lines.write(".{ ")!;
            unroll for field in meta.fields(T) {
                if field.name != "programs" {
                    let part := meta.field_get(*value, field);
                    lines.write(f"{field.name} = ")!;
                    literal_write(lines, &part)!;
                    lines.write(", ")!;
                }
            }
            lines.write("}")!;
        };
        case .array: {
            lines.write(".{ ")!;
            for index in 0 .. value.count {
                let element := value[index];
                literal_write(lines, &element)!;
                lines.write(", ")!;
            }
            lines.write("}")!;
        };
        case .union: {
            lines.write(f".{meta.type_info(T).variants[meta.enum_value(meta.variant(*value))].name}")!;
            unroll for variant in meta.variants(T) {
                if variant.type != void {
                    if let .some(payload) := meta.variant_get(value, variant) {
                        lines.write("(")!;
                        literal_write(lines, payload)!;
                        lines.write(")")!;
                    }
                }
            }
        };
        case _: { lines.write(f"{*value}")!; };
    }
};

// Seeds.

/// `count` seeds derived from the test's own, R-332.
pub const seeds := fn(count: u64) -> Seeds {
    return .{ count, first = context.test.seed };
};

pub const Seeds := struct {
    count: u64;
    first: u64;
    position: u64 = 0;
};

pub const Seeds.Item := u64;

pub const Seeds.next := fn(walked: *mut Seeds) -> ?u64 {
    if walked.position == walked.count {
        return .none;
    }
    walked.position += 1;
    return .some(sources.mix(walked.first +% walked.position *% sources.GOLDEN));
};

pub const Seeds.walk := fn(walked: Seeds) -> Seeds {
    return walked;
};
