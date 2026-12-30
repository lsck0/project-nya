//! What the program can run: every function tagged `#workflow.Job` or `#workflow.Workflow`, gathered while compiling, so
//! there is no list to keep. A kind's name is what the database calls it.
scope kind;

const error := scope "std/error";
const iter := scope "std/iter";
const list := scope "std/list";
const math := scope "std/math";
const meta := scope "std/meta";
const model := scope "std/workflow/model";
const runs := scope "std/workflow/run";
const schedules := scope "std/workflow/schedule";
const time := scope "std/time";

pub const KINDS_MAX: u64 = 64;
pub const ATTEMPTS_MAX: u32 = 1000;

const WAIT_FIRST: time.Duration = time.seconds(1);
const WAIT_LONGEST: time.Duration = time.hours(1);
/// Doublings of the first wait after which it is past the longest one.
const DOUBLINGS_MAX: u32 = 12;

pub const Policy := struct {
    /// Attempts before the job is dead. Each finished step of a workflow starts the count again.
    attempts: u32 = 5;
    /// The wait after the first failure, the second and so on; the last repeats. Empty: 1 s, doubling, up to 1 h.
    waits: Slice(*time.Duration) = .{};
    /// Each wait is shortened by a random part of up to this much of itself, so jobs that failed together do not all
    /// return together.
    jitter: f64 = 0.1;
    /// How long a job stays with a worker that gives no sign of life. A `Worker` gives one every third of it while the
    /// body runs, so a slow body keeps its job. Under `Queue.run_next` only `renew` and the steps do, so set it above the
    /// longest body there, or another thread may begin the job again.
    lease: time.Duration = time.seconds(30);
    /// Jobs of the kind that run at one time. 0 sets no bound.
    concurrency: u32 = 0;
    /// The highest runs first.
    priority: s32 = 0;
    schedule: schedules.Schedule = .never;
};

/// On a `fn(attempt: *mut workflow.Attempt, argument: T) -> Result(R, error.Error)`. The argument may be left out.
pub const Job := struct {
    /// The function's name where empty. A job queued under a name that no program has stays where it is.
    name: String = "";
    policy: Policy = .{};
};

/// On a `fn(run: *mut workflow.Run, argument: T) -> Result(R, error.Error)`. The argument may be left out.
pub const Workflow := struct {
    /// Raised with each change to the steps. A program of a lower version leaves alone what a higher one ran.
    version: u32 = 1;
    name: String = "";
    policy: Policy = .{};
};

pub const Job.check := fn(stated: *Job, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    return kind_check(target, stated.name, &stated.policy, *mut runs.Attempt);
};

pub const Workflow.check := fn(stated: *Workflow, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    if stated.version == 0 {
        return problem(target, "a workflow's `version` is at least 1");
    }
    return kind_check(target, stated.name, &stated.policy, *mut runs.Run);
};

const kind_check := fn(
    target: meta.Declaration,
    name: String,
    policy: *Policy,
    First: type,
) -> Slice(*meta.Diagnostic) {
    let parameters := meta.parameters(target);
    if parameters.count == 0 or parameters.count > 2 or parameters[0].type != First {
        return problem(target, f"it takes a `{First}` and at most one argument after it");
    }
    if not is_result(meta.result(target)) {
        return problem(target, "it returns a `Result(R, error.Error)`, `Result(void, error.Error)` without a value");
    }
    if name.count > 0 and not model.is_name(name) {
        return problem(target, "a name is 1 to 63 printable ASCII characters without space, `#` and `@`");
    }
    if policy.attempts == 0 or policy.attempts > ATTEMPTS_MAX {
        return problem(target, f"`attempts` is 1 to {ATTEMPTS_MAX}");
    }
    if policy.jitter < 0.0 or policy.jitter > 1.0 {
        return problem(target, "`jitter` is a part of the wait, 0 to 1");
    }
    if policy.lease < time.seconds(1) or policy.lease > time.hours(24) {
        return problem(target, "`lease` is a second to a day");
    }
    for wait in policy.waits {
        if wait.nanoseconds() < 0 {
            return problem(target, "no wait is negative");
        }
    }
    if let .error(wrong) := policy.schedule.next(time.EPOCH) {
        return problem(target, f"`schedule` is wrong: {wrong}");
    }
    if not (policy.schedule is .never) and ArgumentOf(target) != void {
        return problem(target, "nobody gives a scheduled job its argument; use `Queue.schedule`");
    }
    return .{};
};

const problem := fn(target: meta.Declaration, message: String) -> Slice(*meta.Diagnostic) {
    return meta.arena().copy(.{ meta.Diagnostic.error(target.span, message) }).or(.{});
};

const is_result := fn(T: type) -> b8 {
    return meta.generic(T) == Result and meta.argument_types(T)[1] == error.Error;
};

// What a function says about itself.

pub const is_kind := fn(target: meta.Declaration) -> b8 {
    return meta.tag_find(target, Job) is .some(_) or meta.tag_find(target, Workflow) is .some(_);
};

/// The type of what is queued with it, `void` for a function that takes nothing.
pub const ArgumentOf := fn(target: meta.Declaration) -> type {
    let parameters := meta.parameters(target);
    return if parameters.count == 2 { parameters[1].type } else { void };
};

pub const ResultOf := fn(target: meta.Declaration) -> type {
    return meta.argument_types(meta.result(target))[0];
};

pub const Kind := struct {
    name: String;
    is_workflow: b8;
    version: u32;
    policy: Policy;
    /// In `TARGETS`, by which `call` finds the function.
    position: u64;
};

/// The kind of a tagged function: `kind.of(mail_send).name`.
pub const of := fn($target: meta.Declaration) -> *Kind
requires meta.require(is_kind(target), "tag the function `#workflow.Job` or `#workflow.Workflow` to queue it")
{
    const NAME := name_of(target);
    let .some(known) := find(NAME) else {
        unreachable("every tagged function has its kind");
    };
    return known;
};

const name_of := fn(target: meta.Declaration) -> String {
    let own := switch meta.tag_find(target, Workflow) {
        case .some(stated): { stated.name };
        case .none: { meta.tag_find(target, Job).or(.{}).name };
    };
    return if own.count > 0 { own } else { target.name };
};

const targets_all := fn() -> Slice(*meta.Declaration) {
    let mut targets := list.DynamicArray(meta.Declaration).create(meta.arena());
    for entry in meta.tagged(Job) {
        push(&mut targets, entry.target);
    }
    for entry in meta.tagged(Workflow) {
        push(&mut targets, entry.target);
    }
    return targets.items;
};

const TARGETS := targets_all();

/// Every kind of the program.
pub const KINDS: Slice(*Kind) = kinds_all();

const kinds_all := fn() -> Slice(*Kind) {
    let mut kinds := list.DynamicArray(Kind).create(meta.arena());
    for (position, target) in TARGETS |> iter.enumerate() {
        let name := name_of(*target);
        if kinds.items |> iter.any(fn[name](known) known.name == name) {
            meta.fail_at_value(name, f"two jobs are called `{name}`; give one of them a `name`");
        }
        let workflow := meta.tag_find(*target, Workflow);
        let made := switch workflow {
            case .some(stated): { Kind.{
                name,
                is_workflow = true,
                version = stated.version,
                policy = stated.policy,
                position,
            } };
            case .none: {
                let policy := meta.tag_find(*target, Job).or(.{}).policy;
                Kind.{ name, is_workflow = false, version = 0, policy, position }
            };
        };
        push(&mut kinds, made);
    }
    if kinds.items.count > KINDS_MAX {
        meta.trap(.unreachable, f"a program has at most {KINDS_MAX} kinds of jobs");
    }
    return kinds.items;
};

const push := fn(items: *mut $T[], item: T) {
    if items.push(item) is .error(_) {
        meta.trap(.out_of_memory, "no memory to list the kinds of jobs");
    }
};

/// `.none` for a name only another program, or another version of this one, has.
pub const find := fn(name: String) -> ?*Kind {
    for known in KINDS {
        if known.name == name {
            return .some(known);
        }
    }
    return .none;
};

/// How long the job waits after `attempts` of them failed.
pub const Policy.wait_after := fn(policy: *Policy, attempts: u32) -> time.Duration
requires attempts > 0
{
    let whole := if policy.waits.count > 0 {
        policy.waits[math.min(u64.(attempts), policy.waits.count) - 1]
    } else if attempts > DOUBLINGS_MAX {
        WAIT_LONGEST
    } else {
        math.min(WAIT_FIRST * (s64.(1) << (attempts - 1)), WAIT_LONGEST)
    };
    let part := 1.0 - policy.jitter * context.random.unit(f64);
    return time.Duration.from_seconds(whole.seconds() * part).or(whole);
};

// Running one. A comparison with each constant index becomes one switch, and each call is direct.

/// Reads the argument, calls the function and gives its result as a row holds it.
pub const call := fn(position: u64, run: *mut runs.Run) -> Result(Slice(*u8), error.Error) {
    unroll for (index, target) in TARGETS |> iter.enumerate() {
        if index == position {
            let result := called(target, run)!;
            return model.value_write(run.attempt.memory, result);
        }
    }
    unreachable("a kind's position is one of `TARGETS`");
};

const called := fn($target: meta.Declaration, run: *mut runs.Run) -> Result(ResultOf(target), error.Error)
requires meta.parameters(target).count == 1
{
    return target(given(meta.parameters(target)[0].type, run));
};

const called := fn($target: meta.Declaration, run: *mut runs.Run) -> Result(ResultOf(target), error.Error)
requires meta.parameters(target).count == 2
{
    let attempt := &mut run.attempt;
    let place := f"argument of workflow_jobs {s64.(attempt.job.id)}";
    let argument := switch model.value_read(ArgumentOf(target), attempt.argument, attempt.memory, place) {
        case .value(argument): { argument };
        // The same bytes read no better at the next attempt.
        case .error(failure): { return .error(attempt.refuse(f"{failure.name}: {failure.message}")); };
    };
    return target(given(meta.parameters(target)[0].type, run), argument);
};

const given := fn(T: type, run: *mut runs.Run) -> T
requires T == *mut runs.Run
{
    return run;
};

const given := fn(T: type, run: *mut runs.Run) -> T
requires T == *mut runs.Attempt
{
    return &mut run.attempt;
};
