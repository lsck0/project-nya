//! Statuses: poison that hits every second, a rage that raises a stat, a stun that leaves an immunity behind. The
//! program's statuses, stats, attributes and tags are its own enums, and a definition is data, so a table of them is an
//! `.nc` file or a constant.
//!
//! ```nya
//! let poison: status.Definition(Status, Stat, Attribute, Tag) = .{
//!     duration_s = 6.0,
//!     stacking = .stack(5),
//!     pulse = .some(.{ attribute = .health, amount = -2.0, period_s = 1.0 }),
//!     blocked_by = .of(.{ .undead }),
//! };
//! ```
scope status;

const .{ convert, io, list, live, log, math, text, types } := scope "std";
const error := scope "std/error";
const keyed := scope "std/keyed";
const stat := scope "engine/rules/stat";
const tagging := scope "engine/rules/tag";

pub const ACTIVE_MAX: u64 = 8;
/// How many statuses that ended still grant something.
pub const AFTER_MAX: u64 = 8;
pub const DURATION_MAX_S: f32 = 3600.0;
pub const STACKS_MAX: u32 = 99;

/// What a second one does to the first. Each starts the time again.
pub const Stacking := union(Status: type) {
    refresh;
    /// One more, up to so many. Its amounts count for each.
    stack: u32;
    /// Of all in its group only the strongest is on, the one that is on winning a tie.
    strongest: struct {
        strength: f32;
        /// The status the group goes by, its own when left out.
        group: ?Status = .none;
    };
};

pub const Definition := struct(Status: type, Stat: type, Attribute: type, Tag: type) {
    duration_s: f32 = 1.0;
    stacking: Stacking(Status) = .refresh;
    /// What it does again and again, the first time after one period.
    pulse: ?struct { attribute: Attribute; amount: f32; period_s: f32; } = .none;
    /// What it does to a stat while it is on.
    change: ?stat.Change(Stat) = .none;
    /// Tags that keep it off, and end it when they come.
    blocked_by: tagging.Set(Tag) = .{};
    /// Tags its target has while it is on.
    grants: tagging.Set(Tag) = .{};
    /// Tags its target has for a while after it ended, however it ended.
    after: ?struct { grants: tagging.Set(Tag); duration_s: f32; } = .none;
};

pub const Problem := union {
    /// Not above 0, or above `DURATION_MAX_S`.
    duration;
    /// Stacks to none or to more than `STACKS_MAX`.
    stacks;
    /// Negative, infinite or a NaN.
    strength;
    /// A period that is not above 0 or is above `DURATION_MAX_S`, or an amount that is no number, also with every stack
    /// on.
    pulse;
    /// An amount that is no number, also with every stack on.
    change;
    /// Neither a pulse, a stat nor a tag, so it does nothing.
    does_nothing;
    /// Grants a tag that blocks it, so it would end at once.
    blocks_itself;
    /// Grants nothing, or for no time or more than `DURATION_MAX_S`.
    after;
};

pub const Definition.check := fn(
    definition: *Definition($Status, $Stat, $Attribute, $Tag),
) -> Result(void, union { invalid: Problem; }) {
    if not (definition.duration_s > 0.0 and definition.duration_s <= DURATION_MAX_S) {
        return .error(.invalid(.duration));
    }
    switch definition.stacking {
        case .refresh: {};
        case .stack(count): {
            if count == 0 or count > STACKS_MAX {
                return .error(.invalid(.stacks));
            }
        };
        case .strongest(rank): {
            if not (rank.strength >= 0.0 and math.is_finite(rank.strength)) {
                return .error(.invalid(.strength));
            }
        };
    }
    if let .some(pulse) := definition.pulse {
        let most := pulse.amount * convert.round_nearest(f32, stacks_max_of(definition));
        if not (pulse.period_s > 0.0 and pulse.period_s <= DURATION_MAX_S and math.is_finite(most)) {
            return .error(.invalid(.pulse));
        }
    }
    if let .some(change) := definition.change {
        // With all its stacks too, so that room is the one thing a stat can lack for it later.
        let most := stat.stacked(change.operation, change.amount, stacks_max_of(definition));
        if not (math.is_finite(change.amount) and math.is_finite(most)) {
            return .error(.invalid(.change));
        }
    }
    if definition.pulse is .none and definition.change is .none and definition.grants.is_empty() {
        return .error(.invalid(.does_nothing));
    }
    if definition.grants.has_any(definition.blocked_by) {
        return .error(.invalid(.blocks_itself));
    }
    if let .some(after) := definition.after {
        if after.grants.is_empty() or not (after.duration_s > 0.0 and after.duration_s <= DURATION_MAX_S) {
            return .error(.invalid(.after));
        }
    }
};

/// Every status a program has, checked: `const STATUSES := status.Definitions(...).create(TABLE)!;`.
@opaque
pub const Definitions := struct(Status: type, Stat: type, Attribute: type, Tag: type) {
    table: keyed.Keyed(Status, Definition(Status, Stat, Attribute, Tag));
};

pub const Definitions.create := fn(
    table: keyed.Keyed($Status, Definition(Status, $Stat, $Attribute, $Tag)),
) -> Result(
    Definitions(Status, Stat, Attribute, Tag),
    union { invalid: struct { status: String; problem: Problem; }; },
) {
    for (name, definition) in table {
        if let .error(.invalid(problem)) := definition.check() {
            return .error(.invalid(.{ status = keyed.name_of(name), problem }));
        }
    }
    return .value(.{ table });
};

pub const Definitions.get := fn(
    definitions: *Definitions($Status, $Stat, $Attribute, $Tag),
    status: Status,
) -> *Definition(Status, Stat, Attribute, Tag) {
    return &definitions.table[status];
};

pub const Active := struct(Status: type, Giver: type) {
    status: Status;
    /// Who put it on last.
    giver: Giver;
    remaining_s: f32;
    stacks: u32 = 1;
    /// Since the last pulse.
    elapsed_s: f32 = 0.0;
};

pub const After := struct(Status: type) {
    status: Status;
    remaining_s: f32;
};

/// The statuses on one target. `Giver` is who puts them on, a handle to an entity.
pub const Statuses := struct(Status: type, Giver: type, Tag: type) {
    /// In the order they came.
    active: list.Fixed(Active(Status, Giver), ACTIVE_MAX) = .{};
    after: list.Fixed(After(Status), AFTER_MAX) = .{};
    /// The tags these put on the target, so that a tag it has of its own is never taken from it.
    granted: tagging.Set(Tag) = .{};
};

/// The source of a status's modifier on a stat. A program whose stats have other sources too marks a variant of its
/// union for it, `@implicit status: status.Origin(Status);`.
pub const Origin := struct(Status: type) {
    status: Status;
};

/// What the statuses act on.
pub const Target := struct(Stat: type, Source: type, Tag: type) {
    stats: *mut stat.Stats(Stat, Source);
    tags: *mut tagging.Set(Tag);
};

pub const Outcome := union(Status: type) {
    added;
    refreshed;
    stacked: u32;
    /// Stronger than this one, which it took the place of.
    replaced: Status;
    /// This one is as strong or stronger and stays.
    kept: Status;
    /// The target has one of the tags that block it.
    immune;
};

/// Puts `status` on, or says why not. A stat without room for its modifier leaves everything as it was.
pub const Statuses.apply := fn(
    statuses: *mut Statuses($Status, $Giver, $Tag),
    definitions: *Definitions(Status, $Stat, $Attribute, Tag),
    status: Status,
    giver: Giver,
    target: Target(Stat, $Source, Tag),
) -> Result(Outcome(Status), union { too_many_statuses; too_many_modifiers; })
requires types.converts(Origin(Status), Source)
{
    let definition := definitions.get(status);
    if target.tags.has_any(definition.blocked_by) {
        return .value(.immune);
    }
    let statuses_before := *statuses;
    let stats_before := statuses.stats_save(definitions, status, target);
    let (position, outcome) := statuses.place(definitions, status, giver, target)!;
    if outcome is .kept(_) {
        return .value(outcome);
    }
    if change_sync(&statuses.active[position], definition, target) is .error(_) {
        *statuses = statuses_before;
        stats_restore(&stats_before, target);
        return .error(.too_many_modifiers);
    }
    statuses.tags_sync(definitions, target.tags);
    return .value(outcome);
};

/// Where the status stands now and what became of it.
const Statuses.place := fn(
    statuses: *mut Statuses($Status, $Giver, $Tag),
    definitions: *Definitions(Status, $Stat, $Attribute, Tag),
    status: Status,
    giver: Giver,
    target: Target(Stat, $Source, Tag),
) -> Result((u64, Outcome(Status)), union { too_many_statuses; }) {
    let definition := definitions.get(status);
    let fresh: Active(Status, Giver) = .{ status, giver, remaining_s = definition.duration_s };
    let mut met: ?u64 = .none;
    for position in 0 .. statuses.active.count {
        let other := statuses.active[position].status;
        if met is .none and (other == status or is_same_group(definitions, other, status)) {
            met = .some(position);
        }
    }
    let .some(position) := met else {
        if statuses.active.push(fresh) is .error(_) {
            return .error(.too_many_statuses);
        }
        return .value((statuses.active.count - 1, .added));
    };

    let active := &mut statuses.active[position];
    let on := active.status;
    if on != status {
        // A tie keeps the one that is on, so two equal givers do not swap it back and forth.
        if strength_of(definition) <= strength_of(definitions.get(on)) {
            return .value((position, .kept(on)));
        }
        change_remove(on, target);
        *active = fresh;
        statuses.after_begin(on, definitions.get(on));
        return .value((position, .replaced(on)));
    }
    // The time since the last pulse runs on, so a poison put on again and again still hits.
    let stacks_max := stacks_max_of(definition);
    let is_stacked := active.stacks < stacks_max;
    active.stacks = if is_stacked { active.stacks + 1 } else { stacks_max };
    active.remaining_s = definition.duration_s;
    active.giver = giver;
    return .value((position, if is_stacked { .stacked(active.stacks) } else { .refreshed }));
};

const stacks_max_of := fn(definition: *Definition($Status, $Stat, $Attribute, $Tag)) -> u32 {
    return if let .stack(count) := definition.stacking { count } else { 1 };
};

const strength_of := fn(definition: *Definition($Status, $Stat, $Attribute, $Tag)) -> f32 {
    return if let .strongest(rank) := definition.stacking { rank.strength } else { 0.0 };
};

const is_same_group := fn(
    definitions: *Definitions($Status, $Stat, $Attribute, $Tag),
    left: Status,
    right: Status,
) -> b8 {
    let .strongest(left_rank) := definitions.get(left).stacking else {
        return false;
    };
    let .strongest(right_rank) := definitions.get(right).stacking else {
        return false;
    };
    return left_rank.group.or(left) == right_rank.group.or(right);
};

/// A stat as it stood before `apply`, to put back when the status does not fit.
const Saved := struct(Stat: type, Source: type) {
    name: Stat;
    before: stat.Stat(Source);
};

/// The stats `apply` can change: the one `status` acts on and the one of the status it would push out of its group.
const Statuses.stats_save := fn(
    statuses: *Statuses($Status, $Giver, $Tag),
    definitions: *Definitions(Status, $Stat, $Attribute, Tag),
    status: Status,
    target: Target(Stat, $Source, Tag),
) -> list.Fixed(Saved(Stat, Source), 2) {
    let mut saved: list.Fixed(Saved(Stat, Source), 2) = .{};
    stat_save(&mut saved, definitions.get(status), target);
    for active in statuses.active {
        if active.status != status and is_same_group(definitions, active.status, status) {
            stat_save(&mut saved, definitions.get(active.status), target);
        }
    }
    return saved;
};

const stat_save := fn(
    saved: *mut list.Fixed(Saved($Stat, $Source), 2),
    definition: *Definition($Status, Stat, $Attribute, $Tag),
    target: Target(Stat, Source, Tag),
) {
    let .some(change) := definition.change else {
        return;
    };
    for position in 0 .. saved.count {
        if saved[position].name == change.stat {
            return;
        }
    }
    _ = saved.push(.{ name = change.stat, before = *target.stats[change.stat] });
};

const stats_restore := fn(saved: *list.Fixed(Saved($Stat, $Source), 2), target: Target(Stat, Source, $Tag)) {
    for position in 0 .. saved.count {
        *target.stats[saved[position].name] = saved[position].before;
    }
};

/// Makes the stat this status acts on hold what it does of it, that stat and no other, so a tick costs one stat's
/// modifiers and not every stat's. A stat built anew after a load gets its modifier here at the next tick.
const change_keep := fn(
    active: *Active($Status, $Giver),
    definition: *Definition(Status, $Stat, $Attribute, $Tag),
    target: Target(Stat, $Source, Tag),
) -> Result(void, union { full; amount_not_finite; time_not_positive; }) {
    let .some(change) := definition.change else {
        return .value;
    };
    let source: Source = Origin(Status).{ status = active.status };
    _ = target.stats[change.stat].keep(
        source,
        change.operation,
        stat.stacked(change.operation, change.amount, active.stacks),
    )!;
};

/// Makes every stat hold what this status does and nothing else of it, so a definition edited under a running game is
/// put right too: its modifier on the stat it acts on is kept, its modifier on every other stat is taken off.
const change_sync := fn(
    active: *Active($Status, $Giver),
    definition: *Definition(Status, $Stat, $Attribute, $Tag),
    target: Target(Stat, $Source, Tag),
) -> Result(void, union { full; amount_not_finite; time_not_positive; }) {
    let source: Source = Origin(Status).{ status = active.status };
    for (name, changed) in &mut *target.stats {
        if let .some(change) := definition.change and change.stat == name {
            _ = changed.keep(source, change.operation, stat.stacked(change.operation, change.amount, active.stacks))!;
        } else {
            _ = changed.remove(source);
        }
    }
};

/// Puts every stat right against the definitions anew. `tick` keeps only the stat each status acts on, so call this
/// after a definition was edited under a running game, and after statuses were loaded into stats built anew.
pub const Statuses.resync := fn(
    statuses: *mut Statuses($Status, $Giver, $Tag),
    definitions: *Definitions(Status, $Stat, $Attribute, Tag),
    target: Target(Stat, $Source, Tag),
) -> Result(void, union { too_many_modifiers; })
requires types.converts(Origin(Status), Source)
{
    for position in 0 .. statuses.active.count {
        let active := &statuses.active[position];
        if change_sync(active, definitions.get(active.status), target) is .error(_) {
            return .error(.too_many_modifiers);
        }
    }
};

const change_remove := fn(status: $Status, target: Target($Stat, $Source, $Tag)) {
    let source: Source = Origin(Status).{ status };
    for (_, changed) in &mut *target.stats {
        _ = changed.remove(source);
    }
};

/// Begins what a status leaves behind. With every place taken it pushes out the one nearest its end, since a fresh
/// immunity matters more.
const Statuses.after_begin := fn(
    statuses: *mut Statuses($Status, $Giver, $Tag),
    status: Status,
    definition: *Definition(Status, $Stat, $Attribute, Tag),
) {
    let .some(left) := definition.after else {
        return;
    };
    let begun: After(Status) = .{ status, remaining_s = left.duration_s };
    let mut nearest: u64 = 0;
    for position in 0 .. statuses.after.count {
        let after := &statuses.after[position];
        if after.status == status {
            statuses.after[position] = begun;
            return;
        }
        if after.remaining_s < statuses.after[nearest].remaining_s {
            nearest = position;
        }
    }
    if statuses.after.push(begun) is .error(_) {
        statuses.after[nearest] = begun;
    }
};

/// Sets the target's tags from the definitions anew. Only tags these statuses put there move.
const Statuses.tags_sync := fn(
    statuses: *mut Statuses($Status, $Giver, $Tag),
    definitions: *Definitions(Status, $Stat, $Attribute, Tag),
    tags: *mut tagging.Set(Tag),
) {
    let mut wanted: tagging.Set(Tag) = .{};
    for active in statuses.active {
        wanted = wanted | definitions.get(active.status).grants;
    }
    for after in statuses.after {
        if let .some(left) := definitions.get(after.status).after {
            wanted = wanted | left.grants;
        }
    }
    let dropped := statuses.granted.without(wanted);
    let added := wanted.without(statuses.granted).without(*tags);
    *tags = tags.without(dropped) | added;
    statuses.granted = statuses.granted.without(dropped) | added;
};

/// What a status did to an attribute in one step. The program applies it, as damage or as healing.
pub const Pulse := struct(Status: type, Attribute: type, Giver: type) {
    status: Status;
    giver: Giver;
    attribute: Attribute;
    /// Of one hit, every stack counted.
    amount: f32;
    stacks: u32;
    hits: u32;
};

pub const End := enum {
    expired;
    /// The target got a tag that blocks it.
    blocked;
    /// A stat had no room for its modifier.
    refused;
};

pub const Ticked := struct(Status: type, Attribute: type, Giver: type) {
    pulses: list.Fixed(Pulse(Status, Attribute, Giver), ACTIVE_MAX) = .{};
    ended: list.Fixed((Status, End), ACTIVE_MAX) = .{};
};

/// Runs every status on by one step. A long step counts exactly the hits many short ones would, and none past a
/// status's end.
pub const Statuses.tick := fn(
    statuses: *mut Statuses($Status, $Giver, $Tag),
    definitions: *Definitions(Status, $Stat, $Attribute, Tag),
    target: Target(Stat, $Source, Tag),
    delta_s: f32,
) -> Ticked(Status, Attribute, Giver)
requires types.converts(Origin(Status), Source) and delta_s >= 0.0
{
    let mut ticked: Ticked(Status, Attribute, Giver) = .{};
    // Before the statuses, so that what one leaves behind in this step lasts its whole time.
    for after in &mut statuses.after {
        after.remaining_s -= delta_s;
    }
    statuses.after.retain(fn(after) after.remaining_s > stat.EXPIRY_EPSILON_S);

    let mut position: u64 = 0;
    while position < statuses.active.count limit iterations ACTIVE_MAX + 1 {
        let active := &mut statuses.active[position];
        let definition := definitions.get(active.status);
        let end := active.step(definition, target, delta_s, &mut ticked.pulses);
        let .some(reason) := end else {
            position += 1;
            continue;
        };
        let status := active.status;
        if reason == .refused {
            log.warn("a status ends, its stat has no room", .{ status = keyed.name_of(status) });
        }
        change_remove(status, target);
        _ = statuses.active.remove(position);
        statuses.after_begin(status, definition);
        _ = ticked.ended.push((status, reason));
    }
    statuses.tags_sync(definitions, target.tags);
    return ticked;
};

const Active.step := fn(
    active: *mut Active($Status, $Giver),
    definition: *Definition(Status, $Stat, $Attribute, $Tag),
    target: Target(Stat, $Source, Tag),
    delta_s: f32,
    pulses: *mut list.Fixed(Pulse(Status, Attribute, Giver), ACTIVE_MAX),
) -> ?End {
    if target.tags.has_any(definition.blocked_by) {
        return .some(.blocked);
    }
    if let .some(pulse) := definition.pulse {
        active.elapsed_s += math.min(delta_s, active.remaining_s);
        let periods := math.floor((active.elapsed_s + stat.EXPIRY_EPSILON_S) / pulse.period_s);
        if periods >= 1.0 {
            active.elapsed_s = math.max(0.0, active.elapsed_s - periods * pulse.period_s);
            _ = pulses.push(
                .{
                    status = active.status,
                    giver = active.giver,
                    attribute = pulse.attribute,
                    amount = pulse.amount * convert.round_nearest(f32, active.stacks),
                    stacks = active.stacks,
                    hits = convert.saturate(u32, periods),
                },
            );
        }
    }
    active.remaining_s -= delta_s;
    if active.remaining_s <= stat.EXPIRY_EPSILON_S {
        return .some(.expired);
    }
    active.stacks = math.min(active.stacks, stacks_max_of(definition));
    return if change_keep(active, definition, target) is .error(_) { .some(.refused) } else { .none };
};

pub const Statuses.find := fn(statuses: *Statuses($Status, $Giver, $Tag), status: Status) -> ?*Active(Status, Giver) {
    for active in statuses.active {
        if active.status == status {
            return .some(active);
        }
    }
    return .none;
};

/// Takes everything off at once, what was left behind too: a death, a new life.
pub const Statuses.clear := fn(statuses: *mut Statuses($Status, $Giver, $Tag), target: Target($Stat, $Source, Tag))
requires types.converts(Origin(Status), Source)
{
    for active in statuses.active {
        change_remove(active.status, target);
    }
    *target.tags = target.tags.without(statuses.granted);
    *statuses = .{};
};

/// Whether a set read from a save is one `apply` could have made.
pub const Statuses.verify := fn(statuses: *Statuses($Status, $Giver, $Tag)) -> Result(void, union { corrupt; }) {
    for position in 0 .. statuses.active.count {
        let active := &statuses.active[position];
        for earlier in 0 .. position {
            if statuses.active[earlier].status == active.status {
                return .error(.corrupt);
            }
        }
        let is_timed := active.remaining_s > 0.0 and active.remaining_s <= DURATION_MAX_S;
        let is_stacked := active.stacks >= 1 and active.stacks <= STACKS_MAX;
        if not (is_timed and is_stacked and active.elapsed_s >= 0.0 and active.elapsed_s <= DURATION_MAX_S) {
            return .error(.corrupt);
        }
    }
    for position in 0 .. statuses.after.count {
        let after := &statuses.after[position];
        for earlier in 0 .. position {
            if statuses.after[earlier].status == after.status {
                return .error(.corrupt);
            }
        }
        if not (after.remaining_s > 0.0 and after.remaining_s <= DURATION_MAX_S) {
            return .error(.corrupt);
        }
    }
};

/// `poison x3 4.5s, rage 1.0s`
pub const Statuses.format := fn(
    statuses: *Statuses($Status, $Giver, $Tag),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    let mut separator := "";
    for active in statuses.active {
        out.write(f"{separator}{keyed.name_of(active.status)}")!;
        separator = ", ";
        if active.stacks > 1 {
            out.write(f" x{active.stacks}")!;
        }
        out.write(f" {active.remaining_s:.1}s")!;
    }
};

const ACTIVE: u64 = 0;
const LEFT_BEHIND: u64 = 1;
const NEXT_END: u64 = 2;
/// What `context.live` shows of it, see `show`.
pub const Statuses.KIND: live.Kind = .{
    name = "statuses",
    numbers = .{
        .{ name = "active", bound = .refuses },
        .{ name = "left behind", bound = .overwrites },
        .{ name = "next end in milliseconds" },
    },
};

/// Writes the counts into `object` for `context.live`. Whoever holds the statuses opens the object with `Statuses.KIND`
/// and keeps it beside the statuses, never inside them, calls this on its own thread after the last change of a frame
/// and after a load, and closes the object where the statuses end. One is for a creature somebody watches, not for
/// every one of a crowd.
pub const Statuses.show := fn(statuses: *Statuses($Status, $Giver, $Tag), object: live.Object) {
    let mut next_s: f32 = 0.0;
    for active in statuses.active {
        if next_s == 0.0 or active.remaining_s < next_s {
            next_s = active.remaining_s;
        }
    }
    context.live.capacity_set(object, ACTIVE, ACTIVE_MAX);
    context.live.set(object, ACTIVE, statuses.active.count);
    context.live.capacity_set(object, LEFT_BEHIND, AFTER_MAX);
    context.live.set(object, LEFT_BEHIND, statuses.after.count);
    context.live.set(object, NEXT_END, convert.saturate(u64, next_s * 1000.0));
};
