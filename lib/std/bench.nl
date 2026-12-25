//! Benchmarks, R-167. A function tagged `#bench` times the loop over `run.iterations()`; what stands before it is
//! setup and costs nothing.
//!
//! ```nya
//! const benchmark := scope "std/bench";
//!
//! #bench
//! const keys_sort := fn(run: *mut benchmark.Run) {
//!     let keys := keys_make(4096);
//!     run.items = 4096;
//!     run.case("stable", fn[keys](run) { for _ in run.iterations() { slice.sort(keys.copy()); } });
//!     run.case("unstable", fn[keys](run) { for _ in run.iterations() { slice.sort_unstable(keys.copy()); } });
//! };
//! ```
//!
//! Time says how fast, instructions say what changed: they stay the same from run to run where time does not.
scope bench;

const allocation := scope "std/allocation";
const arena := scope "std/arena";
const cli := scope "std/cli";
const convert := scope "std/convert";
const cpu := scope "std/cpu";
const error := scope "std/error";
const file := scope "std/file";
const hash := scope "std/hash";
const io := scope "std/io";
const log := scope "std/log";
const map := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const process := scope "std/process";
const serde := scope "std/serde";
const slice := scope "std/slice";
const text := scope "std/text";
const time := scope "std/time";

/// Untimed rounds before the first timed one, which fault pages in and settle caches and branch predictors.
const WARMUP_ROUNDS: u32 = 3;
const ROUNDS: u32 = 31;
/// A round lasts at least this long, so that reading the clock is no part of the result.
const ROUND_NANOSECONDS_MIN: u64 = 100000;
const BATCH_MAX: u64 = 1 << 20;
/// A slowest round this many times the fastest means that something else ran beside it.
const NOISY_SPREAD: f64 = 2.0;
const THRESHOLD: f64 = 0.05;
const SITES_PRINTED: u64 = 5;
const STORE := "out/bench";

/// The tag `#bench`.
pub const Bench := struct {
    /// How far the median may rise past the last run's median and its spread, `0.05` for 5 percent. `.none` takes what
    /// `build.nl` states, or that number.
    threshold: ?f64 = .none;
};

pub const Bench.check := fn(_: *Bench, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let parameters := meta.parameters(target);
    if parameters.count == 1 and parameters[0].type == *mut Run and meta.result(target) == void {
        return .{};
    }
    return meta.refused(target.span, "a `#bench` function is `fn(run: *mut benchmark.Run)`");
};

/// Makes the optimizer believe `value` is read, so that the work behind it stays. `_ = value` does not.
@intrinsic("bench.keep", .{ effect = true })
pub const keep := fn(value: $T);

/// What one round cost, for one iteration.
const Sample := struct {
    nanoseconds: f64;
    counted: ?cpu.Reading;
};

/// What the benchmark function is given.
pub const Run := struct {
    /// How many items one iteration handles, for a time per item; 0 for none.
    items: u64 = 0;
    /// The most one item, or one iteration without items, may take. Past it the benchmark fails.
    budget: ?time.Duration = .none;
    name: String;
    batch: u64 = 1;
    spent_ns: u64 = 0;
    counted: ?cpu.Reading = .none;
    counters: ?*cpu.CounterGroup;
    is_timed: b8 = false;
    /// The loops this round began and did not end.
    loops_open: u32 = 0;
    /// A round ended inside its loop, so that its time is unknown.
    is_cut_short: b8 = false;
    /// What the benchmark's `case`, `latency` and `figure` calls came to, in order.
    results: Measurement[];
    /// The runner's memory, which outlives the rounds.
    memory: *mut arena.Arena;
    error_text: ?String = .none;
};

/// The loop to time. Called again in each round; each call times its own loop, and two in one round add up.
pub const Run.iterations := fn(run: *mut Run) -> Iterations {
    run.is_timed = true;
    return .{ run, left = run.batch };
};

pub const Iterations := struct {
    run: *mut Run;
    left: u64;
    is_started: b8 = false;
    started: time.Duration = .{};
    counters_started: ?cpu.Reading = .none;
};

pub const Iterations.Item := void;

pub const Iterations.walk := fn(iterations: Iterations) -> Iterations {
    return iterations;
};

pub const Iterations.next := fn(iterations: *mut Iterations) -> ?void {
    if iterations.left > 0 and iterations.is_started {
        iterations.left -= 1;
        return .some({});
    }
    let run := iterations.run;
    if not iterations.is_started {
        iterations.is_started = true;
        iterations.left -= 1;
        run.loops_open += 1;
        // The clock is read last here and first below, so that nothing of the runner is timed.
        if let .some(group) := run.counters {
            iterations.counters_started = .some(group.read());
        }
        iterations.started = context.clock.elapsed();
        return .some({});
    }
    let ended := context.clock.elapsed();
    run.loops_open -= 1;
    run.spent_ns += convert.exact(u64, (ended - iterations.started).nanoseconds());
    if let .some(group) := run.counters and let .some(before) := iterations.counters_started {
        let spent := group.read() - before;
        run.counted = .some(if let .some(sum) := run.counted { sum + spent } else { spent });
    }
    return .none;
};

pub const Verdict := enum u8 {
    ok;
    faster;
    regressed;
    /// Past the budget the benchmark states.
    over_budget;
    /// Nothing was timed.
    no_samples;
};

pub const Site := struct {
    site: String;
    count: f64;
    bytes: f64;
};

/// One line of the report and one `bench` event, R-336. Every time is of one iteration.
pub const Measurement := struct {
    nya: u32 = 1;
    event: String = "bench";
    /// The stable symbol, then ` / <case>` for a case.
    bench: String;
    unit: String = "ns";
    best_ns: f64 = 0.0;
    median_ns: f64 = 0.0;
    p99_ns: f64 = 0.0;
    worst_ns: f64 = 0.0;
    /// The slowest round over the fastest.
    spread: f64 = 0.0;
    /// Every round in the order it ran, so that a drift shows and not only its size.
    rounds_ns: Slice(*f64) = .{};
    batch: u64 = 1;
    items: u64 = 0;
    item_ns: ?f64 = .none;
    /// Over the first case of the same benchmark: 2.0 is twice as fast.
    against_first: ?f64 = .none;
    /// The least share of a round's time in which the processor counted, `.none` where the system counts nothing. Below
    /// 1 the four counts under it are estimates, scaled up from that share.
    counted_share: ?f64 = .none;
    /// Medians over the rounds, `.none` where the system counts none.
    instructions: ?f64 = .none;
    cycles: ?f64 = .none;
    branch_misses: ?f64 = .none;
    cache_misses: ?f64 = .none;
    /// Of one iteration, by the place that allocated, most bytes first. `.none` in a build that counts none, R-259.
    allocations: ?f64 = .none;
    allocated_bytes: ?f64 = .none;
    allocation_sites: Slice(*Site) = .{};
    budget_ns: ?f64 = .none;
    previous_median_ns: ?f64 = .none;
    previous_instructions: ?f64 = .none;
    threshold: f64 = THRESHOLD;
    verdict: Verdict = .ok;
    is_noisy: b8 = false;
    repro: String = "";
};

/// Times one of several ways to do the same thing. The first is what the others are compared with.
pub const Run.case := fn(run: *mut Run, name: String, $body: fn(run: *mut Run)) {
    let items := run.items;
    let budget := run.budget;
    let full_name := arena.print(run.memory, f"{run.name} / {name}").or(name);
    let mut inner := Run.{
        items,
        budget,
        name = full_name,
        counters = run.counters,
        results = .create(run.memory),
        memory = run.memory,
    };
    if measured(&mut inner, body) is .error(_) {
        run.error_text = .some("the memory for the rounds is used up");
        return;
    }
    if inner.error_text is .some(_) {
        run.error_text = inner.error_text;
    }
    if run.results.append(inner.results.items) is .error(_) {
        run.error_text = .some("the memory for the results is used up");
    }
};

pub const LatencyBudget := struct {
    median: ?time.Duration = .none;
    p99: ?time.Duration = .none;
};

/// Reports times the benchmark took itself, one for each request, frame or message: the median, the 99th percentile
/// and the worst. Sorts `samples`.
pub const Run.latency := fn(
    run: *mut Run,
    name: String,
    samples: Slice(*mut time.Duration),
    budget: LatencyBudget = .{},
) {
    let mut result := result_named(run, name);
    if samples.count == 0 {
        result.verdict = .no_samples;
        result_add(run, &result);
        return;
    }
    slice.sort_unstable(samples);
    let ns := fn(duration: time.Duration) -> f64 {
        return convert.round_nearest(f64, duration.nanoseconds());
    };
    let median := samples[rank_of(samples.count, 50)];
    let p99 := samples[rank_of(samples.count, 99)];
    result.best_ns = ns(samples[0]);
    result.median_ns = ns(median);
    result.p99_ns = ns(p99);
    result.worst_ns = ns(samples[samples.count - 1]);
    result.spread = if result.best_ns > 0.0 { result.worst_ns / result.best_ns } else { 0.0 };
    result.batch = samples.count;
    if budget.median.or(median) < median or budget.p99.or(p99) < p99 {
        result.verdict = .over_budget;
    }
    let budget_ns := if budget.p99 is .some(_) { budget.p99 } else { budget.median };
    result.budget_ns = if let .some(most) := budget_ns { .some(ns(most)) } else { .none };
    result_add(run, &result);
};

/// Reports a number that is no time, such as a compression ratio or the bytes of an index, beside the others.
pub const Run.figure := fn(run: *mut Run, name: String, value: f64, unit: String) {
    let mut result := result_named(run, name);
    result.unit = arena.print(run.memory, unit).or("");
    result.best_ns = value;
    result.median_ns = value;
    result.p99_ns = value;
    result.worst_ns = value;
    result.spread = 1.0;
    result_add(run, &result);
};

/// The place of the nearest rank: the smallest sample with at least `percent` of all at or below it.
const rank_of := fn(count: u64, percent: u64) -> u64
requires count > 0 and percent > 0 and percent <= 100
{
    return (count * percent + 99) / 100 - 1;
};

const result_named := fn(run: *mut Run, name: String) -> Measurement {
    return .{ bench = arena.print(run.memory, f"{run.name} / {name}").or(run.name) };
};

const result_add := fn(run: *mut Run, result: *Measurement) {
    if run.results.push(*result) is .error(_) {
        run.error_text = .some("the memory for the results is used up");
    }
};

/// Finds the batch, warms up, times the rounds and adds the result. A body that times nothing adds none of its own.
/// What it reports besides, a figure or a latency, is kept from its last timed round.
const measured := fn(run: *mut Run, $body: fn(run: *mut Run)) -> Result(void, arena.OutOfMemory) {
    let results_before := run.results.items.count;
    loop limit iterations 64 {
        round_run(run, body, results_before);
        if not run.is_timed or run.is_cut_short or run.spent_ns >= ROUND_NANOSECONDS_MIN or run.batch >= BATCH_MAX {
            break;
        }
        // Doubled and not worked out from the time so far, since a body need not take twice as long for two.
        run.batch = run.batch * 2;
    }
    if not run.is_timed {
        if run.results.items.count == results_before {
            run.results.push(.{ bench = run.name, verdict = .no_samples })!;
        }
        return;
    }
    for _ in 0 .. WARMUP_ROUNDS {
        round_run(run, body, results_before);
    }
    let samples := run.memory.push_uninitialized(Sample, ROUNDS)!;
    for index in 0 .. ROUNDS {
        round_run(run, body, results_before);
        let iterations := convert.round_nearest(f64, run.batch);
        samples[index] = .{
            nanoseconds = convert.round_nearest(f64, run.spent_ns) / iterations,
            counted = run.counted,
        };
    }
    if run.is_cut_short {
        run.error_text = .some("a loop over `run.iterations()` was left before its end, so its time is unknown");
        run.results.push(.{ bench = run.name, verdict = .no_samples })!;
        return;
    }
    let mut result := summarized(run, samples[..])!;
    allocations_measure(run, body, &mut result)!;
    run.results.push(result)!;
};

/// One round, whose reports replace those after the first `results_kept`.
const round_run := fn(run: *mut Run, $body: fn(run: *mut Run), results_kept: u64) {
    run.results.truncate(results_kept);
    run.spent_ns = 0;
    run.counted = .none;
    run.loops_open = 0;
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    body(run);
    run.is_cut_short = run.is_cut_short or run.loops_open > 0;
};

const median_of := fn(
    run: *Run,
    samples: Slice(*Sample),
    $read: fn(counters: *cpu.Counters) -> u64,
) -> Result(?f64, arena.OutOfMemory) {
    // The counts are dead once the median is read, and the result is a value.
    let mark := run.memory.scope_begin();
    defer run.memory.scope_end(mark);
    let counts := run.memory.push_uninitialized(u64, samples.count)!;
    for index in 0 .. samples.count {
        let .some(counted) := samples[index].counted else {
            return .value(.none);
        };
        let .some(counters) := counted.scaled() else {
            return .value(.none);
        };
        counts[index] = read(&counters);
    }
    slice.sort_unstable(counts);
    let middle := convert.round_nearest(f64, counts[rank_of(counts.count, 50)]);
    return .value(.some(middle / convert.round_nearest(f64, run.batch)));
};

const summarized := fn(run: *mut Run, samples: Slice(*Sample)) -> Result(Measurement, arena.OutOfMemory) {
    let rounds := run.memory.push_uninitialized(f64, samples.count)!;
    // The sorted copy is dead once the result is made; `rounds` stands before the mark since the result keeps it.
    let mark := run.memory.scope_begin();
    defer run.memory.scope_end(mark);
    let sorted := run.memory.push_uninitialized(f64, samples.count)!;
    let mut counted_share: ?f64 = .none;
    for index in 0 .. samples.count {
        rounds[index] = samples[index].nanoseconds;
        sorted[index] = samples[index].nanoseconds;
        if let .some(counted) := samples[index].counted {
            counted_share = .some(math.min(counted_share.or(1.0), counted.share()));
        }
    }
    slice.sort_unstable_by(sorted, fn(left, right) *left < *right);
    let best := sorted[0];
    let worst := sorted[sorted.count - 1];
    let mut result := Measurement.{
        bench = run.name,
        best_ns = best,
        median_ns = sorted[rank_of(sorted.count, 50)],
        p99_ns = sorted[rank_of(sorted.count, 99)],
        worst_ns = worst,
        spread = if best > 0.0 { worst / best } else { 0.0 },
        rounds_ns = rounds[..],
        batch = run.batch,
        items = run.items,
        counted_share,
    };
    if run.items > 0 {
        result.item_ns = .some(best / convert.round_nearest(f64, run.items));
    }
    result.instructions = median_of(run, samples, fn(counters) counters.instructions)!;
    result.cycles = median_of(run, samples, fn(counters) counters.cycles)!;
    result.branch_misses = median_of(run, samples, fn(counters) counters.branch_misses)!;
    result.cache_misses = median_of(run, samples, fn(counters) counters.cache_misses)!;
    result.is_noisy = result.spread > NOISY_SPREAD;
    if let .some(budget) := run.budget {
        let most := convert.round_nearest(f64, budget.nanoseconds());
        result.budget_ns = .some(most);
        if result.item_ns.or(best) > most {
            result.verdict = .over_budget;
        }
    }
    return result;
};

/// One more round, untimed, with what each place allocated in it. Setup allocates in it too, so the
/// batch is as large as in a timed round and setup is spread over it.
const allocations_measure := fn(
    run: *mut Run,
    $body: fn(run: *mut Run),
    result: *mut Measurement,
) -> Result(void, arena.OutOfMemory) {
    if not allocation.IS_TRACKED {
        return;
    }
    // Both tables and the index over the first are dead once the sites are printed, which `run.memory` keeps.
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let rows_before := context.temporary.push_uninitialized(allocation.Tally, allocation.ROWS_MAX)!;
    let rows_after := context.temporary.push_uninitialized(allocation.Tally, allocation.ROWS_MAX)!;
    let before := context.allocations.sites(rows_before, .total_bytes);
    // What this round reports is dropped again, since a build that counts no allocations has no such round.
    let results_kept := run.results.items.count;
    round_run(run, body, results_kept);
    run.results.truncate(results_kept);
    let after := context.allocations.sites(rows_after, .total_bytes);
    let mut before_first := map.Map(u64, u64).create(.{ memory = .some(context.temporary), hashing = .fast });
    for position in 0 .. before.count {
        _ = before_first.get_or_put(tally_key(&before[position]), position);
    }
    let iterations := convert.round_nearest(f64, run.batch);
    let mut sites: Site[] = .create(run.memory);
    let mut count: f64 = 0.0;
    let mut bytes: f64 = 0.0;
    for row in after {
        let mut grown_count := row.total_count;
        let mut grown_bytes := row.total_bytes;
        if let .some(old) := tally_before(&before_first, before, row) {
            grown_count -= old.total_count;
            grown_bytes -= old.total_bytes;
        }
        if grown_count == 0 {
            continue;
        }
        let at := row.site;
        let site := Site.{
            site = arena.print(run.memory, f"{at.file}:{at.line}:{at.column}")!,
            count = convert.round_nearest(f64, grown_count) / iterations,
            bytes = convert.round_nearest(f64, grown_bytes) / iterations,
        };
        count += site.count;
        bytes += site.bytes;
        sites.push(site)!;
    }
    slice.sort_by(sites.items, fn(left, right) left.bytes > right.bytes);
    sites.truncate(math.min(sites.items.count, SITES_PRINTED));
    result.allocations = .some(count);
    result.allocated_bytes = .some(bytes);
    result.allocation_sites = sites.items;
};

/// Where a row files in the index, from its site and owner. Rows of one site that differ by name share a key, which
/// `tally_before` tells apart.
const tally_key := fn(row: *allocation.Tally) -> u64 {
    return hash.of_seeded(row.site, meta.enum_value(row.owner));
};

const tally_is_same := fn(left: *allocation.Tally, right: *allocation.Tally) -> b8 {
    return left.site == right.site and left.owner == right.owner and left.name == right.name;
};

/// The first of `before` that counts what `row` counts. `first` holds the first row of each key, so only a row that
/// shares its key with another is searched for.
const tally_before := fn(
    first: *map.Map(u64, u64),
    before: Slice(*allocation.Tally),
    row: *allocation.Tally,
) -> ?*allocation.Tally {
    let .some(position) := first.get(tally_key(row)) else {
        return .none;
    };
    if tally_is_same(&before[position], row) {
        return .some(&before[position]);
    }
    for old in before {
        if tally_is_same(old, row) {
            return .some(old);
        }
    }
    return .none;
};

// The runner.

const BENCHES := meta.tagged(Bench);

/// What `nya bench` passes on.
#cli.Program.{ name = "nya bench" }
const Options := struct {
    only: ?String = .none;
    match: ?String = .none;
    /// What `build.bench(.{ threshold })` states.
    threshold: ?f64 = .none;
    /// How a `repro` starts: with the path and the words this run was started with, R-338.
    #cli.Flag.{ hidden = true }
    line_start: String = "nya bench";
};

/// The root of a `bench` build, R-248. Leaves with 1 when a benchmark regressed or missed its budget.
pub const main := fn() -> Result(process.Exit, error.Error) {
    let options := cli.parse(Options);
    let mut memory := arena.Arena.create(.{ capacity_bytes = 1 << 32 })!;
    defer memory.destroy();
    let mut group := cpu.CounterGroup.open();
    defer {
        if let .some(opened) := &mut group {
            opened.close();
        }
    }
    if group is .none {
        log.warn("this system counts no instructions for a program, so the results hold times alone");
    }
    let mut is_failed := false;
    unroll for entry in BENCHES {
        let symbol := entry.target.symbol;
        let is_only := if let .some(only) := options.only {
            symbol == only or text.starts_with(symbol, f"{only}(")
        } else {
            text.contains(symbol, options.match.or(""))
        };
        if is_only {
            let mark := memory.scope_begin();
            defer memory.scope_end(mark);
            let mut run := Run.{
                name = symbol,
                counters = if let .some(opened) := &group { .some(opened) } else { .none },
                results = .create(&mut memory),
                memory = &mut memory,
            };
            measured(&mut run, entry.target)!;
            if let .some(reason) := run.error_text {
                io.eprintln(f"{symbol}: {reason}");
                is_failed = true;
            }
            let threshold := entry.tag.threshold.or(options.threshold.or(THRESHOLD));
            is_failed = results_tell(symbol, &mut run, threshold, options.line_start)! or is_failed;
        }
    }
    return process.Exit.(if is_failed { 1 } else { 0 });
};

/// Compares each result with the last run's, stores and prints it; true when one failed.
const results_tell := fn(symbol: String, run: *mut Run, threshold: f64, line_start: String) -> Result(b8, error.Error) {
    file.Directory.create(STORE)!;
    let mut is_failed := false;
    let mut first_ns: ?f64 = .none;
    for result in &mut run.results.items {
        result.threshold = threshold;
        result.repro = arena.print(run.memory, f"{line_start} -only \"{symbol}\"")!;
        if result.unit == "ns" and result.best_ns > 0.0 {
            result.against_first = if let .some(first) := first_ns { .some(first / result.best_ns) } else { .none };
            first_ns = .some(first_ns.or(result.best_ns));
        }
        // A name twice in one benchmark is two rows of the store, the second by its place among them.
        let mut occurrence: u64 = 0;
        for other in run.results.items {
            if other.bench == result.bench {
                occurrence += 1;
            }
            if meta.address(other) == meta.address(result) {
                break;
            }
        }
        let path := f"{STORE}/{hash.of((result.bench, occurrence)):0>16x}.json";
        if let .some(previous) := previous_read(path, run.memory)! and result.verdict != .no_samples {
            compared(result, &previous);
        }
        let mut line := text.Buffer.create(run.memory);
        serde.json_write(&mut line, result)!;
        // A regressed run is not stored: the next one would pass by being as slow.
        if result.verdict == .ok or result.verdict == .faster {
            file.write(path, line.view())!;
        } else {
            is_failed = true;
        }
        io.println(line.view());
    }
    return is_failed;
};

const previous_read := fn(path: String, memory: *mut arena.Arena) -> Result(?Measurement, error.Error) {
    if not file.exists(path)! {
        return .value(.none);
    }
    let bytes := file.read_all(path, memory)!;
    if let .value(previous) := serde.json_parse(Measurement, bytes, memory) {
        return .value(.some(previous));
    }
    // Written by another version of this file.
    log.warn("the last run of a benchmark cannot be read, so nothing is compared", .{ path });
    return .value(.none);
};

const compared := fn(result: *mut Measurement, previous: *Measurement) {
    result.previous_median_ns = .some(previous.median_ns);
    result.previous_instructions = previous.instructions;
    if result.verdict != .ok or result.unit != "ns" {
        return;
    }
    // How far the last run's rounds stood apart is no change, R-167.
    let apart := previous.p99_ns - previous.best_ns;
    if result.median_ns > (previous.median_ns + apart) * (1.0 + result.threshold) {
        result.verdict = .regressed;
    } else if result.median_ns < previous.median_ns * (1.0 - result.threshold) - apart {
        result.verdict = .faster;
    }
};

/// The human form: the name, the best, median, 99th percentile and spread, then a line for each further thing known.
pub const Measurement.format := fn(
    result: *Measurement,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    if result.verdict == .no_samples {
        out.write(f"{result.bench}: no samples; loop over `run.iterations()`")!;
        return;
    }
    if result.unit != "ns" {
        out.write(f"{result.bench}: {result.median_ns:.1} {result.unit}")!;
        return;
    }
    out.write(f"{result.bench}: best {result.best_ns:.1} ns, median {result.median_ns:.1} ns")!;
    out.write(f", p99 {result.p99_ns:.1} ns, worst {result.worst_ns:.1} ns, spread {result.spread:.2}x")!;
    if let .some(item) := result.item_ns {
        out.write(f", {item:.3} ns an item")!;
    }
    if let .some(ratio) := result.against_first {
        out.write(f", {ratio:.2}x the first")!;
    }
    if let .some(instructions) := result.instructions {
        out.write(f"\n  {instructions:.0} instructions")!;
        if let .some(before) := result.previous_instructions {
            out.write(f", {before:.0} before")!;
        }
        if let .some(cycles) := result.cycles {
            out.write(f", {cycles:.0} cycles")!;
        }
        if let .some(misses) := result.branch_misses {
            out.write(f", {misses:.2} branch misses")!;
        }
        if let .some(misses) := result.cache_misses {
            out.write(f", {misses:.2} cache misses")!;
        }
        if let .some(share) := result.counted_share and share < 1.0 {
            out.write(f"; estimated, counted {share * 100.0:.0}% of the time")!;
        }
    }
    if let .some(count) := result.allocations {
        out.write(f"\n  {count:.2} allocations, {result.allocated_bytes.or(0.0):.0} bytes")!;
        for site in result.allocation_sites {
            out.write(f"\n    {site.site}: {site.count:.2}, {site.bytes:.0} bytes")!;
        }
    }
    if let .some(budget) := result.budget_ns {
        out.write(f"\n  budget {budget:.0} ns")!;
        if result.verdict == .over_budget {
            out.write(", over it")!;
        }
    }
    if let .some(previous) := result.previous_median_ns {
        out.write(f"\n  {result.verdict}, median {previous:.1} ns before, threshold {result.threshold * 100.0:.0}%")!;
    }
    if result.is_noisy {
        out.write(f"\n  noisy: something else ran beside it; batch {result.batch}")!;
    }
    if result.verdict == .regressed or result.verdict == .over_budget {
        out.write(f"\n  {result.repro}")!;
    }
};
