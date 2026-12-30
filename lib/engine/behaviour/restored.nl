//! What became of saved state when it met data that is no longer what it was saved with, by name, for a load and for a
//! hot reload alike. Each `restore` returns one and logs it: a line for the whole, and one for each of the first things
//! that did not fit.
scope restored;

const .{ arena, error, io, list, log, text } := scope "std";
const .{ Keyed, name_of } := scope "std/keyed";

/// How many lines the log gets of one report. The report itself has them all.
const LINES_MAX: u64 = 64;

pub const Became := enum u8 {
    kept;
    /// The data has it and the save does not, so it begins anew.
    fresh;
    /// The save has it and the data does not, so it was dropped.
    gone;
    /// It is there, and what the save knew of it no longer fits, so it begins anew.
    restarted;
    /// The data allows less than the save had, so it was held to the range.
    clamped;
    /// What the save says of it contradicts itself or the data, so it was set to what they allow.
    repaired;
};

pub const Item := struct {
    /// What it is, `quest` or `stage`.
    kind: String;
    name: String;
    /// What it is a part of, "" for nothing.
    within: String = "";
    became: Became;
    /// How many it stands for.
    count: u32 = 1;
};

pub const Item.format := fn(item: *Item, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{item.kind} `{item.name}`")!;
    if item.within.count > 0 {
        out.write(f" of `{item.within}`")!;
    }
    if item.count != 1 {
        out.write(f" x{item.count}")!;
    }
    out.write(
        switch item.became {
            case .kept: { ": kept" };
            case .fresh: { ": new since the save" };
            case .gone: { ": dropped, the data has none any more" };
            case .restarted: { ": started over, what was saved no longer fits" };
            case .clamped: { ": held to the range the data allows" };
            case .repaired: { ": put right, what was saved contradicts itself or the data" };
        },
    )!;
};

pub const Restored := struct {
    items: Slice(*Item) = .{};
};

pub const Restored.count := fn(restored: *Restored, became: Became) -> u64 {
    let mut count: u64 = 0;
    for item in restored.items {
        count += if item.became == became { item.count } else { 0 };
    }
    return count;
};

/// A line an item.
pub const Restored.format := fn(
    restored: *Restored,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    for item in restored.items {
        out.write(f"{item}\n")!;
    }
};

/// A report being written. It copies the names, so the save it reads may go afterwards.
pub const Restoring := struct {
    memory: *mut arena.Arena;
    items: list.DynamicArray(Item);
};

pub const Restoring.create := fn(memory: *mut arena.Arena) -> Restoring {
    return .{ memory, items = list.DynamicArray(Item).create(memory) };
};

/// Adds `item` with copies of its names, except an empty `within`, which has nothing to copy.
pub const Restoring.add := fn(restoring: *mut Restoring, item: Item) -> Result(void, arena.OutOfMemory) {
    let name := arena.print(restoring.memory, f"{item.name}")!;
    let within := if item.within.count == 0 { item.within } else { arena.print(restoring.memory, f"{item.within}")! };
    _ = restoring.items.push(.{ kind = item.kind, name, within, became = item.became, count = item.count })!;
};

/// Adds `item` as it is, for names that stand as long as the report does: a literal, or `name_of` of a key. It copies
/// nothing, so a name that a save holds goes to `add`.
pub const Restoring.add_static := fn(restoring: *mut Restoring, item: Item) -> Result(void, arena.OutOfMemory) {
    _ = restoring.items.push(item)!;
};

/// A table as a save holds it, by the names of its keys. A key that the save did not know is `.none`, so it is told
/// from one that stood at its default.
pub const Saved := fn(Key: type, Value: type) -> type {
    return Keyed(Key, ?Value);
};

pub const table_save := fn(table: *Keyed($Key, $Value)) -> Saved(Key, Value) {
    let mut saved: Saved(Key, Value) = .{};
    for (key, value) in table.walk() {
        *saved[key] = .some(*value);
    }
    return saved;
};

/// Takes a table back, an item for each key. One that the save did not know keeps what `table` holds for it. The names
/// that the save has and the enum does not are told by the reader of the document alone, in its `skipped`.
pub const Restoring.table := fn(
    restoring: *mut Restoring,
    kind: String,
    table: *mut Keyed($Key, $Value),
    saved: *Saved(Key, Value),
) -> Result(void, arena.OutOfMemory) {
    restoring.items.reserve(restoring.items.items.count + saved.values.count)!;
    for (key, entry) in saved.walk() {
        if let .some(value) := *entry {
            *table[key] = value;
        }
        restoring.add_static(.{ kind, name = name_of(key), became = if *entry is .some(_) { .kept } else { .fresh } })!;
    }
};

/// Ends the report and logs it, `what` naming the thing restored.
pub const Restoring.finish := fn(restoring: *mut Restoring, what: String) -> Restored {
    let restored: Restored = .{ items = restoring.items.items };
    log.info(
        "saved state was put back",
        .{
            what,
            kept = restored.count(.kept),
            fresh = restored.count(.fresh),
            gone = restored.count(.gone),
            restarted = restored.count(.restarted),
            clamped = restored.count(.clamped),
            repaired = restored.count(.repaired),
        },
    );
    let mut misfits: u64 = 0;
    // What is gone comes last, or the many names of a stranger's save would leave no line for what was put right.
    for is_gone in .{ false, true } {
        for item in restored.items {
            if item.became == .kept or item.became == .fresh or (item.became == .gone) != is_gone {
                continue;
            }
            misfits += 1;
            if misfits <= LINES_MAX {
                log.warn("some saved state did not fit", .{ what, item });
            }
        }
    }
    if misfits > LINES_MAX {
        log.warn("more saved state did not fit than the log lists", .{ what, not_listed = misfits - LINES_MAX });
    }
    return restored;
};
