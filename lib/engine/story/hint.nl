//! Hints: one at a time, when its moment comes, until the player did what it teaches. A player who does it unasked
//! never sees it.
scope hint;

const .{ arena, error, io, live, log, math, meta, text } := scope "std";
const condition := scope "engine/rules/condition";
const .{ Restored, Restoring, Saved, table_save } := scope "engine/behaviour/restored";
const .{ Keyed } := scope "std/keyed";
const .{ Subject, explain, holds } := scope "engine/rules/subject";
const shown := scope "engine/shown";

pub const Hint := struct(Id: type, S: type) {
    id: Id;
    /// A key of the game's texts.
    text: String;
    /// When it may come up. Once this no longer holds its moment has passed, for good.
    show: condition.Condition(S.Check);
    /// The player has done it.
    done: ?condition.Condition(S.Check) = .none;
    /// The one that comes before it.
    after: ?Id = .none;
    /// The highest of those that may come up does, of equal ones the first.
    priority: s32 = 0;
    /// How long no hint was up before it.
    quiet_seconds: f32 = 0.0;
} requires quiet_seconds >= 0;

pub const Hints := struct(Id: type, S: type) {
    all: Slice(*Hint(Id, S));
} requires Id: Enumeration + Equatable and S: Subject;

pub const HintsProblem := union(Id: type) {
    missing: Id;
    twice: Id;
    /// It follows itself, on its own or around a loop.
    circular: Id;
    /// A condition of it nests deeper than `condition.DEPTH_MAX`.
    too_deep: Id;
};

pub const HintsProblem.format := fn(
    problem: *HintsProblem($Id),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *problem {
        case .missing(id): { out.write(f"there is no hint `{id}`")!; };
        case .twice(id): { out.write(f"there are two hints `{id}`")!; };
        case .circular(id): { out.write(f"the hint `{id}` comes after itself")!; };
        case .too_deep(id): {
            out.write(f"a condition of the hint `{id}` nests more than {condition.DEPTH_MAX} deep")!;
        };
    }
};

/// `hints` itself once each is in it once, none waits for itself and every condition can be asked. Called on a
/// constant, a failure is the build's.
pub const Hints.checked := fn(hints: Hints($Id, $S)) -> Result(Hints(Id, S), HintsProblem(Id)) {
    for wanted in meta.values(Id) {
        let mut found: u32 = 0;
        for one in hints.all {
            found += if one.id == *wanted { 1 } else { 0 };
        }
        if found != 1 {
            return .error(if found == 0 { .missing(*wanted) } else { .twice(*wanted) });
        }
    }
    for one in hints.all {
        let is_done_too_deep := if let .some(done) := one.done { done.checked() is .error(_) } else { false };
        if one.show.checked() is .error(_) or is_done_too_deep {
            return .error(.too_deep(one.id));
        }
        // A chain passes every other hint once at most; one that goes on has looped.
        let mut before := one.after;
        for _ in 0 .. hints.all.count {
            if let .some(id) := before {
                before = hints.get(id).after;
            }
        }
        if before is .some(_) {
            return .error(.circular(one.id));
        }
    }
    return .value(hints);
};

pub const Hints.get := fn(hints: *Hints($Id, $S), id: Id) -> *Hint(Id, S) {
    for one in hints.all {
        if one.id == id {
            return one;
        }
    }
    // `checked` found every one.
    unreachable;
};

@serialized
pub const HintState := enum u8 {
    waiting = 0;
    shown = 1;
    /// The player did it.
    done = 2;
    /// The player closed it.
    dismissed = 3;
    /// Its moment passed while it was shown.
    missed = 4;
};

const WAITING: u64 = 0;
const DONE: u64 = 1;
const DISMISSED: u64 = 2;
const MISSED: u64 = 3;
const SHOWN: u64 = 4;
const QUIET: u64 = 5;
const SILENT: u64 = 0;
const SHOWING: u64 = 1;
const OFF: u64 = 2;

/// What one player has seen, a new one nothing: `.{}`. Save `progress.save()`, and `Hints.restore` takes it back.
pub const HintProgress := struct(Id: type) {
    states: Keyed(Id, HintState) = meta.zero(Keyed(Id, HintState));
    /// Whether the player wants none.
    is_off: b8 = false;
    /// How long no hint has been up, this run's.
    quiet_seconds: f32 = 0.0;
    /// How often one came up, this run's.
    times_shown: u32 = 0;
};

pub const HintProgress.KIND: live.Kind = .{
    name = "story hints",
    numbers = .{
        .{ name = "waiting" },
        .{ name = "done" },
        .{ name = "dismissed" },
        .{ name = "missed" },
        .{ name = "times shown" },
        .{ name = "quiet", unit = .nanoseconds },
    },
    states = .{ "quiet", "showing", "off" },
};

pub const HintProgress.show := fn(progress: *HintProgress($Id), object: live.Object) {
    let mut counts: u64[4] = .{ 0, 0, 0, 0 };
    let mut is_showing := false;
    for (_, state) in progress.states.walk() {
        switch *state {
            case .waiting: { counts[WAITING] += 1; };
            case .done: { counts[DONE] += 1; };
            case .dismissed: { counts[DISMISSED] += 1; };
            case .missed: { counts[MISSED] += 1; };
            case .shown: { is_showing = true; };
        }
    }
    for number in 0 .. counts.count {
        context.live.set(object, number, counts[number]);
    }
    context.live.set(object, SHOWN, progress.times_shown);
    context.live.set(object, QUIET, shown.nanoseconds(f64.(progress.quiet_seconds)));
    context.live.state_set(object, if progress.is_off { OFF } else if is_showing { SHOWING } else { SILENT });
};

/// What a save keeps of it.
pub const HintsSaved := struct(Id: type) {
    states: Saved(Id, HintState) = .{};
    is_off: b8 = false;
};

pub const HintProgress.save := fn(progress: *HintProgress($Id)) -> HintsSaved(Id) {
    return .{ states = table_save(&progress.states), is_off = progress.is_off };
};

/// A save's, and what became of each hint in it.
pub const Hints.restore := fn(
    hints: *Hints($Id, $S),
    memory: *mut arena.Arena,
    saved: *HintsSaved(Id),
) -> Result(struct { progress: HintProgress(Id); restored: Restored; }, arena.OutOfMemory) {
    let mut progress: HintProgress(Id) = .{ is_off = saved.is_off };
    let mut restoring := Restoring.create(memory);
    restoring.table("hint", &mut progress.states, &saved.states)!;
    return .value(.{ progress, restored = restoring.finish("hints") });
};

const HintProgress.is_over := fn(progress: *HintProgress($Id), id: Id) -> b8 {
    let state := *progress.states[id];
    return state != .waiting and state != .shown;
};

const HintProgress.end := fn(progress: *mut HintProgress($Id), id: Id, state: HintState) {
    *progress.states[id] = state;
    log.debug("a hint is over", .{ hint = id, how = state });
};

/// The hint to show now, the same one until it is over.
pub const Hints.tick := fn(
    hints: *Hints($Id, $S),
    progress: *mut HintProgress(Id),
    subject: *S,
    seconds: f32,
) -> ?*Hint(Id, S)
requires seconds >= 0
{
    @trace("story.hint.tick") {
        return if progress.is_off { .none } else { hints.advance(progress, subject, seconds) };
    }
};

const Hints.advance := fn(
    hints: *Hints($Id, $S),
    progress: *mut HintProgress(Id),
    subject: *S,
    seconds: f32,
) -> ?*Hint(Id, S) {
    let mut was_up := false;
    for one in hints.all {
        if *progress.states[one.id] != .shown {
            continue;
        }
        was_up = true;
        let is_finished := is_done(one, subject);
        if not is_finished and holds(&one.show, subject) {
            return .some(one);
        }
        progress.end(one.id, if is_finished { .done } else { .missed });
    }
    progress.quiet_seconds = if was_up { 0.0 } else { progress.quiet_seconds + seconds };

    for one in hints.all {
        if not progress.is_over(one.id) and is_done(one, subject) {
            progress.end(one.id, .done);
        }
    }
    let .some(found) := hints.best(progress, subject) else {
        return .none;
    };
    *progress.states[found.id] = .shown;
    progress.times_shown = math.add_saturate(progress.times_shown, 1);
    log.debug("a hint is shown", .{ hint = found.id, after_quiet = progress.quiet_seconds });
    return .some(found);
};

/// The one whose turn it is while none is up.
const Hints.best := fn(hints: *Hints($Id, $S), progress: *HintProgress(Id), subject: *S) -> ?*Hint(Id, S) {
    let mut best: ?*Hint(Id, S) = .none;
    for one in hints.all {
        let is_next := if let .some(before) := one.after { progress.is_over(before) } else { true };
        let is_higher := if let .some(other) := best { one.priority > other.priority } else { true };
        let is_free := is_next and is_higher and not progress.is_over(one.id);
        if is_free and one.quiet_seconds <= progress.quiet_seconds and holds(&one.show, subject) {
            best = .some(one);
        }
    }
    return best;
};

const is_done := fn(hint: *Hint($Id, $S), subject: *S) -> b8 {
    return if let .some(done) := hint.done { holds(&done, subject) } else { false };
};

/// The player closed it, or never wants to see it.
pub const HintProgress.dismiss := fn(progress: *mut HintProgress($Id), id: Id) {
    if *progress.states[id] == .shown {
        progress.quiet_seconds = 0.0;
    }
    progress.end(id, .dismissed);
};

/// The first thing that keeps a hint from being shown, in the order they are asked.
pub const HintHeld := enum u8 {
    /// It is up.
    nothing;
    hints_off;
    /// Its `state` says how it ended.
    over;
    /// The player did it before it was ever shown.
    already_done;
    /// The one it comes after is not over.
    after_another;
    /// Its condition does not hold, `show` saying which part.
    not_its_moment;
    /// Another is up, or one of a higher priority goes first.
    behind_another;
    /// The pause since the last one is too short yet.
    too_soon;
    /// The next tick shows it.
    next_tick;
};

/// Everything a hint waits for, since it may be more than one thing.
pub const HintReasons := struct(Id: type, S: type) {
    id: Id;
    state: HintState;
    held_by: HintHeld;
    /// What it comes after, while that is not over.
    after: ?Id;
    /// What is up or goes first.
    behind: ?Id;
    /// How much longer no hint may be up, 0 once it is long enough.
    seconds_left: f32;
    show: Slice(*condition.Line(S.Check));
    /// Empty where it has no `done`.
    done: Slice(*condition.Line(S.Check));
};

/// Why a hint is not shown, or that it is, as the last tick left it.
pub const Hints.reasons := fn(
    hints: *Hints($Id, $S),
    memory: *mut arena.Arena,
    progress: *HintProgress(Id),
    subject: *S,
    id: Id,
) -> Result(HintReasons(Id, S), arena.OutOfMemory) {
    let one := hints.get(id);
    let state := *progress.states[id];
    let mut after: ?Id = .none;
    if let .some(before) := one.after and not progress.is_over(before) {
        after = .some(before);
    }
    let mut behind: ?Id = .none;
    if let .some(best) := hints.best(progress, subject) and best.id != id {
        behind = .some(best.id);
    }
    for other in hints.all {
        if *progress.states[other.id] == .shown {
            behind = if other.id == id { .none } else { .some(other.id) };
        }
    }
    let seconds_left := math.max(one.quiet_seconds - progress.quiet_seconds, 0.0);
    // The first line is the whole condition, which `explain` answers as `holds` does, so it is asked once.
    let show := explain(memory, &one.show, subject)!;

    let held_by: HintHeld = if progress.is_off {
        .hints_off
    } else if state == .shown {
        .nothing
    } else if progress.is_over(id) {
        .over
    } else if is_done(one, subject) {
        .already_done
    } else if after is .some(_) {
        .after_another
    } else if not show[0].holds {
        .not_its_moment
    } else if behind is .some(_) {
        .behind_another
    } else if seconds_left > 0 {
        .too_soon
    } else {
        .next_tick
    };
    let mut done: Slice(*condition.Line(S.Check)) = .{};
    if let .some(wanted) := &one.done {
        done = explain(memory, wanted, subject)!;
    }
    return .value(.{ id, state, held_by, after, behind, seconds_left, show, done });
};

pub const HintReasons.format := fn(
    reasons: *HintReasons($Id, $S),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    out.write(f"the hint `{reasons.id}` is {reasons.state}, held by {reasons.held_by}")!;
    if let .some(before) := reasons.after {
        out.write(f", comes after `{before}`")!;
    }
    if let .some(other) := reasons.behind {
        out.write(f", behind `{other}`")!;
    }
    if reasons.seconds_left > 0 {
        out.write(f", {reasons.seconds_left:.1} s of quiet left")!;
    }
    out.write("\nshow when\n")!;
    for line in reasons.show {
        out.write(f"{line}\n")!;
    }
    if reasons.done.count > 0 {
        out.write("done when\n")!;
        for line in reasons.done {
            out.write(f"{line}\n")!;
        }
    }
};
