//! The executable `nya test` builds. It runs its tests in children of itself, so a test that ends its process or never
//! ends fails alone, and writes one line of R-336's JSON for each, which `nya` shows in the form it was asked for.
//!
//! A child tells what became of its tests over a channel of its own, `report.Link`, and the parent believes nothing
//! else. A test has passed only when the child said so and then went on: to its next test, or to an orderly end.
scope run;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const cli := scope "std/cli";
const convert := scope "std/convert";
const cpu := scope "std/cpu";
const crash := scope "std/crash";
const error := scope "std/error";
const file := scope "std/file";
const hash := scope "std/hash";
const io := scope "std/io";
const math := scope "std/math";
const live := scope "std/live";
const meta := scope "std/meta";
const process := scope "std/process";
const property := scope "std/test/property";
const report := scope "std/test/report";
const slice := scope "std/slice";
const tags := scope "std/test/tags";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

const TESTS := meta.tagged(tags.Test);

/// What each case may hold: its arena, its live objects.
const CASE_BYTES_MAX: u64 = 1 << 32;
const CASE_OBJECTS_MAX: u64 = 65536;

/// How long a test may take that says nothing else.
const TIMEOUT := time.seconds(60);

/// How long a child has after that to write its crash report and end, before it is killed. A crash gives itself ten
/// seconds, `std/crash`.
const GRACE := time.seconds(15);

/// How often a child looks whether its test has had its time, and the parent whether something is to be told.
const WATCH_STEP := time.milliseconds(250);

/// When a test that still runs is first told of. Every time after that is twice as late as the one before.
const RUNNING_TOLD_AFTER := time.seconds(10);

/// How much is kept of what one test wrote past `std/io`, as C code does, on each of the two streams.
const RAW_BYTES_MAX: u64 = 1 << 20;

/// What `nya test` passes on, R-009: its own flags and what the build program states, `build.Test`. It has checked the
/// names already, so that a stale one is its usage error.
#cli.Program.{ name = "nya test" }
pub const Options := struct {
    only: ?String = .none;
    match: ?String = .none;
    seed: ?u64 = .none;
    /// In place of every `cases` and `sim.seeds(n)`.
    seeds: ?u32 = .none;
    /// A corpus entry whose bytes are the choices of the one test `only` names.
    input: ?String = .none;
    /// Processes at once, one for each processor when left out.
    jobs: ?u32 = .none;
    /// How long each test may take, as `90s`, in place of its own `timeout` and of the usual minute.
    timeout: ?time.Duration = .none;
    /// How a `repro` starts: with the path and the words this run was started with, R-338.
    #cli.Flag.{ hidden = true }
    line_start: String = "nya test";
    /// Set in a child: the first test of its lane among the chosen ones, and the lanes there are.
    #cli.Flag.{ hidden = true }
    child_first: ?u32 = .none;
    #cli.Flag.{ hidden = true }
    child_step: u32 = 1;
};

/// A chosen test. Parent and child count them in the same order, so a number names one for both.
const Entry := struct {
    symbol: String;
    site: meta.Location;
    seed: u64;
    timeout: time.Duration;
    traps: ?meta.TrapKind;
    line_start: String;
};

/// The root of a `test` build, R-248. Leaves with 1 when a test failed, R-337.
pub const main := fn() -> Result(process.Exit, error.Error) {
    let options := cli.parse(Options);
    // Either would run nothing and call that a pass.
    if options.jobs == .some(0) {
        cli.exit(cli.invalid(&options, .jobs, "is at least 1, since no test runs without a process"));
    }
    if options.seeds == .some(0) {
        cli.exit(cli.invalid(&options, .seeds, "is at least 1, since a property without a case proves nothing"));
    }
    if let .some(timeout) := options.timeout and timeout <= time.nanoseconds(0) {
        cli.exit(cli.invalid(&options, .timeout, "is longer than nothing"));
    }
    let entries := entries_find(&options, context.allocator)!;
    if entries.count == 0 and options.only is .some(_) {
        cli.exit(cli.invalid(&options, .only, "names no test of this program"));
    }
    let is_passed := if let .some(first) := options.child_first {
        child_run(&options, entries, first)!
    } else {
        parent_run(&options, entries)!
    };
    return process.Exit.(if is_passed { 0 } else { 1 });
};

const is_chosen := fn(options: *Options, symbol: String) -> b8 {
    if let .some(only) := options.only {
        // `-only` takes the symbol with its signature or without, as R-009 and R-338 write it.
        return symbol == only or text.starts_with(symbol, f"{only}(");
    }
    if let .some(part) := options.match {
        return text.contains(symbol, part);
    }
    return true;
};

const entries_find := fn(options: *Options, memory: *mut arena.Arena) -> Result(Slice(*Entry), arena.OutOfMemory) {
    let mut entries: Entry[] = .create(memory);
    unroll for entry in TESTS {
        let symbol := entry.target.symbol;
        if is_chosen(options, symbol) {
            let traps: ?meta.TrapKind = if let .some(expected) := meta.tag_find(entry.target, tags.Traps) {
                .some(expected.kind)
            } else {
                .none
            };
            entries.push(
                .{
                    symbol,
                    site = entry.target.location,
                    // A test's own seed is its name's hash, R-332, so adding a test changes no other's run.
                    seed = options.seed.or(entry.tag.seed.or(hash.wyhash(symbol.bytes()))),
                    timeout = options.timeout.or(entry.tag.timeout.or(TIMEOUT)),
                    traps,
                    line_start = options.line_start,
                },
            )!;
        }
    }
    return entries.items;
};

const Entry.begin := fn(entry: *Entry) -> report.Report {
    return report.Report.begin(entry.symbol, entry.site.file, entry.site.line, entry.seed);
};

/// The report of a test that failed for what happened around it.
const Entry.failed := fn(entry: *Entry, findings: *report.Findings, memory: *mut arena.Arena) -> report.Report {
    let mut told := entry.begin();
    told.verdict = .failed;
    told.findings = findings.items.items;
    told.findings_more = findings.count - findings.items.items.count;
    told.repro = if let .value(line) := report.repro_of(entry.line_start, entry.symbol, entry.seed, memory) {
        .some(line)
    } else {
        .none
    };
    return told;
};

// The parent.

const parent_run := fn(options: *Options, entries: Slice(*Entry)) -> Result(b8, error.Error) {
    if entries.count == 0 {
        io.eprintln("no test was chosen");
        return true;
    }
    let lanes := math.min(options.jobs.or(cpu.logical_count()), convert.exact(u32, entries.count));
    let failed_flag := atomic.Atomic(b8).{};
    let is_failed := &failed_flag;
    let lock := thread.Lock.create("test output");
    let output_lock := &lock;
    defer output_lock.destroy();
    thread.group(
        fn[options, entries, lanes, is_failed, output_lock](workers) {
            for lane in 0 .. lanes {
                workers.spawn(
                    .{ name = f"tests {lane}", context = context.for_thread(.{}) },
                    fn[options, entries, lane, lanes, is_failed, output_lock]() {
                        if not lane_run(options, entries, lane, lanes, output_lock) {
                            is_failed.store(true, .relaxed);
                        }
                    },
                )!;
            }
        },
    )!;
    return not is_failed.load(.relaxed);
};

const RUNNING_TEST: live.Kind = .{ name = "running test", numbers = .{ .{ name = "number" } } };

/// The test a child has begun and not ended.
const Open := struct {
    started: time.Duration;
    told_at: time.Duration;
    object: live.Object;
    /// The message of its first failed check.
    found: ?String = .none;
    is_hung: b8 = false;
    logs: String[];
};

/// A test that has ended and whose child has not gone on yet, so that its verdict does not count.
const Ended := struct {
    number: u32;
    is_passed: b8;
    /// The child's report, as JSON.
    line: String;
};

/// One child and what it said until now. The lines of its channel have one right order, and any other is a `breach`:
/// nothing the child says after it is believed, and the test that stood open pays for it.
const Lane := struct {
    entries: Slice(*Entry);
    output_lock: *thread.Lock;
    step: u32;
    /// The test that is open, or that has to start next.
    next: u32;
    is_passed: b8 = true;
    /// Where all its texts stand.
    memory: *mut arena.Arena;
    open: ?Open = .none;
    ended: ?Ended = .none;
    trapped: ?meta.TrapKind = .none;
    /// The crash report it wrote.
    report_path: ?String = .none;
    breach: ?String = .none;
    /// When it last began or ended a test.
    moved: time.Duration;
    /// What was written past `std/io` since the last test was told of, standard output first.
    raw: u8[][2];
    raw_lost: u64[2] = .{};
};

/// Runs every `step`th chosen test from `first`, one after the other, in children that each go on until a test ends
/// them.
const lane_run := fn(
    options: *Options,
    entries: Slice(*Entry),
    first: u32,
    step: u32,
    output_lock: *thread.Lock,
) -> b8 {
    let mut next := first;
    let mut is_passed := true;
    // Each child settles at least the test it was started at.
    while next < entries.count limit iterations entries.count {
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        let .value(created) := arena.Arena.create(.{ name = "test lane", capacity_bytes = CASE_BYTES_MAX }) else {
            io.eprintln("no memory is left to follow a test process");
            return false;
        };
        let mut memory := created;
        defer memory.destroy();
        let mut lane := Lane.{
            entries,
            output_lock,
            step,
            next,
            memory = &mut memory,
            moved = context.clock.elapsed(),
            raw = .{ .create(&mut memory), .create(&mut memory) },
        };
        lane.child_follow(options);
        assert lane.next > next;
        next = lane.next;
        is_passed = is_passed and lane.is_passed;
    }
    return is_passed;
};

const flag_add := fn(arguments: *mut String[], name: String, value: String) -> Result(void, arena.OutOfMemory) {
    arguments.push(name)!;
    arguments.push(value)!;
};

const child_start := fn(
    options: *Options,
    first: u32,
    step: u32,
    memory: *mut arena.Arena,
) -> Result(process.Process, error.Error) {
    let mut arguments: String[] = .create(context.temporary);
    arguments.push(context.environment.executable)!;
    flag_add(&mut arguments, "-child-first", f"{first}")!;
    flag_add(&mut arguments, "-child-step", f"{step}")!;
    flag_add(&mut arguments, "-line_start", options.line_start)!;
    if let .some(only) := options.only {
        flag_add(&mut arguments, "-only", only)!;
    }
    if let .some(part) := options.match {
        flag_add(&mut arguments, "-match", part)!;
    }
    if let .some(seed) := options.seed {
        flag_add(&mut arguments, "-seed", f"{seed}")!;
    }
    if let .some(seeds) := options.seeds {
        flag_add(&mut arguments, "-seeds", f"{seeds}")!;
    }
    if let .some(input) := options.input {
        flag_add(&mut arguments, "-input", input)!;
    }
    if let .some(timeout) := options.timeout {
        flag_add(&mut arguments, "-timeout", f"{timeout}")!;
    }
    return process.start(arguments.items, .{ streams = .captured, memory = .some(memory), has_channel = true })!;
};

/// Starts a child at `next` and reads it to its end.
const Lane.child_follow := fn(lane: *mut Lane, options: *Options) {
    let started := child_start(options, lane.next, lane.step, lane.memory);
    let mut child := switch started {
        case .value(running): { running };
        case .error(failure): {
            lane.lost_tell(lane.next, f"no test process could be started: {failure.message}");
            lane.next += lane.step;
            return;
        };
    };
    // Nothing happens to one that has ended.
    defer child.abandon();
    let mut status: ?u8 = .none;
    while status is .none and lane.breach is .none limit none {
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        let waited_for := &child;
        let waited := process.wait_ready(slice.of_one(&waited_for), .some(WATCH_STEP));
        let asked := child.wait_for(time.nanoseconds(0));
        lane.take(&mut child);
        if waited is .error(_) or asked is .error(_) {
            lane.breach_set("the runner could not read its process any more");
        } else if let .value(.some(end)) := asked {
            status = .some(end.exit_code);
        } else if lane.is_late() {
            lane.breach_set("its process did not end in time and was killed");
        } else {
            lane.running_tell();
        }
    }
    if status is .none {
        child.abandon();
    }
    lane.close(status, child.messages().count > 0);
};

/// Whether the child had its time: that of the test and the grace, or between two tests, where there is nothing to do,
/// the usual one.
const Lane.is_late := fn(lane: *Lane) -> b8 {
    let usual := if lane.open is .some(_) { lane.entries[lane.next].timeout } else { TIMEOUT };
    return context.clock.elapsed() >= lane.moved.add_saturate(usual).add_saturate(GRACE);
};

const Lane.running_tell := fn(lane: *mut Lane) {
    if let .some(open) := &mut lane.open {
        let elapsed := context.clock.elapsed() - open.started;
        if elapsed >= open.told_at {
            open.told_at = open.told_at.add_saturate(open.told_at);
            io.eprintln(f"{lane.entries[lane.next].symbol}: still running after {elapsed}");
        }
    }
};

const Lane.breach_set := fn(lane: *mut Lane, why: String) {
    if lane.breach is .none {
        lane.breach = .some(lane.kept(why));
    }
};

/// `words` in the lane's memory, or a note when that is full.
const Lane.kept := fn(lane: *Lane, words: String) -> String {
    return words.copy(lane.memory).or("no memory is left for the text");
};

/// Takes in what has come: first what was written past `std/io`, since that was written before the line that ends the
/// test. It may still be the next test's when that one was quick to print.
const Lane.take := fn(lane: *mut Lane, child: *mut process.Process) {
    let streams: (process.Kept, Slice(*u8))[2] = .{ (.output, child.output()), (.error_output, child.error_output()) };
    for index in 0 .. streams.count {
        let (kept, bytes) := streams[index];
        let room := math.min(bytes.count, RAW_BYTES_MAX - lane.raw[index].items.count);
        if lane.raw[index].append(bytes[..room]) is .value(_) {
            lane.raw_lost[index] += bytes.count - room;
        } else {
            lane.raw_lost[index] += bytes.count;
        }
        child.forget(kept, bytes.count);
    }

    let messages := child.messages();
    let mut start: u64 = 0;
    while let .some(count) := text.find(messages[start..], "\n".bytes()) limit none {
        if lane.breach is .none {
            lane.line_read(messages[start .. start + count]);
        }
        start += count + 1;
    }
    child.forget(.messages, start);
};

/// Takes in one line of the channel, `report.Link`.
const Lane.line_read := fn(lane: *mut Lane, bytes: Slice(*u8)) {
    if bytes.count == 0 {
        // A crash ends the line another thread may be in, and there was none.
        return;
    }
    let (word, rest) := if let .value(line) := text.from_utf8(bytes) {
        text.cut(line, ' ').or((line, ""))
    } else {
        ("", "")
    };
    let is_hung := if let .some(open) := &lane.open { open.is_hung } else { false };
    if (is_hung or lane.trapped is .some(_)) and (word == "started" or word == "ended") {
        // The process is on its way out, and its main thread went on until the crash stopped it.
        return;
    }
    let is_right := switch word {
        case "started": { lane.started_read(rest) };
        case "ended": { lane.ended_read(rest) };
        case "found": {
            if let .some(open) := &mut lane.open {
                open.found = .some(lane.kept(rest));
                true
            } else {
                false
            }
        };
        case "event": {
            if let .some(json) := counted_read(rest) {
                lane.event_print(json);
                true
            } else {
                false
            }
        };
        case "hung": {
            if let .some(open) := &mut lane.open {
                open.is_hung = true;
                number_read(rest) == .some(lane.next)
            } else {
                false
            }
        };
        case "log": {
            if let .some(open) := &mut lane.open {
                _ = open.logs.push(lane.kept(rest));
            }
            true
        };
        case "trapped": {
            // `std/crash` tells of the first trap alone.
            let is_first := lane.trapped is .none;
            lane.trapped = trap_read(rest);
            is_first and lane.trapped is .some(_)
        };
        case "reported": {
            lane.report_path = .some(lane.kept(rest));
            true
        };
        case _: { false };
    };
    if not is_right {
        let shown := text.truncate(f"{word} {rest}", 100);
        lane.breach_set(f"its process broke the runner's channel with the line {shown:?}");
    }
};

const Lane.started_read := fn(lane: *mut Lane, rest: String) -> b8 {
    if lane.open is .some(_) or number_read(rest) != .some(lane.next) or lane.next >= lane.entries.count {
        return false;
    }
    // The process has gone on past the test before, so what that one said counts.
    lane.ended_tell();
    let entry := &lane.entries[lane.next];
    lane.moved = context.clock.elapsed();
    let object := context.live.open(&RUNNING_TEST, entry.symbol, entry.site, lane.next);
    context.live.set(object, 0, lane.next);
    lane.open = .some(.{ started = lane.moved, told_at = RUNNING_TOLD_AFTER, object, logs = .create(lane.memory) });
    return true;
};

const Lane.ended_read := fn(lane: *mut Lane, rest: String) -> b8 {
    let .some(open) := &lane.open else {
        return false;
    };
    let .some((number, told)) := text.cut(rest, ' ') else {
        return false;
    };
    let .some((verdict, counted)) := text.cut(told, ' ') else {
        return false;
    };
    let .some(line) := counted_read(counted) else {
        return false;
    };
    let is_passed := verdict == "passed";
    if number_read(number) != .some(lane.next) or not (is_passed or verdict == "failed") {
        return false;
    }
    if is_passed and open.found is .some(_) {
        return false;
    }
    let .value(report_line) := line.copy(lane.memory) else {
        lane.breach_set("no memory is left for the report of its test");
        return true;
    };
    context.live.close(open.object);
    lane.open = .none;
    lane.ended = .some(.{ number = lane.next, is_passed, line = report_line });
    lane.moved = context.clock.elapsed();
    lane.next += lane.step;
    return true;
};

const number_read := fn(words: String) -> ?u32 {
    return if let .value(number) := u32.parse(words) { .some(number) } else { .none };
};

/// The JSON behind the count of its bytes, `.none` when a part of it is missing.
const counted_read := fn(words: String) -> ?String {
    let (number, json) := text.cut(words, ' ')?;
    let .value(count) := u64.parse(number) else {
        return .none;
    };
    return if count == json.count and text.starts_with(json, "{") { .some(json) } else { .none };
};

const trap_read := fn(name: String) -> ?meta.TrapKind {
    unroll for variant in meta.variants(meta.TrapKind) {
        if variant.name == name {
            return .some(variant.value);
        }
    }
    return .none;
};

/// Tells of the test that ended last.
const Lane.ended_tell := fn(lane: *mut Lane) {
    let .some(ended) := lane.ended else {
        return;
    };
    lane.ended = .none;
    lane.is_passed = lane.is_passed and ended.is_passed;
    lane.raw_tell(ended.number);
    lane.event_print(ended.line);
};

/// One line of JSON, sent at once: whoever waits for a slow test sees the ones before it.
const Lane.event_print := fn(lane: *Lane, line: String) {
    lane.output_lock.acquire();
    defer lane.output_lock.release();
    io.println(line);
    // A loss is kept by the stream and is the exit code, `io.exit_code`.
    _ = io.flush();
};

/// What test `number` wrote past `std/io`, as `output` events.
const Lane.raw_tell := fn(lane: *mut Lane, number: u32) {
    for (stream, index) in .{ "output", "error_output" } {
        let lost := lane.raw_lost[index];
        if lane.raw[index].items.count > 0 or lost > 0 {
            let words := text.from_utf8_lossy(context.temporary, lane.raw[index].items).or("");
            let more := if lost > 0 { f"\n[{lost} more bytes]\n" } else { "" };
            let told := report.Output.{ stream, test = lane.entries[number].symbol, text = f"{words}{more}" };
            lane.report_print(&told);
        }
        lane.raw[index].clear();
        lane.raw_lost[index] = 0;
    }
};

const Lane.report_print := fn(lane: *mut Lane, event: *$T) {
    lane.output_lock.acquire();
    defer lane.output_lock.release();
    if not report.event_write(event) {
        lane.is_passed = false;
    }
    _ = io.flush();
};

/// The child is gone, with `status` unless it was killed, and in the middle of a line with `is_cut`. Whatever it had
/// not brought to an end has failed, and the next child starts behind that.
const Lane.close := fn(lane: *mut Lane, status: ?u8, is_cut: b8) {
    let how := if let .some(why) := lane.breach {
        why
    } else if let .some(kind) := lane.trapped {
        f"the process ended: trap {kind}"
    } else if let .some(code) := status {
        f"the process ended: exit code {code}"
    } else {
        "the process was killed"
    };
    if let .some(open) := lane.open {
        context.live.close(open.object);
        if lane.is_trap_wanted(&open) {
            // The report a passing test leaves is no crash anyone looks for, R-207.
            if let .some(path) := lane.report_path {
                file.remove(path).or({});
            }
            lane.raw_tell(lane.next);
            lane.report_print(&lane.entries[lane.next].begin());
        } else {
            lane.lost_tell(lane.next, how);
        }
        lane.open = .none;
        lane.next += lane.step;
        return;
    }
    let is_orderly := status == .some(0) and lane.breach is .none and lane.trapped is .none and not is_cut;
    if is_orderly and lane.next >= lane.entries.count {
        lane.ended_tell();
        return;
    }
    let .some(ended) := lane.ended else {
        lane.lost_tell(lane.next, f"{how}, before the test began");
        lane.next += lane.step;
        return;
    };
    if ended.is_passed {
        // A thread or an exit handler it left behind is what else there is to end the process.
        lane.ended = .none;
        lane.lost_tell(ended.number, f"{how}, after the test had passed");
    } else {
        lane.ended_tell();
    }
};

/// Whether the open test ended its process with the trap its `#traps` names and did nothing wrong before.
const Lane.is_trap_wanted := fn(lane: *Lane, open: *Open) -> b8 {
    let wanted := lane.entries[lane.next].traps;
    return wanted is .some(_) and lane.trapped == wanted and lane.breach is .none and open.found is .none and
        not open.is_hung;
};

/// Tells of a test whose process was lost, with all that is known of it.
const Lane.lost_tell := fn(lane: *mut Lane, number: u32, how: String) {
    lane.is_passed = false;
    let entry := &lane.entries[number];
    let memory := lane.memory;
    let mut findings := report.Findings.create(memory);
    let mut stack: String[] = .create(memory);
    let error_output := text.from_utf8_lossy(memory, lane.raw[1].items).or("");
    for line in text.lines(error_output) {
        if stack.items.count == report.PRINTED_MAX * 4 {
            _ = stack.push("... the rest stands in the test's output");
            break;
        }
        _ = stack.push(line);
    }
    let mut logs: Slice(*String) = .{};
    let mut is_hung := false;
    if let .some(open) := &lane.open {
        logs = open.logs.items;
        is_hung = open.is_hung;
        if let .some(message) := open.found {
            _ = findings.add(.check, f"before its process ended: {message}", .{}, entry.seed);
        }
    }
    if is_hung {
        let message := f"it had not ended after {entry.timeout}, its timeout; {how}";
        _ = findings.add(.timed_out, message, slice.of_one(&stack.items), entry.seed);
    } else {
        _ = findings.add(.crash, how, slice.of_one(&stack.items), entry.seed);
    }
    let mut told := entry.failed(&findings, memory);
    told.logs = logs;
    if let .some(kind) := lane.trapped and let .some(path) := lane.report_path {
        told.trapped = .some(.{ kind, report_path = path });
    }
    lane.raw_tell(number);
    lane.report_print(&told);
};

// The child.

/// Whether the runner was told everything. What the tests came to it knows from the channel.
const child_run := fn(options: *Options, entries: Slice(*Entry), first: u32) -> Result(b8, error.Error) {
    let .some(channel) := process.channel()! else {
        return .error(error.create(.no_channel, "`-child-first` is for the processes that `nya test` starts itself"));
    };
    let mut link_room := report.Link.{ channel };
    let link := &mut link_room;
    context.crashing.told_to = convert.exact(u64, channel.handle);
    defer {
        context.crashing.told_to = 0;
        channel.close();
    }

    let ending := thread.Semaphore.create(.{ name = "tests done" })!;
    defer ending.destroy();
    let main_thread := thread.system_id();
    let watch := thread.start(
        .{ name = "test watch", context = context.for_thread(.{}) },
        fn[link, main_thread, ending]() { hang_watch(link, main_thread, ending); },
    )!;
    defer {
        ending.post();
        watch.join();
    }

    let mut memory := arena.Arena.create(.{ name = "test", capacity_bytes = CASE_BYTES_MAX })!;
    defer memory.destroy();
    // One registry for all of them: each case reads only what was opened since it began.
    let mut registry := live.Registry.create(&mut memory, CASE_OBJECTS_MAX)!;
    let mut number: u32 = 0;
    unroll for test in TESTS {
        if is_chosen(options, test.target.symbol) {
            if number >= first and (number - first) % options.child_step == 0 {
                let mark := memory.scope_begin();
                defer memory.scope_end(mark);
                let entry := &entries[number];
                link.begin(number, entry.timeout);
                let ran := with context.live = &mut registry { test_run(options, entry, test, link, &mut memory) };
                let told := switch ran {
                    case .value(whole): { whole };
                    case .error(failure): {
                        let mut findings := report.Findings.create(&mut memory);
                        let message := f"the runner failed: {failure.name}: {failure.message}";
                        _ = findings.add(.error, message, .{}, entry.seed);
                        entry.failed(&findings, &mut memory)
                    };
                };
                link.end(number, &told);
            }
            number += 1;
        }
    }
    return not link.is_broken;
};

/// Makes a test that has had its time crash where it stands, whose report shows the stack of every thread. That ends
/// the process, and the runner starts another one behind the test.
const hang_watch := fn(link: *mut report.Link, main_thread: u64, ending: thread.Semaphore) {
    while not ending.wait_for(WATCH_STEP) limit none {
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        if link.hang_tell() and crash.thread_trap(main_thread) is .error(_) {
            // Windows asks no other thread to crash. The report has the registers and raw stacks of all of them.
            meta.trap(.assert, "the test has had its time");
        }
    }
};

const test_run := fn(
    options: *Options,
    entry: *Entry,
    $test: meta.Tagged(tags.Test),
    link: *mut report.Link,
    memory: *mut arena.Arena,
) -> Result(report.Report, error.Error) {
    let started := context.clock.elapsed();
    let mut told := entry.begin();
    let mut plan := property.Plan.{
        seed = entry.seed,
        cases = options.seeds.or(test.tag.cases),
        traps = entry.traps,
        link,
    };
    if let .some(path) := options.input {
        plan.input = .some(file.read_all(path, memory)!);
    }
    // A seed alone starts every test from it; beside one test it is a `repro`, which runs its one case.
    plan.is_replay = options.seed is .some(_) and options.only is .some(_);
    property.run(test.target, &plan, &mut told, memory)!;

    if let .some(expected) := entry.traps {
        traps_judge(expected, entry, link, &mut told, memory)!;
    }
    told.time_ms = (context.clock.elapsed() - started).milliseconds();
    if told.verdict == .failed {
        told.repro = .some(report.repro_of(entry.line_start, entry.symbol, told.seed, memory)!);
    }
    return told;
};

/// Turns the verdict of a `#traps` test around: the one trap it names passes, everything else fails.
const traps_judge := fn(
    expected: meta.TrapKind,
    entry: *Entry,
    link: *mut report.Link,
    told: *mut report.Report,
    memory: *mut arena.Arena,
) -> Result(void, error.Error) {
    if let .some(trapped) := told.trapped and not link.has_found() and
        property.is_expected(.some(expected), .some(trapped.kind), told.findings, told.findings_more)
        {
            *told = entry.begin();
            return;
        }
    if told.verdict == .failed {
        return;
    }
    let mut findings := report.Findings.create(memory);
    findings.add(.no_trap, f"it ended without the trap `{expected}` it names", .{}, told.seed)!;
    told.verdict = .failed;
    told.findings = findings.items.items;
};
