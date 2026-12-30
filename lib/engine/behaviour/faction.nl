//! Who regards whom how: relations between a game's factions, and a player's standing with each.
//!
//! ```nya
//! const Faction := @serialized enum u8 { player = 0; village = 1; drones = 2; };
//! const FACTIONS := behaviour.Factions(Faction).{
//!     player = .player,
//!     hostile_to = -20,
//!     friendly_from = 20,
//!     relations = .{ .{ first = .drones, second = .player, value = -60 } },
//! }.checked()!;
//! let change := FACTIONS.standing_change(&mut reputation, .village, 15);
//! if change.is_crossed() { ... }
//! ```
scope faction;

const .{ arena, convert, error, io, live, log, math, text } := scope "std";
const .{ Restored, Restoring, Saved, table_save } := scope "engine/behaviour/restored";
const .{ Keyed, name_of } := scope "std/keyed";

/// In the order the numbers rise.
pub const Attitude := enum u8 {
    hostile;
    neutral;
    friendly;
};

/// Two factions and how each regards the other.
pub const Relation := struct(Faction: type) {
    first: Faction;
    second: Faction;
    value: s32;
};

pub const Factions := struct(Faction: type) {
    /// The one the player plays, whose relations a new game's standing starts from.
    player: Faction;
    standing_low: s32 = -100;
    standing_high: s32 = 100;
    /// At or below is hostile, at or above friendly.
    hostile_to: s32;
    friendly_from: s32;
    /// A pair that is not here stands at 0, and every faction is its own best friend.
    relations: Slice(*Relation(Faction));
    /// How every faction regards every other, which `checked` fills from `relations`, so a query is two loads.
    standings: Keyed(Faction, Keyed(Faction, s32)) = .{};
    /// Whether `checked` filled `standings`.
    is_indexed: b8 = false;
} requires Faction: Enumeration + Equatable and standing_low < hostile_to and hostile_to < 0 and 0 < friendly_from
    and friendly_from < standing_high;

pub const FactionsProblem := struct {
    relation: u32;
    kind: enum u8 { with_itself; named_twice; out_of_range; };
};

pub const FactionsProblem.format := fn(
    problem: *FactionsProblem,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    let message := switch problem.kind {
        case .with_itself: { "relates a faction to itself" };
        case .named_twice: { "relates two factions a second time" };
        case .out_of_range: { "is outside the range of a standing" };
    };
    out.write(f"relations[{problem.relation}] {message}")!;
};

/// `factions` itself once each pair is related once and within the range. Called on a constant, a failure is the
/// build's.
pub const Factions.checked := fn(factions: Factions($Faction)) -> Result(Factions(Faction), FactionsProblem) {
    for index in 0 .. factions.relations.count {
        let one := &factions.relations[index];
        let relation := convert.exact(u32, index);
        if one.first == one.second {
            return .error(.{ relation, kind = .with_itself });
        }
        if one.value < factions.standing_low or one.value > factions.standing_high {
            return .error(.{ relation, kind = .out_of_range });
        }
        for earlier in factions.relations[0 .. index] {
            if earlier.is_between(one.first, one.second) {
                return .error(.{ relation, kind = .named_twice });
            }
        }
    }
    let mut indexed := factions;
    for (first, row) in indexed.standings.walk() {
        for (second, value) in row.walk() {
            *value = factions.relation_scan(first, second);
        }
    }
    indexed.is_indexed = true;
    return .value(indexed);
};

const Relation.is_between := fn(relation: *Relation($Faction), first: Faction, second: Faction) -> b8 {
    return (relation.first == first and relation.second == second)
        or (relation.first == second and relation.second == first);
};

/// How two factions regard each other.
pub const Factions.relation := fn(factions: *Factions($Faction), first: Faction, second: Faction) -> s32 {
    if factions.is_indexed {
        return *factions.standings[first][second];
    }
    return factions.relation_scan(first, second);
};

/// `relation` by a search of the relations, for `checked` to fill `standings` with, and for a `Factions` it did not see.
const Factions.relation_scan := fn(factions: *Factions($Faction), first: Faction, second: Faction) -> s32 {
    if first == second {
        return factions.standing_high;
    }
    for one in factions.relations {
        if one.is_between(first, second) {
            return one.value;
        }
    }
    return 0;
};

pub const Factions.attitude := fn(factions: *Factions($Faction), value: s32) -> Attitude {
    if value <= factions.hostile_to {
        return .hostile;
    }
    return if value >= factions.friendly_from { .friendly } else { .neutral };
};

pub const Factions.attitude_between := fn(factions: *Factions($Faction), first: Faction, second: Faction) -> Attitude {
    return factions.attitude(factions.relation(first, second));
};

const HOSTILE: u64 = 0;
const NEUTRAL: u64 = 1;
const FRIENDLY: u64 = 2;
const CHANGES: u64 = 3;

/// One player's standing with every faction. Save `reputation.save()`, and `Factions.restore` takes it back.
pub const Reputation := struct(Faction: type) {
    standing: Keyed(Faction, s32) = .{};
    /// How many factions hold each `Attitude`, in its order, as `Factions` last counted them.
    attitude_counts: u32[3] = .{ 0, 0, 0 };
    /// How often a standing was changed.
    changes: u32 = 0;
};

pub const Reputation.save := fn(reputation: *Reputation($Faction)) -> Saved(Faction, s32) {
    return table_save(&reputation.standing);
};

pub const Reputation.KIND: live.Kind = .{
    name = "behaviour reputation",
    numbers = .{ .{ name = "hostile" }, .{ name = "neutral" }, .{ name = "friendly" }, .{ name = "changes" } },
};

pub const Reputation.show := fn(reputation: *Reputation($Faction), object: live.Object) {
    for number in 0 .. reputation.attitude_counts.count {
        context.live.set(object, number, reputation.attitude_counts[number]);
    }
    context.live.set(object, CHANGES, reputation.changes);
};

/// A new game's.
pub const Factions.reputation := fn(factions: *Factions($Faction)) -> Reputation(Faction) {
    let mut reputation: Reputation(Faction) = .{};
    for (faction, value) in reputation.standing.walk() {
        *value = factions.relation(faction, factions.player);
    }
    factions.attitudes_count(&mut reputation);
    return reputation;
};

const Factions.attitudes_count := fn(factions: *Factions($Faction), reputation: *mut Reputation(Faction)) {
    let mut counts: u32[3] = .{ 0, 0, 0 };
    for (_, value) in reputation.standing.walk() {
        let number := switch factions.attitude(*value) {
            case .hostile: { HOSTILE };
            case .neutral: { NEUTRAL };
            case .friendly: { FRIENDLY };
        };
        counts[number] += 1;
    }
    reputation.attitude_counts = counts;
};

/// A save's values over a new game's, held to the range, and what became of each faction.
pub const Factions.restore := fn(
    factions: *Factions($Faction),
    memory: *mut arena.Arena,
    saved: *Saved(Faction, s32),
) -> Result(struct { reputation: Reputation(Faction); restored: Restored; }, arena.OutOfMemory) {
    let mut reputation := factions.reputation();
    let mut restoring := Restoring.create(memory);
    restoring.table("standing", &mut reputation.standing, saved)!;
    for (faction, value) in reputation.standing.walk() {
        let held := math.clamp(*value, factions.standing_low ..= factions.standing_high);
        if held != *value {
            restoring.add_static(.{ kind = "standing", name = name_of(faction), became = .clamped })!;
            *value = held;
        }
    }
    factions.attitudes_count(&mut reputation);
    return .value(.{ reputation, restored = restoring.finish("reputation") });
};

pub const StandingChange := struct {
    before: s32;
    after: s32;
    attitude_before: Attitude;
    attitude_after: Attitude;
};

/// Whether an attitude changed with it, the moment a guard turns or a shop opens.
pub const StandingChange.is_crossed := fn(change: *StandingChange) -> b8 {
    return change.attitude_before != change.attitude_after;
};

/// Moves the player's standing by `delta`, held to the range.
pub const Factions.standing_change := fn(
    factions: *Factions($Faction),
    reputation: *mut Reputation(Faction),
    faction: Faction,
    delta: s32,
) -> StandingChange {
    let value := reputation.standing[faction];
    let before := *value;
    let after := math.clamp(math.add_saturate(before, delta), factions.standing_low ..= factions.standing_high);
    *value = after;
    let change: StandingChange = .{
        before,
        after,
        attitude_before = factions.attitude(before),
        attitude_after = factions.attitude(after),
    };
    reputation.changes = math.add_saturate(reputation.changes, 1);
    if change.is_crossed() {
        log.info("a faction's attitude changed", .{ faction, delta, change });
        factions.attitudes_count(reputation);
    }
    return change;
};
