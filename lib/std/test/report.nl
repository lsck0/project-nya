//! What a failed test shows, as a value a program reads and as text: what broke, on which input and seed, the logs and
//! spans that led there, what was still open, and the one command that runs it again, R-336, R-338.
scope report;

const allocation := scope "std/allocation";
const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const process := scope "std/process";
const serde := scope "std/serde";
const slice := scope "std/slice";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

/// A report prints at most this many failed `check`s, objects or spans, and says how many more there were.
pub const PRINTED_MAX: u64 = 20;

/// How often a hang looks whether the log is free before it is shown without one.
const LOG_LOOKS_MAX: u32 = 1000;

pub const FindingKind := enum u8 {
    /// An assert, a broken clause or any other trap.
    trap;
    /// The test returned an error.
    error;
    /// A `testing.check` did not hold.
    check;
    invariant;
    /// A `.sometimes` invariant no run met.
    never_met;
    leak;
    double_release;
    /// An arena held more than the budget it declares, R-318.
    arena_growth;
    /// A trap left a lock taken, R-334.
    lock_held;
    /// Over half of the drawn inputs broke a clause, so the test ran on next to nothing.
    rejected;
    /// A `sim.run` recorded a failure, R-339.
    simulation;
    /// A `#traps` test ended without its trap.
    no_trap;
    /// The process ended before the test did.
    crash;
    /// The test took longer than its `timeout`.
    timed_out;
};

/// One thing that is wrong. A test may have several.
pub const Finding := struct {
    kind: FindingKind;
    message: String;
    /// `path:line:column function`, innermost first, one list for each thread or releasing call.
    stacks: Slice(*Slice(*String)) = .{};
    seed: u64;
};

pub const Span := struct {
    name: String;
    calls: u64;
    own_ns: u64;
    total_ns: u64;
};

pub const Verdict := enum u8 {
    passed;
    failed;
};

/// The trap that ended a case.
pub const Trapped := struct {
    kind: meta.TrapKind;
    /// The whole crash report, for `nya crash`. Empty for a trap that a boundary took, which writes none.
    report_path: String = "";
};

/// What `nya test` tells of one test. `event` and `nya` are the envelope of R-336.
pub const Report := struct {
    nya: u32 = 1;
    event: String = "test";
    test: String;
    file: String;
    line: u32;
    verdict: Verdict;
    seed: u64;
    /// How many inputs a property ran on, 1 for a test without parameters, and how many more broke a clause.
    cases: u64;
    rejected: u64;
    time_ms: f64;
    /// The most bytes one case's own arena held.
    memory_peak_bytes: u64;
    findings: Slice(*Finding) = .{};
    /// Findings there was no room for in `findings`.
    findings_more: u64 = 0;
    /// `name: Type = value` of each parameter, after shrinking.
    inputs: Slice(*String) = .{};
    /// How often a shorter input was tried, and how many of those still failed.
    shrink_runs: u64 = 0;
    shrink_steps: u64 = 0;
    /// The failing case's log, oldest first.
    logs: Slice(*String) = .{};
    /// The spans the failing case spent most time in.
    spans: Slice(*Span) = .{};
    /// What was open in `context.live` when it failed.
    objects: Slice(*String) = .{};
    metrics: Slice(*String) = .{};
    trapped: ?Trapped = .none;
    /// Runs this one failure again and nothing else.
    repro: ?String = .none;
    /// The file that holds the shrunk test, where there is one.
    artifact: ?String = .none;
    /// Why the file could not be written.
    artifact_failure: ?String = .none;
};

pub const Report.begin := fn(test: String, file: String, line: u32, seed: u64) -> Report {
    return .{
        test,
        file,
        line,
        verdict = .passed,
        seed,
        cases = 1,
        rejected = 0,
        time_ms = 0.0,
        memory_peak_bytes = 0,
    };
};

/// Writes a text of the test for a terminal: what would steer it is escaped, and a second line stands under the first,
/// so that no message passes for a line of the report.
const shown_write := fn(out: *mut io.Writer, words: String, indent: String) -> Result(void, error.Error) {
    for character in words {
        let scalar := character.value();
        if character == '\n' {
            out.write("\n")!;
            out.write(indent)!;
        } else if character == '\t' or not text.is_unprintable(scalar) {
            out.write(character)!;
        } else {
            out.write("\\u{")!;
            scalar.format(out, .{ form = .hexadecimal })!;
            out.write('}')!;
        }
    }
};

/// `title` and a text of the test, as one line.
const line_write := fn(out: *mut io.Writer, title: String, words: String) -> Result(void, error.Error) {
    out.write(title)!;
    shown_write(out, words, "      ")!;
    out.write("\n")!;
};

/// The human form. Its first line is `<test symbol>: <kind>: <message>`, its last the command that runs it again.
pub const Report.format := fn(report: *Report, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    if report.verdict == .passed {
        out.write(f"{report.test}: passed, {report.cases} cases in {report.time_ms:.1} ms")!;
        return;
    }
    for finding in report.findings {
        line_write(out, f"{report.test}: {finding.kind}: ", finding.message)!;
        for (stack, index) in finding.stacks {
            if finding.stacks.count > 1 {
                out.write(f"  stack {index + 1} of {finding.stacks.count}:\n")!;
            }
            for frame in stack {
                line_write(out, "    ", *frame)!;
            }
        }
    }
    if report.findings_more > 0 {
        out.write(f"  and {report.findings_more} more\n")!;
    }
    lines_write(out, "inputs", report.inputs)!;
    if report.shrink_runs > 0 {
        out.write(f"  shrunk {report.shrink_steps} times in {report.shrink_runs} runs\n")!;
    }
    lines_write(out, "log", report.logs)!;
    lines_write(out, "open", report.objects)!;
    lines_write(out, "metrics", report.metrics)!;
    if report.spans.count > 0 {
        out.write("  spans:\n")!;
        for span in report.spans {
            let total := time.nanoseconds(convert.saturate(s64, span.total_ns));
            let own := time.nanoseconds(convert.saturate(s64, span.own_ns));
            line_write(out, "    ", f"{span.name}: {span.calls} calls, {total}, own {own}")!;
        }
    }
    out.write(f"  case {report.cases}, seed 0x{report.seed:0>16x}, {report.time_ms:.1} ms\n")!;
    if let .some(trapped) := report.trapped and trapped.report_path.count > 0 {
        line_write(out, "  nya crash ", trapped.report_path)!;
    }
    if let .some(artifact) := report.artifact {
        line_write(out, "  kept in ", artifact)!;
    }
    if let .some(reason) := report.artifact_failure {
        line_write(out, "  not kept: ", reason)!;
    }
    if let .some(repro) := report.repro {
        out.write("  ")!;
        shown_write(out, repro, "      ")!;
    }
};

const lines_write := fn(out: *mut io.Writer, title: String, lines: Slice(*String)) -> Result(void, error.Error) {
    if lines.count == 0 {
        return;
    }
    out.write(f"  {title}:\n")!;
    for line in lines {
        line_write(out, "    ", *line)!;
    }
};

/// What a test wrote, `event` of R-336.
pub const Output := struct {
    nya: u32 = 1;
    event: String = "output";
    stream: String;
    test: String;
    text: String;
};

/// One line of JSON on standard output. False when there is no JSON of it; that the line was lost is `io.exit_code`'s.
pub const event_write := fn(event: *$T) -> b8 {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut line := text.Buffer.create(context.temporary);
    if serde.json_write(&mut line, event) is .error(_) {
        io.eprintln("an event could not be written");
        return false;
    }
    io.println(line.view());
    return true;
};

/// Runs `body` with the lock, as a look at the program: a simulated schedule may have ended with a trap and has no turn
/// to give, and what the runner does must not change the schedule a test sees.
const guarded := fn(lock: *thread.SpinLock, $body: fn()) {
    thread.looking(
        fn[lock]() {
            lock.acquire();
            defer lock.release();
            body();
        },
    );
};

/// A test process's side of its channel to the runner. What the runner believes of a test comes through here alone,
/// since the test and the C code it calls may write anything to standard output and end the process at any moment. Each
/// line is one write:
///
/// - `started <index>` and `ended <index> passed|failed <count> <report>` around each test, the report as JSON of so
///   many bytes, since a crash on another thread may cut a long line;
/// - `found <message>` at the first failed check of a test, so that it fails however it ends;
/// - `event <count> <JSON>` for what it printed;
/// - `hung <index>` when it has had its time, and then `log <record>` for the last ones;
/// - `trapped <kind>` and `reported <path>`, which `std/crash` writes.
@synchronizes
pub const Link := struct {
    channel: process.Channel;
    lock: thread.SpinLock = .{};
    running: ?u32 = .none;
    hangs_at: time.Duration = .{};
    is_found: b8 = false;
    /// The runner could not be told something, so this process must not end as if all went well.
    is_broken: b8 = false;
    /// The log of the running case.
    logged: ?*log.Capture = .none;
};

/// The caller has the lock.
const Link.line_send := fn(link: *mut Link, line: String) {
    if link.channel.write(line.bytes()) is .error(_) {
        link.is_broken = true;
    }
};

pub const Link.begin := fn(link: *mut Link, index: u32, timeout: time.Duration) {
    let hangs_at := context.clock.elapsed().add_saturate(timeout);
    guarded(
        &link.lock,
        fn[link, index, hangs_at]() {
            link.running = .some(index);
            link.hangs_at = hangs_at;
            link.is_found = false;
            link.line_send(f"started {index}\n");
        },
    );
};

pub const Link.end := fn(link: *mut Link, index: u32, told: *Report) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut line := text.Buffer.create(context.temporary);
    let mut is_written := ended_write(&mut line, index, told) is .value(_);
    if not is_written {
        // The test's own text may be what there is no memory for, so the runner is told without it.
        let mut bare := Report.begin(told.test, told.file, told.line, told.seed);
        bare.verdict = .failed;
        bare.findings = .{ Finding.{ kind = .error, message = "its report could not be written", seed = told.seed } };
        bare.repro = told.repro;
        line.reset();
        is_written = ended_write(&mut line, index, &bare) is .value(_);
    }
    guarded(
        &link.lock,
        fn[link, line, is_written]() {
            link.running = .none;
            if is_written {
                link.line_send(line.view());
            } else {
                link.is_broken = true;
            }
        },
    );
};

const ended_write := fn(line: *mut text.Buffer, index: u32, told: *Report) -> Result(void, error.Error) {
    line.write(f"ended {index} {told.verdict} ")!;
    counted_write(line, told)!;
};

/// Ends `line` with `event` as JSON and the count of its bytes ahead of it.
const counted_write := fn(line: *mut text.Buffer, event: *$T) -> Result(void, error.Error) {
    let mut json := text.Buffer.create(context.temporary);
    serde.json_write(&mut json, event)!;
    let written := json.view();
    line.write(f"{written.count} ")!;
    line.write(written)!;
    line.write("\n")!;
};

/// Tells what a test printed.
pub const Link.output := fn(link: *mut Link, test: String, stream: String, words: String) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut line := text.Buffer.create(context.temporary);
    let is_written := output_line_write(&mut line, &Output.{ stream, test, text = words }) is .value(_);
    guarded(
        &link.lock,
        fn[link, line, is_written]() {
            if is_written {
                link.line_send(line.view());
            } else {
                link.is_broken = true;
            }
        },
    );
};

const output_line_write := fn(line: *mut text.Buffer, event: *Output) -> Result(void, error.Error) {
    line.write("event ")!;
    counted_write(line, event)!;
};

/// A check failed. Told at once, since the test may yet end the process as if nothing were wrong.
pub const Link.found := fn(link: *mut Link, message: String) {
    guarded(
        &link.lock,
        fn[link, message]() {
            if not link.is_found {
                link.is_found = true;
                link.line_send(f"found {message:?}\n");
            }
        },
    );
};

/// Whether a check of the running test has failed, one that `testing.boundary` made of a trap among them.
pub const Link.has_found := fn(link: *mut Link) -> b8 {
    let mut has := false;
    guarded(&link.lock, fn[link, mut has]() { has = link.is_found; });
    return has;
};

/// Names the log a hang shows, `.none` before its memory goes.
pub const Link.log_set := fn(link: *mut Link, logged: ?*log.Capture) {
    guarded(&link.lock, fn[link, logged]() { link.logged = logged; });
};

/// Whether the running test has had its time, told to the runner with the last lines of its log. True once a test.
pub const Link.hang_tell := fn(link: *mut Link) -> b8 {
    let now := context.clock.elapsed();
    let mut hangs := false;
    guarded(
        &link.lock,
        fn[link, now, mut hangs]() {
            let .some(index) := link.running else {
                return;
            };
            if now < link.hangs_at {
                return;
            }
            hangs = true;
            link.running = .none;
            link.line_send(f"hung {index}\n");
            if let .some(logged) := link.logged {
                link.log_send(logged);
            }
        },
    );
    return hangs;
};

const Link.log_send := fn(link: *mut Link, logged: *log.Capture) {
    for _ in 0 .. LOG_LOOKS_MAX {
        if not logged.lock.acquire_now() {
            thread.yield();
            continue;
        }
        defer logged.lock.release();
        let records := logged.records.items;
        let first := if records.count > PRINTED_MAX { records.count - PRINTED_MAX } else { 0 };
        for record in records[first..] {
            let shown := f"{record}";
            link.line_send(f"log {shown:?}\n");
        }
        return;
    }
    link.line_send("log \"the thread that hangs has the log\"\n");
};

/// The line that runs `test` alone again, R-338. `line_start` is `nya test` with the path and the words it was run
/// with.
pub const repro_of := fn(
    line_start: String,
    test: String,
    seed: u64,
    memory: *mut arena.Arena,
) -> Result(String, arena.OutOfMemory) {
    return arena.print(memory, f"{line_start} -only \"{test}\" -seed 0x{seed:0>16x}")!;
};

/// The findings of one test, filled while it runs from any of its threads. The lock is of `memory` too, which nothing
/// else may push into.
@synchronizes
pub const Findings := struct {
    items: Finding[];
    /// All of them, those past `PRINTED_MAX` that are only counted included.
    count: u64 = 0;
    memory: *mut arena.Arena;
    lock: thread.SpinLock = .{};
};

pub const Findings.create := fn(memory: *mut arena.Arena) -> Findings {
    return .{ items = .create(memory), memory };
};

/// Drops all of them and what else stands in their memory.
pub const Findings.reset := fn(findings: *mut Findings) {
    guarded(
        &findings.lock,
        fn[findings]() {
            findings.memory.reset();
            findings.items = .create(findings.memory);
            findings.count = 0;
        },
    );
};

pub const Findings.total := fn(findings: *Findings) -> u64 {
    let mut count: u64 = 0;
    guarded(&findings.lock, fn[findings, mut count]() { count = findings.count; });
    return count;
};

/// Whether `PRINTED_MAX` are kept, so that another is only counted and nobody need make its text.
pub const Findings.is_full := fn(findings: *Findings) -> b8 {
    return findings.total() >= PRINTED_MAX;
};

/// Counts a finding that is not kept, one past `is_full`.
pub const Findings.skip := fn(findings: *mut Findings) {
    guarded(&findings.lock, fn[findings]() { findings.count += 1; });
};

/// The same findings in `memory`, for whoever outlives the case.
pub const Findings.copied := fn(
    findings: *mut Findings,
    memory: *mut arena.Arena,
) -> Result(Findings, arena.OutOfMemory) {
    let mut copy := Findings.create(memory);
    let mut result: Result(void, arena.OutOfMemory) = .value(.{});
    guarded(&findings.lock, fn[findings, mut copy, mut result]() { result = copy.fill(findings); });
    result!;
    return copy;
};

const Findings.fill := fn(copy: *mut Findings, findings: *Findings) -> Result(void, arena.OutOfMemory) {
    let memory := copy.memory;
    for finding in findings.items.items {
        let stacks := memory.push_uninitialized(Slice(*String), finding.stacks.count)!;
        for (stack, index) in finding.stacks {
            let frames := memory.push_uninitialized(String, stack.count)!;
            for (frame, place) in stack {
                frames[place] = frame.copy(memory)!;
            }
            stacks[index] = frames[..];
        }
        let message := finding.message.copy(memory)!;
        copy.items.push(.{ kind = finding.kind, message, stacks = stacks[..], seed = finding.seed })!;
    }
    copy.count = findings.count;
};

pub const Findings.add := fn(
    findings: *mut Findings,
    kind: FindingKind,
    message: String,
    stacks: Slice(*Slice(*String)),
    seed: u64,
) -> Result(void, arena.OutOfMemory) {
    let mut result: Result(void, arena.OutOfMemory) = .value(.{});
    guarded(
        &findings.lock,
        fn[findings, kind, message, stacks, seed, mut result]() {
            result = findings.keep(kind, message, stacks, seed);
        },
    );
    result!;
};

/// `add` for a caller that has the lock.
const Findings.keep := fn(
    findings: *mut Findings,
    kind: FindingKind,
    message: String,
    stacks: Slice(*Slice(*String)),
    seed: u64,
) -> Result(void, arena.OutOfMemory) {
    findings.count += 1;
    if findings.items.items.count >= PRINTED_MAX {
        return;
    }
    let kept := arena.print(findings.memory, message)!;
    findings.items.push(.{ kind, message = kept, stacks = findings.memory.copy(stacks)!, seed })!;
};

/// `add` with the one site there is in place of a stack.
pub const Findings.add_at := fn(
    findings: *mut Findings,
    kind: FindingKind,
    message: String,
    sites: Slice(*meta.Location),
    seed: u64,
) -> Result(void, arena.OutOfMemory) {
    let mut result: Result(void, arena.OutOfMemory) = .value(.{});
    guarded(
        &findings.lock,
        fn[findings, kind, message, sites, seed, mut result]() {
            result = findings.keep_at(kind, message, sites, seed);
        },
    );
    result!;
};

const Findings.keep_at := fn(
    findings: *mut Findings,
    kind: FindingKind,
    message: String,
    sites: Slice(*meta.Location),
    seed: u64,
) -> Result(void, arena.OutOfMemory) {
    if findings.items.items.count >= PRINTED_MAX {
        // `keep` would drop what is made here, so none of it is made.
        findings.count += 1;
        return;
    }
    let stacks := findings.memory.push_uninitialized(Slice(*String), sites.count)!;
    for index in 0 .. sites.count {
        let site := sites[index];
        let frame := findings.memory.push_uninitialized(String, 1)!;
        frame[0] = arena.print(findings.memory, f"{site.file}:{site.line}:{site.column}")!;
        stacks[index] = frame[..];
    }
    findings.keep(kind, message, stacks[..], seed)!;
};

/// What there was when a case began, so that its end shows what is its own.
pub const Before := struct {
    opened_count: u64;
    double_release_count: u64;
    allocations: allocation.Snapshot;
};

/// Every kind of leak R-318 names.
pub const leaks_find := fn(findings: *mut Findings, before: *Before, seed: u64) -> Result(void, arena.OutOfMemory) {
    let since := before.opened_count;
    let released_twice_before := before.double_release_count;
    let allocated_before := &before.allocations;
    for resource in context.live.walk(.{ since }) {
        if allocation.is_left_open(&resource) {
            continue;
        }
        let made := resource.site;
        findings.add_at(.leak, f"never released: {resource}", slice.of_one(&made), seed)!;
    }
    for index in released_twice_before .. context.live.double_release_count {
        let .some(twice) := context.live.double_release_read(index) else {
            continue;
        };
        let kind := if let .some(known) := twice.kind { known.name } else { "object" };
        let message := f"double release of {kind} {twice.name()}";
        if let .some(first) := twice.first {
            let places: meta.Location[2] = .{ first, twice.second };
            findings.add_at(.double_release, message, places[..], seed)!;
        } else {
            findings.add_at(.double_release, message, slice.of_one(&twice.second), seed)!;
        }
    }
    // Arenas and heaps never destroyed stand in `context.live` above; these are what only the allocations know.
    for leak in context.allocations.leaks(.some(allocated_before)) {
        let place := leak.tally.site;
        switch leak.kind {
            case .unfreed: {
                let message := f"{leak.count} blocks, {leak.bytes} bytes, of heap {leak.tally.name.view()} never freed";
                findings.add_at(.leak, message, slice.of_one(&place), seed)!;
            };
            case .over_budget: {
                let message := f"arena {leak.tally.name.view()} held more than its budget from one reset to the next";
                findings.add_at(.arena_growth, message, slice.of_one(&place), seed)!;
            };
            case .undestroyed: {};
        }
    }
};

/// Fills in what the context still shows of the case: its log, spans, metrics and open objects. Called before the
/// context is discarded.
pub const Report.observe := fn(
    report: *mut Report,
    since: u64,
    memory: *mut arena.Arena,
) -> Result(void, arena.OutOfMemory) {
    let mut logs: String[] = .create(memory);
    for record in log.captured() {
        logs.push(arena.print(memory, f"{record}")!)!;
    }
    report.logs = logs.items;

    let mut objects: String[] = .create(memory);
    let mut objects_count: u64 = 0;
    for resource in context.live.walk(.{ since }) {
        objects_count += 1;
        if objects_count <= PRINTED_MAX {
            objects.push(arena.print(memory, f"{resource}")!)!;
        }
    }
    if objects_count > PRINTED_MAX {
        objects.push(arena.print(memory, f"and {objects_count - PRINTED_MAX} more")!)!;
    }
    report.objects = objects.items;

    // The slots of metrics are by the hash of their names, so the named ones are not the first.
    let mut metrics: String[] = .create(memory);
    for index in 0 .. context.live.metrics.count {
        if let .some(metric) := context.live.metric_read(index) {
            metrics.push(arena.print(memory, f"{metric}")!)!;
        }
    }
    report.metrics = metrics.items;

    // The slowest first, kept sorted while they are walked.
    let mut slowest: Span[] = .create(memory);
    for span in context.profiler.spans() {
        let mut place := slowest.items.count;
        while place > 0 and slowest[place - 1].total_ns < span.total_ns limit iterations PRINTED_MAX + 1 {
            place -= 1;
        }
        if place >= PRINTED_MAX {
            continue;
        }
        let name := arena.print(memory, span.name)!;
        let kept := Span.{ name, calls = span.calls, own_ns = span.own_ns, total_ns = span.total_ns };
        slowest.insert(place, kept)!;
        slowest.truncate(PRINTED_MAX);
    }
    report.spans = slowest.items;
};
