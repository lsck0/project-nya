//! Achievements: unlocked by a condition, a count, or both, kept here, and passed on to a store that may refuse or be
//! away.
scope achievement;

const .{ arena, convert, error, io, list, live, log, math, meta, text, time } := scope "std";
const condition := scope "engine/rules/condition";
const .{ Restored, Restoring, Saved, table_save } := scope "engine/behaviour/restored";
const .{ Keyed, name_of } := scope "std/keyed";
const .{ holds } := scope "engine/rules/subject";
const .{ Counting } := scope "engine/story/tale";

/// What one counts and how far.
pub const Goal := struct(T: type) {
    of: T.Count;
    target: u32;
} requires target > 0;

pub const Achievement := struct(Id: type, T: type) {
    id: Id;
    /// Keys of the game's texts.
    name: String;
    description: String;
    /// Without it reaching the goal unlocks.
    unlock: ?condition.Condition(T.Check) = .none;
    /// Shown as progress. With `unlock` it only shows.
    goal: ?Goal(T) = .none;
    /// Whether players see it only once they have it.
    is_hidden: b8 = false;
    icon: String = "";
} requires (unlock is .some(_) or goal is .some(_));

pub const Achievements := struct(Id: type, T: type) {
    all: Slice(*Achievement(Id, T));
} requires Id: Enumeration + Equatable and T: Counting;

pub const AchievementsProblem := union(Id: type) {
    missing: Id;
    twice: Id;
    /// Its condition nests deeper than `condition.DEPTH_MAX`.
    too_deep: Id;
};

pub const AchievementsProblem.format := fn(
    problem: *AchievementsProblem($Id),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *problem {
        case .missing(id): { out.write(f"there is no achievement `{id}`")!; };
        case .twice(id): { out.write(f"there are two achievements `{id}`")!; };
        case .too_deep(id): {
            out.write(f"the condition of the achievement `{id}` nests more than {condition.DEPTH_MAX} deep")!;
        };
    }
};

/// `achievements` itself once each is in it once and its condition can be asked. Called on a constant, a failure is the
/// build's.
pub const Achievements.checked := fn(
    achievements: Achievements($Id, $T),
) -> Result(Achievements(Id, T), AchievementsProblem(Id)) {
    for wanted in meta.values(Id) {
        let mut found: u32 = 0;
        for one in achievements.all {
            found += if one.id == *wanted { 1 } else { 0 };
        }
        if found != 1 {
            return .error(if found == 0 { .missing(*wanted) } else { .twice(*wanted) });
        }
    }
    for one in achievements.all {
        if let .some(unlock) := one.unlock and unlock.checked() is .error(_) {
            return .error(.too_deep(one.id));
        }
    }
    return .value(achievements);
};

pub const Earned := struct {
    /// The most counted so far, held to the goal's target.
    progress: u32 = 0;
    unlocked: ?time.Instant = .none;
};

/// What one player has, a new one nothing: `.{}`. Save it with `record.save()`, and what an older or newer game
/// wrote stays readable.
pub const Record := struct(Id: type) {
    all: Keyed(Id, Earned) = .{};
} requires Id: Enumeration;

pub const Record.(_[_]) := fn(record: *Record($Id), id: Id) -> *Earned {
    return record.all[id];
};

pub const Record.(_[_]) := fn(record: *mut Record($Id), id: Id) -> *mut Earned {
    return record.all[id];
};

pub const Record.save := fn(record: *Record($Id)) -> Saved(Id, Earned) {
    return table_save(&record.all);
};

const UNLOCKED: u64 = 0;
const UNDER_WAY: u64 = 1;
const UNTOUCHED: u64 = 2;

pub const Record.KIND: live.Kind = .{
    name = "story achievements",
    numbers = .{ .{ name = "unlocked" }, .{ name = "under way" }, .{ name = "untouched" } },
};

pub const Record.show := fn(record: *Record($Id), object: live.Object) {
    let mut counts: u64[3] = .{ 0, 0, 0 };
    for (_, earned) in record.all.walk() {
        let number := if earned.unlocked is .some(_) {
            UNLOCKED
        } else if earned.progress > 0 {
            UNDER_WAY
        } else {
            UNTOUCHED
        };
        counts[number] += 1;
    }
    for number in 0 .. counts.count {
        context.live.set(object, number, counts[number]);
    }
};

/// Where a platform keeps them too, `id` the name of the enum's value.
pub const Store := struct {
    unlock: fn(id: String) -> Result(void, error.Error);
    progress: fn(id: String, progress: u32, target: u32) -> Result(void, error.Error);
};

/// Judges what is not unlocked yet and returns what is new. The record comes first: a store that refuses is logged, and
/// `store_sync` tells it again. `now` is what an unlock is dated with. The record keeps it, so a game that plays its
/// ticks again hands in the time it recorded with the tick's input.
pub const Achievements.tick := fn(
    achievements: *Achievements($Id, $T),
    record: *mut Record(Id),
    tale: *T,
    now: time.Instant,
    store: ?*Store,
) -> list.Fixed(Id, meta.values(Id).count) {
    @trace("story.achievement.tick") {
        let mut unlocked: list.Fixed(Id, meta.values(Id).count) = .{};
        for one in achievements.all {
            let earned := record[one.id];
            if earned.unlocked is .some(_) {
                continue;
            }
            let mut is_reached := false;
            let before := earned.progress;
            if let .some(goal) := one.goal {
                let counted := convert.exact(u32, math.min(tale.count(&goal.of), goal.target));
                // A reload may have lowered the target below what is here already.
                earned.progress = math.min(math.max(earned.progress, counted), goal.target);
                is_reached = earned.progress == goal.target;
            }
            if let .some(unlock) := one.unlock {
                is_reached = holds(&unlock, tale);
            }
            if is_reached {
                earned.unlocked = .some(now);
                let pushed := unlocked.push(one.id);
                assert pushed is .value(_);
                log.info("an achievement is unlocked", .{ achievement = one.id });
            }
            if is_reached or earned.progress > before {
                _ = store_tell(store, one, earned);
            }
        }
        return unlocked;
    }
};

/// Tells the store all of it again, after it was away. On through every one, then the first refusal.
pub const Achievements.store_sync := fn(
    achievements: *Achievements($Id, $T),
    record: *Record(Id),
    store: *Store,
) -> Result(void, error.Error) {
    let mut first: Result(void, error.Error) = .value(.{});
    for one in achievements.all {
        let earned := record[one.id];
        if earned.unlocked is .none and earned.progress == 0 {
            continue;
        }
        let told := store_tell(.some(store), one, earned);
        if first is .value(_) {
            first = told;
        }
    }
    return first;
};

const store_tell := fn(store: ?*Store, one: *Achievement($Id, $T), earned: *Earned) -> Result(void, error.Error) {
    let .some(there) := store else {
        return .value(.{});
    };
    let id := name_of(one.id);
    let told := if earned.unlocked is .some(_) {
        there.unlock(id)
    } else if let .some(goal) := one.goal and earned.progress < goal.target {
        // Not at the target, which a store takes for the unlock and refuses.
        there.progress(id, earned.progress, goal.target)
    } else {
        .value(.{})
    };
    if let .error(refusal) := told {
        log.warn("the store did not take an achievement, which stands here", .{ achievement = id, refusal });
    }
    return told;
};

/// Whether players see it in a list.
pub const Achievement.is_shown := fn(achievement: *Achievement($Id, $T), record: *Record(Id)) -> b8 {
    return not achievement.is_hidden or record[achievement.id].unlocked is .some(_);
};

/// A save's record, and what became of each achievement in it.
pub const Achievements.restore := fn(
    achievements: *Achievements($Id, $T),
    memory: *mut arena.Arena,
    saved: *Saved(Id, Earned),
) -> Result(struct { record: Record(Id); restored: Restored; }, arena.OutOfMemory) {
    let mut record: Record(Id) = .{};
    let mut restoring := Restoring.create(memory);
    restoring.table("achievement", &mut record.all, saved)!;
    for one in achievements.all {
        let earned := record[one.id];
        let target := if let .some(goal) := one.goal { goal.target } else { 0 };
        if earned.progress > target {
            restoring.add(.{ kind = "progress", name = name_of(one.id), became = .clamped })!;
            // At the target the next tick would unlock it for good, though maybe nothing but a damaged save says so. If
            // the count is there, that tick unlocks it all the same.
            earned.progress = if earned.unlocked is .none and target > 0 { target - 1 } else { target };
        }
    }
    return .value(.{ record, restored = restoring.finish("achievements") });
};

/// Two devices' records as one: the further progress, and the earlier of two unlocks.
pub const merge := fn(ours: *mut Record($Id), theirs: *Record(Id)) {
    for (id, their) in theirs.all.walk() {
        let our := ours[id];
        our.progress = math.max(our.progress, their.progress);
        if let .some(when) := their.unlocked {
            our.unlocked = if let .some(before) := our.unlocked and before < when {
                .some(before)
            } else {
                .some(when)
            };
        }
    }
};
