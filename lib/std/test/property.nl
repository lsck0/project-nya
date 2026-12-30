//! One test from its first input to its report: draws the inputs, runs each in a context of its own, and shrinks the
//! first that fails, R-166, R-334.
scope property;

const allocation := scope "std/allocation";
const arena := scope "std/arena";
const contexts := scope "std/context";
const convert := scope "std/convert";
const error := scope "std/error";
const hash := scope "std/hash";
const invariants := scope "std/test/invariant";
const io := scope "std/io";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const profile := scope "std/profile";
const random := scope "std/random";
const report := scope "std/test/report";
const sim := scope "std/sim";
const draw := scope "std/test/source";
const file := scope "std/file";
const slice := scope "std/slice";
const text := scope "std/text";
const terminals := scope "std/sim/terminal";
const thread := scope "std/thread";
const time := scope "std/time";
const types := scope "std/types";

const CASE_BYTES_MAX: u64 = 1 << 32;

const CLAUSE_BYTES_MAX: u64 = 1024;

/// R-339's budget.
const SHRINK_RUNS_MAX: u64 = 10000;
const SHRINK_SECONDS_MAX: s64 = 10;

/// A test of parameters with at most this many values together runs on every one, R-375.
const WALKED_MAX: u64 = 65536;

pub const Plan := struct {
    /// The seed of the first case, and of every other through it.
    seed: u64;
    cases: u32;
    /// A corpus entry, whose bytes are the choices of the one case.
    input: ?Slice(*u8) = .none;
    /// The seed came from a `repro`, so only its own case runs.
    is_replay: b8 = false;
    /// The trap a `#traps` test names. What it leaves behind is no leak, and its trap is not shrunk.
    traps: ?meta.TrapKind = .none;
    /// Where the runner hears of failed checks and output while the test runs.
    link: *mut report.Link;
};

/// What the running case tells the calls it makes, `testing.check` and `sim.run` among them.
#context.Field.{ name = "test" }
pub const Running := struct {
    findings: ?*mut report.Findings = .none;
    link: ?*mut report.Link = .none;
    seed: u64 = 0;
    source: ?*mut draw.Source = .none;
    /// Where the files a test keeps go, named after it.
    symbol: String = "";
    /// The run that tells of the case: its inputs are written out and a contract logs its arguments. The others, which
    /// are nearly all of them, skip that, as only the report shows it.
    is_rendering: b8 = false;
};

/// Whether the running test keeps as many findings as it prints, so that a check that fails once more only counts.
@trace(false)
pub const is_findings_full := fn() -> b8 {
    let .some(findings) := context.test.findings else {
        return false;
    };
    return findings.is_full();
};

/// Counts a finding of the running test that `is_findings_full` says nobody prints.
@trace(false)
pub const finding_skip := fn() {
    if let .some(findings) := context.test.findings {
        findings.skip();
    }
};

/// Adds a finding to the running test from any of its threads that was given its context.
pub const finding_add := fn(kind: report.FindingKind, message: String, site: meta.Location) {
    let running := context.test;
    let .some(findings) := running.findings else {
        // Outside of a test there is nobody to tell, so a check is an assert.
        meta.trap(.assert, message);
    };
    if findings.is_full() {
        findings.skip();
        return;
    }
    if let .some(link) := running.link {
        link.found(message);
    }
    if findings.add_at(kind, message, slice.of_one(&site), running.seed) is .error(_) {
        io.eprintln(f"no memory is left for the finding: {message}");
    }
};

/// What one case came to.
const Attempt := struct {
    /// The choices that make this case again.
    choices: Slice(*draw.Choice);
    rejected_by: ?String;
    findings: report.Findings;
    trap: ?meta.Trap;
    observed: ?report.Report;
    inputs: Slice(*String);
    output: Slice(*terminals.Part);
    memory_peak_bytes: u64;
};

/// The memory every case of a test uses in turn, each from empty. Threads of the test find, log and print at the same
/// moment, so each of the three has an arena of its own, which only its own lock lets anybody push into; the runner's
/// thread alone pushes into the test's `memory`, and copies there what is to stay.
///
/// What a case would make anew is made once and emptied between cases: the capture of its log, which the case's `with`
/// gives to the context, and the profiler, whose threads keep their memory.
const Room := struct {
    allocator: arena.Arena;
    temporary: arena.Arena;
    finding: arena.Arena;
    logging: arena.Arena;
    printing: arena.Arena;
    findings: report.Findings;
    captured: *mut log.Capture;
    profiler: profile.Profiler;
};

const Room.create := fn(room: *mut Room, memory: *mut arena.Arena) -> Result(void, error.Error) {
    let budget_bytes_per_reset: ?u64 = .some(TEMPORARY_BUDGET_BYTES);
    room.allocator = arena.Arena.create(.{ name = "case", capacity_bytes = CASE_BYTES_MAX })!;
    defer(.error) room.allocator.destroy();
    room.temporary = arena.Arena.create(
        .{ name = "case temporary", capacity_bytes = CASE_BYTES_MAX, budget_bytes_per_reset },
    )!;
    defer(.error) room.temporary.destroy();
    room.finding = arena.Arena.create(.{ name = "case findings", capacity_bytes = CASE_BYTES_MAX })!;
    defer(.error) room.finding.destroy();
    room.logging = arena.Arena.create(.{ name = "case log", capacity_bytes = CASE_BYTES_MAX })!;
    defer(.error) room.logging.destroy();
    room.printing = arena.Arena.create(.{ name = "case output", capacity_bytes = CASE_BYTES_MAX })!;
    defer(.error) room.printing.destroy();
    room.captured = log.Capture.create(&mut room.logging)!;
    room.profiler = profile.Profiler.create(memory)!;
    room.findings = report.Findings.create(&mut room.finding);
};

const Room.destroy := fn(room: *mut Room) {
    room.profiler.destroy();
    room.allocator.destroy();
    room.temporary.destroy();
    room.finding.destroy();
    room.logging.destroy();
    room.printing.destroy();
};

const TEMPORARY_BUDGET_BYTES: u64 = 1 << 26;

/// Runs `target` as `plan` says and fills in `told`. Everything `told` holds afterwards stands in `memory`.
pub const run := fn(
    $target: meta.Declaration,
    plan: *Plan,
    told: *mut report.Report,
    memory: *mut arena.Arena,
) -> Result(void, error.Error) {
    let mut room := meta.unwritten(Room);
    room.create(memory)!;
    defer room.destroy();

    let has_parameters := meta.parameters(target).count > 0;
    let walks := has_parameters and is_walkable(target) and plan.input is .none;
    let count := if walks {
        WALKED_MAX
    } else if has_parameters and not plan.is_replay and plan.input is .none {
        // Drawn again for each rejected case, at most as often as there are cases, R-166.
        u64.(plan.cases) * 2 + 1
    } else {
        1
    };
    // Both are filled between a mark and its rewind, so their room is taken before the first.
    let mut next: draw.Choice[] = .create(memory);
    next.reserve(draw.CHOICES_MAX)!;
    let mut rejected_by := text.Buffer.create(memory);
    rejected_by.reserve(CLAUSE_BYTES_MAX)!;
    let mut ran: u64 = 0;
    let mut rejected: u64 = 0;
    for index in 0 .. count {
        if not walks and has_parameters and ran == plan.cases {
            break;
        }
        // The first case has the test's own seed, so that a `repro` naming a case's seed runs that case alone. A walk
        // is short and fails at the same input each time, so it keeps one seed and its `repro` walks again.
        let seed := if index == 0 or walks { plan.seed } else { draw.mix(plan.seed +% index *% draw.GOLDEN) };
        let mark := memory.scope_begin();
        let mut source := if walks {
            draw.Source.from_choices(next.items, memory)
        } else if let .some(bytes) := plan.input {
            draw.Source.from_bytes(bytes, memory)
        } else {
            draw.Source.from_seed(seed, memory)
        };
        let attempt := attempt_run(target, plan, seed, &mut source, &mut room, memory, false)!;
        output_write(told, plan, &attempt);
        told.memory_peak_bytes = math.max(told.memory_peak_bytes, attempt.memory_peak_bytes);
        if let .some(clause) := attempt.rejected_by {
            rejected += 1;
            rejected_by.reset();
            rejected_by.write(text.truncate(clause, CLAUSE_BYTES_MAX))!;
        } else {
            ran += 1;
        }
        if attempt.findings.count > 0 {
            told.seed = seed;
            failure_tell(target, plan, &attempt, &mut room, told, memory)!;
            break;
        }
        if walks and not choices_next(&mut next, attempt.choices)! {
            break;
        }
        memory.scope_end(mark);
    }
    told.cases = ran;
    told.rejected = rejected;
    if told.verdict == .passed and ran == 0 {
        let mut findings := report.Findings.create(memory);
        let message := f"every drawn input broke `{rejected_by.view()}`, so the test ran on nothing";
        findings.add(.rejected, message, .{}, plan.seed)!;
        told.verdict = .failed;
        told.findings = findings.items.items;
    } else if told.verdict == .passed and not walks and rejected > ran {
        let mut findings := report.Findings.create(memory);
        let message := f"{rejected} of {ran + rejected} drawn inputs broke `{rejected_by.view()}`; draw them inside \
            it, with a comparison against a constant or an attached `arbitrary`";
        findings.add(.rejected, message, .{}, plan.seed)!;
        told.verdict = .failed;
        told.findings = findings.items.items;
    }
};

const is_walkable := fn($target: meta.Declaration) -> b8 {
    let mut values: u64 = 1;
    unroll for parameter in meta.parameters(target) {
        switch types.cardinality(parameter.type) {
            case .finite(count): {
                if count > WALKED_MAX or values * convert.exact(u64, count) > WALKED_MAX {
                    return false;
                }
                values = values * convert.exact(u64, count);
            };
            case .unbounded: {
                return false;
            };
        }
    }
    return true;
};

/// The choices after `taken` in counting order, the last one counting fastest; false past the last sequence. This
/// walks a tree of choices of any shape, since a changed choice drops all that came after it.
const choices_next := fn(next: *mut draw.Choice[], taken: Slice(*draw.Choice)) -> Result(b8, arena.OutOfMemory) {
    let mut kept := taken.count;
    if kept > draw.CHOICES_MAX {
        // Only a simulation makes so many, and nobody walks all of its runs.
        return false;
    }
    while kept > 0 limit iterations draw.CHOICES_MAX + 1 {
        let choice := taken[kept - 1];
        if choice.value < choice.most {
            next.clear();
            next.append(taken[0 .. kept - 1])!;
            next.push(.{ value = choice.value + 1, most = choice.most })!;
            return true;
        }
        kept -= 1;
    }
    return false;
};

/// Runs one case in a context of its own: memory, log, spans, random numbers and output all start empty, R-334.
const attempt_run := fn(
    $target: meta.Declaration,
    plan: *Plan,
    seed: u64,
    source: *mut draw.Source,
    room: *mut Room,
    memory: *mut arena.Arena,
    is_rendering: b8,
) -> Result(Attempt, error.Error) {
    room.allocator.reset();
    room.temporary.reset();
    room.findings.reset();
    room.captured.reset();
    room.printing.reset();
    room.profiler.reset();

    let mut attempt := Attempt.{
        choices = .{},
        rejected_by = .none,
        findings = .create(memory),
        trap = .none,
        observed = .none,
        inputs = .{},
        output = .{},
        memory_peak_bytes = 0,
    };
    let mut terminal := sim.terminal(.{ memory = .some(&mut room.printing), is_lined = true });
    let captured := room.captured;
    plan.link.log_set(.some(captured));
    defer plan.link.log_set(.none);
    // What the case starts logs and traces here, too.
    let mut defaults: contexts.Defaults = .{ logger = captured.logger(), profiler = &mut room.profiler };
    let before := report.Before.{
        opened_count = context.live.opened_count,
        double_release_count = context.live.double_release_count,
        allocations = context.allocations.snapshot(memory)!,
    };

    with context.allocator = &mut room.allocator {
        with context.temporary = &mut room.temporary {
            with context.output = &mut terminal.output {
                with context.logger = defaults.logger {
                    with context.profiler = defaults.profiler {
                        with context.defaults = &mut defaults {
                            with context.random = random.create(.{ seed }) {
                                with context.test = .{
                                    findings = .some(&mut room.findings),
                                    link = .some(plan.link),
                                    seed,
                                    source = .some(source),
                                    symbol = target.symbol,
                                    is_rendering,
                                } {
                                    with context.invariants = .{} {
                                        with context.hash_key = hash.KEY_FIXED {
                                            let findings := &mut room.findings;
                                            case_run(target, source, findings, &mut attempt, memory, is_rendering)!;
                                            case_end(plan, &before, seed, findings, &mut attempt, memory)!;
                                            // What stands behind the last line ending. A frame the trap left may
                                            // have the stream, so its lock is not waited for.
                                            io.flush_crashed();
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    attempt.findings = room.findings.copied(memory)!;
    attempt.choices = memory.copy(source.taken.items)!;
    attempt.rejected_by = source.rejected_by;
    attempt.output = terminal.parts(memory)!;
    attempt.memory_peak_bytes = room.allocator.statistics().peak_bytes + room.temporary.statistics().peak_bytes;
    return attempt;
};

const case_run := fn(
    $target: meta.Declaration,
    source: *mut draw.Source,
    findings: *mut report.Findings,
    attempt: *mut Attempt,
    memory: *mut arena.Arena,
    is_rendering: b8,
) -> Result(void, error.Error) {
    let .some(arguments) := arguments_draw(target, source) else {
        return;
    };
    if let .some(clause) := meta.clause_broken(target, &arguments) {
        source.reject(meta.source(clause));
        return;
    }
    // Read before the call, which may write through a pointer it is given. Only the run that tells of the case reads
    // them, since the others are not reported.
    if is_rendering {
        attempt.inputs = arguments_text(target, &arguments, memory)!;
    }

    let mut returned: ?error.Error = .none;
    attempt.trap = bounded(
        fn[arguments, mut returned]() {
            if meta.result(target) == void {
                target(..arguments);
            } else if let .error(failure) := target(..arguments) {
                returned = .some(failure);
            }
            invariants.run();
        },
    );
    if let .some(trapped) := &mut attempt.trap {
        // Its texts stand in the case's own temporary memory, which the next case resets.
        trapped.message = trapped.message.copy(memory)!;
        trap_tell(trapped, findings, memory)!;
    }
    if let .some(failure) := returned {
        let mut stack: String[] = .create(memory);
        for step in failure.trace.walk() {
            let at := step.site;
            stack.push(arena.print(memory, f"{at.file}:{at.line}:{at.column}")!)!;
        }
        findings.add(.error, f"{failure.name}: {failure.message}", slice.of_one(&stack.items), context.test.seed)!;
    }
};

const trap_tell := fn(
    trapped: *meta.Trap,
    findings: *mut report.Findings,
    memory: *mut arena.Arena,
) -> Result(void, arena.OutOfMemory) {
    let mut stack: String[] = .create(memory);
    for frame in trapped.stack {
        stack.push(arena.print(memory, f"{frame}")!)!;
    }
    let seed := context.test.seed;
    if let .some(broken) := invariants.broken_find() {
        let message := f"{invariants.failure_text(broken)}: {trapped.message}";
        findings.add(.invariant, message, slice.of_one(&stack.items), seed)!;
    } else {
        findings.add(.trap, f"{trapped.kind}: {trapped.message}", slice.of_one(&stack.items), seed)!;
    }
    // Nothing ran after the trap, so a lock still taken has nobody left to release it.
    for held in thread.held_locks() {
        findings.add_at(.lock_held, f"the trap left {held.name} locked", slice.of_one(&held.site), seed)!;
    }
};

/// The leak check and what the case leaves to see. It has a boundary too, since a broken object may trap when it is
/// read, and that is this case's failure, R-334.
const case_end := fn(
    plan: *Plan,
    before: *report.Before,
    seed: u64,
    findings: *mut report.Findings,
    attempt: *mut Attempt,
    memory: *mut arena.Arena,
) -> Result(void, error.Error) {
    let mut is_full := false;
    let trapped := bounded(
        fn[plan, before, seed, findings, attempt, memory, mut is_full]() {
            if plan.traps is .none and report.leaks_find(findings, before, seed) is .error(_) {
                is_full = true;
            }
            if findings.total() > 0 {
                let mut observed := meta.zero(report.Report);
                if observed.observe(before.opened_count, memory) is .error(_) {
                    is_full = true;
                }
                attempt.observed = .some(observed);
            }
        },
    );
    if let .some(broken) := trapped {
        findings.add(.leak, f"the leak check trapped: {broken.kind}: {broken.message}", .{}, seed)!;
    }
    if is_full {
        findings.add(.leak, "the report has no memory left, so it is cut short", .{}, seed)!;
    }
};

/// Runs `body`; a sound trap in it comes back here with nothing in between run, R-334. The trap's texts stand in
/// `context.temporary` until its next reset.
pub const bounded := fn($body: fn()) -> ?meta.Trap {
    let trapped := trap_taken(body);
    if trapped is .some(_) {
        allocation.changes_forget();
    }
    return trapped;
};

@intrinsic("testing.bounded", .{ effect = true })
const trap_taken := fn($body: fn()) -> ?meta.Trap;

const Arguments := fn($target: meta.Declaration) -> type {
    return meta.tuple_make(meta.parameters(target));
};

const arguments_draw := fn($target: meta.Declaration, source: *mut draw.Source) -> ?Arguments(target) {
    let mut arguments := meta.unwritten(Arguments(target));
    unroll for parameter in meta.parameters(target) {
        let bounds := draw.bounds_of(meta.clause(target), parameter, &arguments);
        meta.field_set(&mut arguments, parameter, source.bounded(parameter.type, bounds)?);
    }
    return .some(arguments);
};

const arguments_text := fn(
    $target: meta.Declaration,
    arguments: *Arguments(target),
    memory: *mut arena.Arena,
) -> Result(Slice(*String), arena.OutOfMemory) {
    let mut lines: String[] = .create(memory);
    unroll for parameter in meta.parameters(target) {
        let value := meta.field_get(*arguments, parameter);
        lines.push(arena.print(memory, f"{parameter.name}: {parameter.type} = {value:?}")!)!;
    }
    return lines.items;
};

/// What the test itself wrote, as events of their own, so that it never mixes with the runner's lines, R-336.
const output_write := fn(told: *report.Report, plan: *Plan, attempt: *Attempt) {
    for part in attempt.output {
        plan.link.output(told.test, f"{part.stream}", part.text);
    }
};

/// Whether the test did nothing but trap as its `#traps` says. A check that failed before the trap still fails it.
pub const is_expected := fn(
    traps: ?meta.TrapKind,
    trapped: ?meta.TrapKind,
    findings: Slice(*report.Finding),
    findings_more: u64,
) -> b8 {
    if traps is .none or trapped != traps or findings_more > 0 {
        return false;
    }
    for finding in findings {
        // The last two are the trap's own: an invariant that broke, and a lock its frames held.
        if finding.kind != .trap and finding.kind != .invariant and finding.kind != .lock_held {
            return false;
        }
    }
    return true;
};

// Shrinking.

/// Two failures are one when they are of one kind at one place; anything else found on the way is another fault, and
/// following it would lose the first.
const identity_of := fn(attempt: *Attempt) -> u64 {
    let first := &attempt.findings.items[0];
    if let .some(trapped) := attempt.trap {
        let at := trapped.site;
        return hash.of((first.kind, at.file, at.line, at.column));
    }
    if first.stacks.count > 0 and first.stacks[0].count > 0 {
        return hash.of((first.kind, first.stacks[0][0]));
    }
    return hash.of(first.kind);
};

const Shrinker := struct {
    best: draw.Choice[];
    candidate: draw.Choice[];
    identity: u64;
    runs: u64 = 0;
    steps: u64 = 0;
    deadline: time.Duration;
    /// The room in `best` and `candidate`.
    choices_max: u64;
};

/// The choices as a source that draws no more than there is room for.
const Shrinker.source_of := fn(
    shrinker: *Shrinker,
    choices: Slice(*draw.Choice),
    memory: *mut arena.Arena,
) -> draw.Source {
    let mut source := draw.Source.from_choices(choices, memory);
    source.choices_max = shrinker.choices_max;
    source.is_limit_fixed = true;
    return source;
};

const Shrinker.is_done := fn(shrinker: *Shrinker) -> b8 {
    return shrinker.runs >= SHRINK_RUNS_MAX or context.clock.elapsed() >= shrinker.deadline;
};

/// Runs the candidate, and keeps it when it fails the same way.
const Shrinker.is_kept := fn(
    shrinker: *mut Shrinker,
    $target: meta.Declaration,
    plan: *Plan,
    seed: u64,
    room: *mut Room,
    memory: *mut arena.Arena,
) -> Result(b8, error.Error) {
    if shrinker.is_done() {
        return false;
    }
    shrinker.runs += 1;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut source := shrinker.source_of(shrinker.candidate.items, memory);
    let attempt := attempt_run(target, plan, seed, &mut source, room, memory, false)!;
    if attempt.findings.count == 0 or identity_of(&attempt) != shrinker.identity {
        return false;
    }
    // What was really drawn, which may be fewer choices than the candidate holds.
    shrinker.best.clear();
    shrinker.best.append(attempt.choices)!;
    shrinker.steps += 1;
    return true;
};

/// Makes the sequence shorter, then each choice smaller, until a whole round changes nothing. Shorter and smaller is
/// simpler for every type, since that is how `Source` draws.
const Shrinker.run := fn(
    shrinker: *mut Shrinker,
    $target: meta.Declaration,
    plan: *Plan,
    seed: u64,
    room: *mut Room,
    memory: *mut arena.Arena,
) -> Result(void, error.Error) {
    let mut steps_before := u64.maximum;
    while steps_before != shrinker.steps and not shrinker.is_done() limit iterations SHRINK_RUNS_MAX {
        steps_before = shrinker.steps;
        for width in .{ 32, 8, 4, 2, 1 } {
            let mut end := shrinker.best.items.count;
            while end >= width and not shrinker.is_done() limit none {
                shrinker.candidate.clear();
                shrinker.candidate.append(shrinker.best.items[0 .. end - width])!;
                shrinker.candidate.append(shrinker.best.items[end..])!;
                _ = shrinker.is_kept(target, plan, seed, room, memory)!;
                end = math.min(end - 1, shrinker.best.items.count);
            }
        }
        let mut index: u64 = 0;
        while index < shrinker.best.items.count and not shrinker.is_done() limit none {
            // The smallest value that still fails, found by halving the distance to the largest known not to.
            let mut passes: u64 = 0;
            let mut fails := shrinker.best.items[index].value;
            let mut tried: u64 = 0;
            while tried < fails and index < shrinker.best.items.count limit iterations 66 {
                shrinker.candidate.clear();
                shrinker.candidate.append(shrinker.best.items)!;
                shrinker.candidate[index].value = tried;
                if shrinker.is_kept(target, plan, seed, room, memory)! {
                    fails = tried;
                    tried = passes;
                } else {
                    passes = tried + 1;
                }
                tried = passes + (fails - passes) / 2;
            }
            index += 1;
        }
    }
};

/// Shrinks what failed and tells of the smallest case, run once more to have its values, log and spans.
const failure_tell := fn(
    $target: meta.Declaration,
    plan: *Plan,
    first: *Attempt,
    room: *mut Room,
    told: *mut report.Report,
    memory: *mut arena.Arena,
) -> Result(void, error.Error) {
    let mut shrinker := Shrinker.{
        best = .create(memory),
        candidate = .create(memory),
        identity = identity_of(first),
        deadline = context.clock.elapsed() + time.seconds(SHRINK_SECONDS_MAX),
        // A changed case may draw more than the first did.
        choices_max = math.max(draw.CHOICES_MAX, first.choices.count * 2),
    };
    // Filled between a mark and its rewind, so the room is taken now.
    shrinker.best.reserve(shrinker.choices_max)!;
    shrinker.candidate.reserve(shrinker.choices_max)!;
    shrinker.best.append(first.choices)!;
    let mut last := *first;
    let first_trap: ?meta.TrapKind = if let .some(trapped) := &first.trap { .some(trapped.kind) } else { .none };
    let more := first.findings.count - first.findings.items.items.count;
    let is_wanted := not plan.link.has_found() and
        is_expected(plan.traps, first_trap, first.findings.items.items, more);
    if first.choices.count > 0 and not is_wanted {
        shrinker.run(target, plan, told.seed, room, memory)!;
        let mut source := shrinker.source_of(shrinker.best.items, memory);
        last = attempt_run(target, plan, told.seed, &mut source, room, memory, true)!;
        if last.findings.count == 0 {
            // The same choices passed this time: the test depends on something its seed does not fix.
            last = *first;
            let mut again := shrinker.source_of(first.choices, memory);
            last.inputs = attempt_run(target, plan, told.seed, &mut again, room, memory, true)!.inputs;
            let message := "the same choices passed when run again; the test reads something its seed does not fix, \
                such as an address, the wall clock or a race";
            last.findings.add(.check, message, .{}, told.seed)!;
        }
    } else if first.choices.count > 0 {
        // A run writes no inputs out, so the case that is told of is run once more for them.
        let mut again := shrinker.source_of(first.choices, memory);
        last.inputs = attempt_run(target, plan, told.seed, &mut again, room, memory, true)!.inputs;
    }
    if let .some(observed) := last.observed {
        told.logs = observed.logs;
        told.spans = observed.spans;
        told.objects = observed.objects;
        told.metrics = observed.metrics;
    }
    if let .some(trapped) := last.trap {
        told.trapped = .some(.{ kind = trapped.kind });
    }
    told.verdict = .failed;
    told.findings = last.findings.items.items;
    told.findings_more = last.findings.count - last.findings.items.items.count;
    told.inputs = last.inputs;
    told.shrink_runs = shrinker.runs;
    told.shrink_steps = shrinker.steps;
    if last.choices.count > 0 and not is_wanted {
        // The finding is what matters, so a disk that is full or read-only takes nothing from it.
        switch artifact_write(target, &last, told, memory) {
            case .value(path): { told.artifact = .some(path); };
            case .error(failure): {
                let reason := f"out/test: {failure.name}: {failure.message}";
                told.artifact_failure = .some(reason.copy(memory).or("out/test: no memory is left"));
            };
        }
    }
};

/// The shrunk case as a `#test` without parameters, ready to paste. Its inputs are the literals: `{x:?}` prints; the
/// choices stand above them, for a type whose debug form is no literal.
const artifact_write := fn(
    $target: meta.Declaration,
    attempt: *Attempt,
    told: *report.Report,
    memory: *mut arena.Arena,
) -> Result(String, error.Error) {
    let mut lines := text.Buffer.create(memory);
    lines.write(f"// {told.test}\n// {told.findings[0].kind}: ")!;
    lines.write(text.lines(told.findings[0].message).next().or(""))!;
    lines.write(f"\n// seed 0x{told.seed:0>16x}, choices")!;
    for choice in attempt.choices {
        lines.write(f" {choice.value}/{choice.most}")!;
    }
    lines.write(f"\n#test\nconst {target.name}_regression := fn() -> Result(void, error.Error) \{\n")!;
    for input in attempt.inputs {
        lines.write(f"    let {input};\n")!;
    }
    lines.write(f"    {target.name}(")!;
    let mut separator := "";
    unroll for parameter in meta.parameters(target) {
        lines.write(f"{separator}{parameter.name}")!;
        separator = ", ";
    }
    lines.write(if meta.result(target) == void { ");\n};\n" } else { ")!;\n};\n" })!;

    let path := arena.print(memory, f"out/test/{hash.of(told.test):0>16x}-{told.seed:0>16x}.nl")!;
    file.Directory.create("out/test", .{})!;
    file.write(path, lines.view())!;
    return path;
};

/// `testing.contract`, R-320: the function's own clauses are the property. Its cases run inside those of the test that
/// calls it, on the same source, and the first that fails is that test's failure.
pub const contract := fn($function: meta.Declaration, cases: u32, site: meta.Location) {
    let running := context.test;
    let .some(source) := running.source else {
        meta.trap(.assert, "`testing.contract` runs inside a `#test`");
    };
    let mut rejected: u32 = 0;
    let mut rejected_by: String = "";
    for _ in 0 .. cases {
        let drawn := arguments_draw(function, source);
        let clause := if let .some(arguments) := drawn {
            if let .some(entry) := meta.clause_broken(function, &arguments) { .some(meta.source(entry)) } else { .none }
        } else {
            source.rejected_by
        };
        if let .some(broken) := clause {
            // Only this draw is none, not the test around it.
            source.rejected_by = .none;
            rejected_by = broken;
            rejected += 1;
            continue;
        }
        let .some(arguments) := drawn else {
            unreachable("a draw without a value names its clause");
        };
        if running.is_rendering {
            log.info("contract", .{ function = function.symbol, arguments });
        }
        _ = function(..arguments);
    }
    if rejected > cases / 2 {
        let message := f"{rejected} of {cases} arguments of {function.name} broke `{rejected_by}`";
        finding_add(.rejected, message, site);
    }
};
