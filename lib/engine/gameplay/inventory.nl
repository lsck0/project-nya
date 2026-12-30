//! What someone carries: slots of stacks over the program's own items, with a limit on the weight. Every change is made
//! whole or not at all.
//!
//! ```nya
//! let mut bag: inventory.Inventory(Item, 24) = .{ weight_max_kg = 40.0 };
//! bag.add(&CATALOG, .potion, 3)!;
//! ```
//!
//! A save has it as a list of its stacks, each with its slot, so an item or a slot that a later version has not costs
//! no other one. `refit` follows once it is read where the stacks of a catalog may have shrunk.
scope inventory;

const .{ convert, io, list, live, log, math, meta, text } := scope "std";
const error := scope "std/error";
const keyed := scope "std/keyed";

/// How an item is carried.
pub const Carried := struct {
    stack_max: u32 = 1;
    /// Of one. 0 weighs nothing.
    weight_kg: f32 = 0.0;
} requires stack_max >= 1 and weight_kg >= 0.0;

pub const Catalog := fn(Item: type) -> type {
    return keyed.Keyed(Item, Carried);
};

pub const Stack := struct(Item: type) {
    item: Item;
    count: u32;
} requires count >= 1;

pub const Inventory := struct(Item: type, slot_count: u64) {
    slots: (?Stack(Item))[slot_count] = .{};
    weight_max_kg: f32 = f32.maximum;
} requires Item: Enumeration and slot_count >= 1 and weight_max_kg >= 0.0;

/// Why so many do not fit, and how many do.
pub const NoRoom := struct {
    asked: u32;
    fits: u32;
    /// Whether the weight stops it rather than the slots.
    is_too_heavy: b8;
};

pub const Inventory.count := fn(bag: *Inventory($Item, $slot_count), item: Item) -> u64 {
    let mut count: u64 = 0;
    for slot in bag.slots {
        if let .some(stack) := *slot and stack.item == item {
            count += stack.count;
        }
    }
    return count;
};

pub const Inventory.weight_kg := fn(bag: *Inventory($Item, $slot_count), catalog: *Catalog(Item)) -> f32 {
    let mut weight_kg: f32 = 0.0;
    for slot in bag.slots {
        if let .some(stack) := *slot {
            weight_kg += convert.round_nearest(f32, stack.count) * catalog[stack.item].weight_kg;
        }
    }
    return weight_kg;
};

/// How many more of `item` its slots hold, whatever they weigh.
const Inventory.slots_room := fn(bag: *Inventory($Item, $slot_count), catalog: *Catalog(Item), item: Item) -> u64 {
    let stack_max: u64 = catalog[item].stack_max;
    let mut room: u64 = 0;
    for slot in bag.slots {
        room += switch *slot {
            case .none: { stack_max };
            case .some(stack): { if stack.item == item { math.subtract_saturate(stack_max, stack.count) } else { 0 } };
        };
    }
    return room;
};

/// How many more of `item` fit, by slots and by weight.
pub const Inventory.room := fn(bag: *Inventory($Item, $slot_count), catalog: *Catalog(Item), item: Item) -> u32 {
    let room := bag.slots_room(catalog, item);
    let each_kg := catalog[item].weight_kg;
    if each_kg == 0.0 {
        return convert.saturate(u32, room);
    }
    let carried_kg := bag.weight_kg(catalog);
    if carried_kg >= bag.weight_max_kg {
        return 0;
    }
    let left_kg := f64.(bag.weight_max_kg) - carried_kg;
    let mut fits := math.min(room, convert.saturate(u64, math.floor(left_kg / each_kg)));
    // The division rounds, and the sum `weight_kg` will take is an `f32`, so that sum decides.
    while fits > 0 and carried_kg + convert.round_nearest(f32, fits) * each_kg > bag.weight_max_kg limit none {
        fits -= 1;
    }
    return convert.saturate(u32, fits);
};

/// Onto the stacks it has first, in slot order, then into free slots.
pub const Inventory.add := fn(
    bag: *mut Inventory($Item, $slot_count),
    catalog: *Catalog(Item),
    item: Item,
    count: u32 = 1,
) -> Result(void, union { no_room: NoRoom; }) {
    let fits := bag.room(catalog, item);
    if count > fits {
        let is_too_heavy := bag.slots_room(catalog, item) >= count;
        return .error(.no_room(.{ asked = count, fits, is_too_heavy }));
    }
    _ = bag.place(item, count, catalog[item].stack_max);
};

/// Fills up its stacks and then free slots, and says how many found none.
const Inventory.place := fn(bag: *mut Inventory($Item, $slot_count), item: Item, count: u32, stack_max: u32) -> u32 {
    let mut left := count;
    for slot in &mut bag.slots {
        if let .some(stack) := slot and stack.item == item and stack.count < stack_max {
            let moved := math.min(left, stack_max - stack.count);
            stack.count += moved;
            left -= moved;
        }
    }
    return bag.spill(item, left, stack_max);
};

/// From the last slot back, so the first ones, those of a hotbar, empty last.
pub const Inventory.remove := fn(
    bag: *mut Inventory($Item, $slot_count),
    item: Item,
    count: u32 = 1,
) -> Result(void, union { too_few: struct { held: u64; }; }) {
    let held := bag.count(item);
    if count > held {
        return .error(.too_few(.{ held }));
    }
    let mut left := count;
    for turn in 1 ..= slot_count {
        let slot := &mut bag.slots[slot_count - turn];
        let .some(stack) := *slot else {
            continue;
        };
        if stack.item != item or left == 0 {
            continue;
        }
        let taken := math.min(left, stack.count);
        left -= taken;
        *slot = if taken == stack.count { .none } else { .some(.{ item, count = stack.count - taken }) };
    }
};

/// A drag from one slot to another: onto a stack of the same item as many as it takes, otherwise the two change
/// places.
pub const Inventory.move := fn(bag: *mut Inventory($Item, $slot_count), catalog: *Catalog(Item), from: u64, to: u64)
requires from < slot_count and to < slot_count
{
    if from == to {
        return;
    }
    if let .some(source) := bag.slots[from] and let .some(target) := bag.slots[to] and source.item == target.item {
        let room := math.subtract_saturate(catalog[target.item].stack_max, target.count);
        let moved := math.min(source.count, room);
        if moved == 0 {
            return;
        }
        bag.slots[to] = .some(.{ item = target.item, count = target.count + moved });
        bag.slots[from] = if moved == source.count {
            .none
        } else {
            .some(.{ item = source.item, count = source.count - moved })
        };
        return;
    }
    (bag.slots[from], bag.slots[to]) = (bag.slots[to], bag.slots[from]);
};

const SLOTS_USED: u64 = 0;
const ITEMS: u64 = 1;
const WEIGHT: u64 = 2;
/// What `context.live` shows of it, see `show`.
pub const INVENTORY: live.Kind = .{
    name = "inventory",
    numbers = .{
        .{ name = "slots used", bound = .refuses },
        .{ name = "items" },
        .{ name = "weight in grams", bound = .refuses },
    },
};

/// Writes the counts into `object` for `context.live`. Whoever holds the bag opens the object with `INVENTORY` and
/// keeps it beside the bag, never inside it, calls this on its own thread after the last change of a frame and after a
/// load, and closes the object where the bag ends. One is for a creature somebody watches, not for every one of a
/// crowd.
pub const Inventory.show := fn(bag: *Inventory($Item, $slot_count), catalog: *Catalog(Item), object: live.Object) {
    let mut used: u64 = 0;
    let mut items: u64 = 0;
    for slot in bag.slots {
        if let .some(stack) := *slot {
            used += 1;
            items += stack.count;
        }
    }
    context.live.capacity_set(object, SLOTS_USED, slot_count);
    context.live.set(object, SLOTS_USED, used);
    context.live.set(object, ITEMS, items);
    // 0 says that nothing bounds the weight.
    let weight_max_g := if bag.weight_max_kg == f32.maximum { 0.0 } else { bag.weight_max_kg * 1000.0 };
    context.live.capacity_set(object, WEIGHT, convert.saturate(u64, weight_max_g));
    context.live.set(object, WEIGHT, convert.saturate(u64, bag.weight_kg(catalog) * 1000.0));
};

// SAVING

/// The fewest stacks a save has room for, so a bag with fewer slots than it had still reads its old saves.
const STACKS_SAVED: u64 = 256;

const SavedStack := struct(Item: type) {
    slot: u32;
    item: Item;
    count: u32;
} requires count >= 1;

/// What a document has of a bag.
const Saved := struct(Item: type, slot_count: u64) {
    weight_max_kg: f32 = f32.maximum;
    stacks: list.Fixed(SavedStack(Item), math.max(slot_count, STACKS_SAVED)) = .{};
} requires weight_max_kg >= 0.0;

pub const Inventory.written_as := fn() -> type {
    return Saved(Self.Item, Self.slot_count);
};

pub const Inventory.written := fn(bag: *Inventory($Item, $slot_count)) -> Saved(Item, slot_count) {
    let mut saved: Saved(Item, slot_count) = .{ weight_max_kg = bag.weight_max_kg };
    for slot in 0 .. slot_count {
        if let .some(stack) := bag.slots[slot] {
            let written: SavedStack(Item) = .{
                slot = convert.exact(u32, slot),
                item = stack.item,
                count = stack.count,
            };
            if saved.stacks.push(written) is .error(_) {
                meta.trap(.unreachable, "a save has room for every slot");
            }
        }
    }
    return saved;
};

/// `.none` for two stacks in one slot, which no bag had. A stack from a slot past the last goes into a free one, and
/// where none is left it is lost and logged.
pub const Inventory.from_written := fn(saved: Saved($Item, $slot_count)) -> ?Inventory(Item, slot_count) {
    let mut bag: Inventory(Item, slot_count) = .{ weight_max_kg = saved.weight_max_kg };
    for stack in saved.stacks {
        if stack.slot < slot_count {
            if bag.slots[stack.slot] is .some(_) {
                return .none;
            }
            bag.slots[stack.slot] = .some(.{ item = stack.item, count = stack.count });
        }
    }
    // Once every stack stands in its own slot, so one without never takes another one's.
    for stack in saved.stacks {
        if stack.slot >= slot_count and bag.spill(stack.item, stack.count, stack.count) > 0 {
            log.warn("a saved stack has no slot any more", .{ item = keyed.name_of(stack.item), count = stack.count });
        }
    }
    return .some(bag);
};

/// Cuts every stack down to what the catalog allows today, with the rest on other stacks of the item and in free slots,
/// and says how many items found no room. The weight is not asked, so a player never loses goods to a lowered limit.
pub const Inventory.refit := fn(bag: *mut Inventory($Item, $slot_count), catalog: *Catalog(Item)) -> u64 {
    let mut dropped: u64 = 0;
    for slot in 0 .. slot_count {
        let .some(stack) := bag.slots[slot] else {
            continue;
        };
        let stack_max := catalog[stack.item].stack_max;
        if stack.count > stack_max {
            bag.slots[slot] = .some(.{ item = stack.item, count = stack_max });
            let lost := bag.place(stack.item, stack.count - stack_max, stack_max);
            if lost > 0 {
                log.warn("a stack has no room any more", .{ item = keyed.name_of(stack.item), dropped = lost });
                dropped += lost;
            }
        }
    }
    return dropped;
};

/// Into free slots alone, so no other stack grows, and says how many found none.
const Inventory.spill := fn(bag: *mut Inventory($Item, $slot_count), item: Item, count: u32, stack_max: u32) -> u32 {
    let mut left := count;
    for slot in &mut bag.slots {
        if left > 0 and *slot is .none {
            let moved := math.min(left, stack_max);
            *slot = .some(.{ item, count = moved });
            left -= moved;
        }
    }
    return left;
};

/// `[0] 12 .arrow, [3] 1 .sword`
pub const Inventory.format := fn(
    bag: *Inventory($Item, $slot_count),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    let mut separator := "";
    for slot in 0 .. slot_count {
        if let .some(stack) := bag.slots[slot] {
            out.write(f"{separator}[{slot}] {stack.count} .{keyed.name_of(stack.item)}")!;
            separator = ", ";
        }
    }
};
