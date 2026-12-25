//! Tests, properties, contracts and live invariants. A function tagged `#test` is a test; with parameters it is a
//! property, run on drawn arguments. A failure names its seed and input, shows the log, spans and open objects that led
//! there, and prints the one command that runs it again.
//!
//! ```nya
//! const testing := scope "std/test";
//!
//! #test
//! const reversing_twice_changes_nothing := fn(items: Slice(*mut u8)) -> Result(void, error.Error) {
//!     let before := context.allocator.copy(items)!;
//!     slice.reverse(items);
//!     slice.reverse(items);
//!     testing.check(items == before);
//! };
//! ```
scope test;

const build := scope "std/build";
const environment := scope "std/environment";
const invariants := scope "std/test/invariant";
const log := scope "std/log";
const meta := scope "std/meta";
const process := scope "std/process";
const program_start := scope "std/start";
const properties := scope "std/test/property";
const reports := scope "std/test/report";
const runner := scope "std/test/run";
const sim := scope "std/sim";
const sources := scope "std/test/source";
const tags := scope "std/test/tags";

/// The language items of R-401: the tag `#test`, and the boundary below.
@lang(.test)
pub const Test := tags.Test;
pub const Traps := tags.Traps;
pub const traps := tags.traps;
pub const Source := sources.Source;
pub const Arbitrary := sources.Arbitrary;
pub const Report := reports.Report;
pub const Finding := reports.Finding;
pub const FindingKind := reports.FindingKind;
pub const Invariant := invariants.Invariant;
pub const InvariantStatistics := invariants.Statistics;
pub const watch := invariants.watch;
pub const unwatch := invariants.unwatch;
pub const is_sampled := invariants.is_sampled;
pub const invariants_run := invariants.run;
pub const invariants_quiet_point := invariants.quiet_point;
pub const invariants_read := invariants.statistics_read;
pub const invariants_never_met := invariants.never_met;
pub const invariants_reset := invariants.reset;
pub const root := runner.main;

/// Fails the running test when `condition` does not hold, and goes on, so one run shows every expectation that broke.
/// `assert` is for what the rest of the test cannot do without. The report shows the condition as written and, for a
/// comparison, what each side was; `detail` says what that does not, such as the row.
///
/// `testing.check(written == expected, f"row {row}");`
pub const check := fn(condition: meta.Expression, $detail: meta.Code = quote { "" }) -> meta.Code {
    let source := meta.source(condition);
    if condition.operator == .none {
        return quote {
            if not $condition {
                if properties.is_findings_full() {
                    properties.finding_skip();
                } else {
                    check_failed($source, "", $detail);
                }
            }
        };
    }
    let compared := meta.operator_code(condition.operator);
    let left := condition.left;
    let right := condition.right;
    let left_source := meta.source(left);
    let right_source := meta.source(right);
    return quote {
        let left_value := $left;
        let right_value := $right;
        if not $compared(left_value, right_value) {
            if properties.is_findings_full() {
                properties.finding_skip();
            } else {
                let sides := f"{$left_source} is {left_value:?} and {$right_source} is {right_value:?}";
                check_failed($source, sides, $detail);
            }
        }
    };
};

const check_failed := fn(source: String, sides: String, detail: String, site: meta.Location = meta.caller()) {
    let where_text := if sides == "" { "" } else { f", where {sides}" };
    let detail_text := if detail == "" { "" } else { f", {detail}" };
    log.error("a check failed", .{ condition = source, sides, detail });
    properties.finding_add(.check, f"{source}{where_text}{detail_text}", site);
};

/// How many checks have failed so far, for a test that says more once one has.
pub const failures_count := fn() -> u64 {
    return if let .some(findings) := context.test.findings { findings.total() } else { 0 };
};

/// Fails the running test with a message, and goes on.
pub const fail := fn(message: String, site: meta.Location = meta.caller()) {
    if properties.is_findings_full() {
        properties.finding_skip();
        return;
    }
    log.error("the test failed", .{ message });
    properties.finding_add(.check, message, site);
};

/// Runs `body`, R-334. A sound trap in it fails the running test and comes back here, with no `defer` of `body` run; an
/// unsound one ends the process, and the runner starts it again behind this test. Outside of `test` and `fuzz` builds
/// it only calls `body`.
@lang(.boundary)
pub const boundary := fn($body: fn(), site: meta.Location = meta.caller()) {
    if build.mode != .test and build.mode != .fuzz {
        body();
        return;
    }
    if let .some(trapped) := properties.bounded(body) {
        let at := trapped.site;
        log.error("a trap reached its boundary", .{ kind = trapped.kind, message = trapped.message, at });
        properties.finding_add(.trap, f"{trapped.kind}: {trapped.message}", if at.line > 0 { at } else { site });
    }
};

/// Runs `body`, which must trap with `kind`, and goes on. `#traps` is for a trap that ends the whole test or is
/// unsound; this one checks several in one test and what stands after them.
pub const expect_trap := fn(kind: meta.TrapKind, $body: fn(), site: meta.Location = meta.caller()) -> ?meta.Trap {
    let trapped := properties.bounded(body);
    if let .some(found) := trapped {
        if found.kind != kind {
            let message := f"it trapped with `{found.kind}` and not `{kind}`: {found.message}";
            properties.finding_add(.no_trap, message, site);
        }
    } else {
        properties.finding_add(.no_trap, f"it ended without the trap `{kind}`", site);
    }
    return trapped;
};

/// Calls `function` on drawn arguments that meet its entry clauses, and lets its asserts and the clause on its return
/// judge, R-320. `testing.contract(slice.sort);`
pub const contract := fn($function: meta.Declaration, cases: u32 = 100, site: meta.Location = meta.caller()) {
    properties.contract(function, cases, site);
};

pub const MainOptions := struct {
    arguments: Slice(*String) = .{};
    /// The whole disk the program sees.
    files: Slice(*sim.File) = .{};
    /// What it reads as its standard input.
    input: String = "";
    variables: Slice(*environment.Variable) = .{};
    /// Of its random numbers and of the faults.
    seed: u64 = 0;
    faults: Slice(*sim.FaultWeight) = .{};
};

/// Runs a program's `main` on a simulated platform, R-009. Its texts stand in `context.allocator`.
pub const main := fn($program: meta.Declaration, options: MainOptions) -> process.RunResult {
    meta.check(
        build.mode == .test or build.mode == .fuzz,
        .assert,
        "`testing.main` stands only in `test` and `fuzz` builds",
    );
    let mut simulated := sim.platform(
        .{
            seed = options.seed,
            files = options.files,
            faults = options.faults,
            arguments = options.arguments,
            variables = options.variables,
            input = options.input,
        },
    );
    defer simulated.destroy();
    let exit_code := simulated.run(fn() program_start.main_run(program));
    return .{ exit_code, output = simulated.output_text(), error_output = simulated.error_text() };
};
