//! What is worn: one item per slot of the program's own, taken from an inventory and given back to it, with changes to
//! the wearer's stats, bonuses for wearing a set, and conditions on who may wear it.
//!
//! ```nya
//! let mut worn: equipment.Worn(Slot, Item) = .{};
//! worn.equip(&GEAR, .dragon_helm, &mut bag, &CATALOG, &mut stats, fn[hero](check) hero.meets(check))!;
//! ```
scope equipment;

const .{ live, math, meta, types } := scope "std";
const condition := scope "engine/rules/condition";
const inventory := scope "engine/gameplay/inventory";
const keyed := scope "std/keyed";
const stat := scope "engine/rules/stat";

pub const Piece := struct(Slot: type, Set: type, Stat: type, Check: type) {
    slot: Slot;
    set: ?Set = .none;
    /// Asked when it is put on, not again while it is worn.
    needs: condition.Condition(Check) = .always;
    changes: Slice(*stat.Change(Stat)) = .{};
};

pub const Bonus := struct(Stat: type) {
    /// How many pieces of the set must be worn.
    count: u32;
    changes: Slice(*stat.Change(Stat));
};

/// Which items are worn and how, and what their sets give. A program without sets has `enum {}` for them.
@opaque
pub const Gear := struct(Item: type, Slot: type, Set: type, Stat: type, Check: type) {
    /// `.none` for an item that cannot be worn.
    pieces: keyed.Keyed(Item, ?Piece(Slot, Set, Stat, Check));
    /// By rising count; every one that is reached is on.
    bonuses: keyed.Keyed(Set, Slice(*Bonus(Stat)));
};

pub const Invalid := union {
    /// The conditions of the item, or a term in one, nest deeper than `condition.DEPTH_MAX`.
    too_deep: String;
    /// The item's changes hold an amount that is no number, or are more than a stat has room for.
    changes: String;
    /// The set's counts are zero, more than there are slots, or do not rise.
    bonus: String;
};

pub const Gear.create := fn(
    pieces: keyed.Keyed($Item, ?Piece($Slot, $Set, $Stat, $Check)),
    bonuses: keyed.Keyed(Set, Slice(*Bonus(Stat))) = .{},
) -> Result(Gear(Item, Slot, Set, Stat, Check), union { invalid: Invalid; }) {
    for (item, piece) in pieces {
        let .some(worn) := *piece else {
            continue;
        };
        if worn.needs.checked() is .error(_) {
            return .error(.invalid(.too_deep(keyed.name_of(item))));
        }
        if not are_sound(worn.changes) {
            return .error(.invalid(.changes(keyed.name_of(item))));
        }
    }
    for (set, steps) in bonuses {
        let mut before: u32 = 0;
        for step in *steps {
            if step.count <= before or step.count > meta.values(Slot).count or not are_sound(step.changes) {
                return .error(.invalid(.bonus(keyed.name_of(set))));
            }
            before = step.count;
        }
    }
    return .value(.{ pieces, bonuses });
};

const are_sound := fn(changes: Slice(*stat.Change($Stat))) -> b8 {
    for change in changes {
        if not math.is_finite(change.amount) {
            return false;
        }
    }
    return changes.count <= stat.MODIFIERS_MAX;
};

pub const Gear.piece := fn(
    gear: *Gear($Item, $Slot, $Set, $Stat, $Check),
    item: Item,
) -> ?*Piece(Slot, Set, Stat, Check) {
    return if let .some(piece) := &gear.pieces[item] { .some(piece) } else { .none };
};

pub const Worn := struct(Slot: type, Item: type) {
    slots: keyed.Keyed(Slot, ?Item) = .{};
};

/// The source of what worn things do to a stat. A program whose stats have other sources too marks a variant of its
/// union for it, `@implicit worn: equipment.Origin(Slot, Set);`.
pub const Origin := union(Slot: type, Set: type) {
    slot: Slot;
    set: Set;
};

/// Takes `item` out of the inventory and puts it on; what was in its slot goes back. Everything happens or nothing.
pub const Worn.equip := fn(
    worn: *mut Worn($Slot, $Item),
    gear: *Gear(Item, Slot, $Set, $Stat, $Check),
    item: Item,
    bag: *mut inventory.Inventory(Item, $slot_count),
    catalog: *inventory.Catalog(Item),
    stats: *mut stat.Stats(Stat, $Source),
    $answer: fn(check: *Check) -> b8,
) -> Result(
    void,
    union {
        not_wearable;
        too_few: struct { held: u64; };
        /// The wearer lacks what it needs; `Condition.explain` says what.
        needs;
        /// What it takes the place of does not fit into the inventory.
        no_room: inventory.NoRoom;
        too_many_modifiers;
    },
)
requires types.converts(Origin(Slot, Set), Source)
{
    let piece := gear.piece(item).or_error(.not_wearable)!;
    let before := worn.slots[piece.slot];
    if before == .some(item) {
        return;
    }
    let mut bag_after := *bag;
    bag_after.remove(item)!;
    if not piece.needs.holds(answer) {
        return .error(.needs);
    }
    if let .some(replaced) := before {
        bag_after.add(catalog, replaced)!;
    }
    let mut worn_after := *worn;
    worn_after.slots[piece.slot] = .some(item);
    worn_after.stats_apply(gear, stats)!;
    *worn = worn_after;
    *bag = bag_after;
};

/// Puts what is in `slot` back into the inventory and returns it. An inventory without room keeps it on.
pub const Worn.unequip := fn(
    worn: *mut Worn($Slot, $Item),
    gear: *Gear(Item, Slot, $Set, $Stat, $Check),
    slot: Slot,
    bag: *mut inventory.Inventory(Item, $slot_count),
    catalog: *inventory.Catalog(Item),
    stats: *mut stat.Stats(Stat, $Source),
) -> Result(Item, union { empty; no_room: inventory.NoRoom; too_many_modifiers; })
requires types.converts(Origin(Slot, Set), Source)
{
    let item := worn.slots[slot].or_error(.empty)!;
    let mut bag_after := *bag;
    bag_after.add(catalog, item)!;
    let mut worn_after := *worn;
    worn_after.slots[slot] = .none;
    worn_after.stats_apply(gear, stats)!;
    *worn = worn_after;
    *bag = bag_after;
    return .value(item);
};

/// How many pieces of `set` are worn.
pub const Worn.set_count := fn(
    worn: *Worn($Slot, $Item),
    gear: *Gear(Item, Slot, $Set, $Stat, $Check),
    set: Set,
) -> u32 {
    let mut count: u32 = 0;
    for (_, slot) in worn.slots {
        if let .some(item) := *slot and let .some(piece) := gear.piece(item) and piece.set == .some(set) {
            count += 1;
        }
    }
    return count;
};

/// Makes the stats hold exactly what is worn. `Stat.add` keeps an order of its own, so their values do not depend on
/// the order things were put on, to the bit, also beside what other sources add. `equip` and `unequip` call it; a
/// program does after it read what is worn from a save or changed the gear. A stat without room leaves all of them as
/// they were.
pub const Worn.stats_apply := fn(
    worn: *Worn($Slot, $Item),
    gear: *Gear(Item, Slot, $Set, $Stat, $Check),
    stats: *mut stat.Stats(Stat, $Source),
) -> Result(void, union { too_many_modifiers; })
requires types.converts(Origin(Slot, Set), Source)
{
    let mut after := *stats;
    // All off before the first goes on, so what is about to end takes no room from what comes.
    for (_, changed) in &mut after {
        for slot in meta.values(Slot) {
            _ = changed.remove(Origin(Slot, Set).slot(*slot));
        }
        for set in meta.values(Set) {
            _ = changed.remove(Origin(Slot, Set).set(*set));
        }
    }
    for slot in meta.values(Slot) {
        let source: Source = Origin(Slot, Set).slot(*slot);
        if let .some(item) := worn.slots[*slot] and let .some(piece) := gear.piece(item) {
            changes_add(&mut after, source, piece.changes)!;
        }
    }
    for set in meta.values(Set) {
        let source: Source = Origin(Slot, Set).set(*set);
        let count := worn.set_count(gear, *set);
        for bonus in gear.bonuses[*set] {
            if bonus.count <= count {
                changes_add(&mut after, source, bonus.changes)!;
            }
        }
    }
    *stats = after;
};

const changes_add := fn(
    stats: *mut stat.Stats($Stat, $Source),
    source: Source,
    changes: Slice(*stat.Change(Stat)),
) -> Result(void, union { too_many_modifiers; }) {
    for change in changes {
        if stats[change.stat].add(.{ source, operation = change.operation, amount = change.amount }) is .error(_) {
            return .error(.too_many_modifiers);
        }
    }
};

/// Whether everything worn is in a slot it goes in. A program asks it of one read from a save, before `stats_apply`: it
/// takes the gear, so `save_slot` cannot ask it as it asks a `verify`.
pub const Worn.verify_with := fn(
    worn: *Worn($Slot, $Item),
    gear: *Gear(Item, Slot, $Set, $Stat, $Check),
) -> Result(void, union { corrupt: Slot; }) {
    for (slot, worn_there) in worn.slots {
        if let .some(item) := *worn_there {
            let .some(piece) := gear.piece(item) else {
                return .error(.corrupt(slot));
            };
            if piece.slot != slot {
                return .error(.corrupt(slot));
            }
        }
    }
};

const SLOTS_WORN: u64 = 0;
/// What `context.live` shows of it, see `show`.
pub const Worn.KIND: live.Kind = .{ name = "worn", numbers = .{ .{ name = "slots worn", bound = .overwrites } } };

/// Writes the count into `object` for `context.live`. Whoever holds the equipment opens the object with `Worn.KIND` and
/// keeps it beside the equipment, never inside it, calls this on its own thread after the last change of a frame and
/// after a load, and closes the object where the equipment ends. One is for a creature somebody watches, not for every
/// one of a crowd.
pub const Worn.show := fn(worn: *Worn($Slot, $Item), object: live.Object) {
    let mut count: u64 = 0;
    for (_, slot) in worn.slots {
        if *slot is .some(_) {
            count += 1;
        }
    }
    context.live.capacity_set(object, SLOTS_WORN, meta.values(Slot).count);
    context.live.set(object, SLOTS_WORN, count);
};
