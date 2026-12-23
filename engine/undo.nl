//! What an editor can take back. An edit is a value of the program's own type that says what was changed, from what to
//! what, and the program applies it; the stack keeps copies in order and says where it stands:
//!
//! ```nya
//! const Edit := union { moved: struct { entity: Id; from: f32x2; to: f32x2; }; renamed: struct { ... }; };
//!
//! let mut edits: undo.Stack(Edit) = .create(memory, .{ name = "level" });
//! edits.record(&Edit.moved(.{ entity, from, to }))!;
//! if let .some(edit) := edits.undo(memory)! { edit.revert(); }
//! ```
//!
//! `History` is the same for one value whose versions are kept whole. Both keep the last `capacity`, and an edit made
//! after an undo drops what was undone. What is recorded is written as `.ns`, R-409, so an edit may hold strings and
//! lists, and what `at` reads back is the edit itself.
scope undo;

const arena := scope "std/arena";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const serde := scope "std/serde";
const time := scope "std/time";

pub const CAPACITY_MAX: u32 = 1024;

pub const Options := struct {
    capacity: u32 = 256;
    /// What `context.live` calls it.
    name: String = "";
} requires capacity > 0 and capacity <= CAPACITY_MAX;

pub const Stack := struct(E: type) {
    slots: Slot[];
    /// The slot of the oldest edit.
    first: u32 = 0;
    count: u32 = 0;
    /// How many of them are done; the rest are undone and wait for `redo`.
    done: u32 = 0;
    capacity: u32;
    /// The number of the newest edit ever recorded, and of the newest one dropped for room.
    recorded: u64 = 0;
    evicted: u64 = 0;
    /// Where the next edit is written before it takes a slot, so that a failure changes nothing.
    spare: u8[];
    object: live.Object;
};

const Slot := struct { bytes: u8[]; row: Row; };

/// One edit, as a history panel lists it.
pub const Row := struct {
    /// From 1, in the order recorded.
    number: u64;
    /// `context.clock.elapsed()` when it was recorded.
    recorded: time.Duration;
    site: meta.Location;
    bytes: u64;
    is_done: b8;
};

const STACK: live.Kind = .{
    name = "undo stack",
    numbers = .{
        .{ name = "edits", bound = .overwrites },
        .{ name = "undone" },
        .{ name = "bytes", unit = .bytes, measured_only = true },
        .{ name = "dropped" },
    },
};
const STACK_EDITS: u64 = 0;
const STACK_UNDONE: u64 = 1;
const STACK_BYTES: u64 = 2;
const STACK_DROPPED: u64 = 3;

pub const Stack.create := fn(
    memory: *mut arena.Arena,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Stack($E) {
    let object := context.live.open(&STACK, options.name, site);
    context.live.capacity_set(object, STACK_EDITS, options.capacity);
    return .{ slots = Slot[].create(memory), capacity = options.capacity, spare = u8[].create(memory), object };
};

/// Its bytes go with the arena.
#resource.Release
pub const Stack.destroy := fn(stack: *mut Stack($E)) {
    context.live.close(stack.object);
};

const Stack.slot := fn(stack: *mut Stack($E), index: u32) -> *mut Slot {
    return &mut stack.slots[(stack.first + index) % stack.capacity];
};

/// Drops every edit that is undone, then, with `capacity` kept, the oldest. On an error nothing has changed.
pub const Stack.record := fn(
    stack: *mut Stack($E),
    edit: *E,
    site: meta.Location = meta.caller(),
) -> Result(void, serde.Error) {
    stack.spare.clear();
    // It is only ever read back here, so a secret stays what it is.
    if let .error(refusal) := serde.ns_write_binary(&mut stack.spare, edit, .{ checksum = false }, .write) {
        context.live.failed(stack.object, f"{refusal}");
        log.error("an edit cannot be undone: it was not recorded", .{ refusal }, site);
        return .error(refusal);
    }
    let is_full := stack.done == stack.capacity;
    let position := if is_full { stack.first } else { (stack.first + stack.done) % stack.capacity };
    // Slots are made as they are first needed, in order, and used again from then on.
    if position == stack.slots.items.count {
        let empty: Slot = .{
            bytes = u8[].create(stack.spare.allocator),
            row = .{ number = 0, recorded = .{}, site, bytes = 0, is_done = false },
        };
        _ = stack.slots.push(empty)!;
    }
    let slot := &mut stack.slots[position];
    if stack.count > stack.done {
        log.debug("undone edits are forgotten: another was made", .{ count = stack.count - stack.done }, site);
    }
    if is_full {
        log.debug(
            "the oldest edit is dropped: the undo stack is full",
            .{ number = slot.row.number, made_by = slot.row.site, capacity = stack.capacity },
            site,
        );
        stack.evicted = slot.row.number;
        stack.first = (stack.first + 1) % stack.capacity;
        context.live.add(stack.object, STACK_DROPPED);
    } else {
        stack.done += 1;
    }
    stack.count = stack.done;
    stack.recorded += 1;
    let written := stack.spare;
    stack.spare = slot.bytes;
    *slot = .{
        bytes = written,
        row = .{
            number = stack.recorded,
            recorded = context.clock.elapsed(),
            site,
            bytes = written.items.count,
            is_done = true,
        },
    };
    stack.listed_update();
};

/// The newest edit that is done, now undone, for the program to revert, its strings and lists in `memory`. `.none` when
/// there is none.
pub const Stack.undo := fn(stack: *mut Stack($E), memory: *mut arena.Arena) -> Result(?E, serde.Error) {
    if stack.done == 0 {
        return .none;
    }
    let slot := stack.slot(stack.done - 1);
    let edit := serde.ns_parse(E, slot.bytes.items, memory)!;
    stack.step_back();
    return .some(edit);
};

const Stack.step_back := fn(stack: *mut Stack($E)) {
    stack.slot(stack.done - 1).row.is_done = false;
    stack.done -= 1;
    stack.listed_update();
};

/// The edit undone last, now done again, for the program to apply.
pub const Stack.redo := fn(stack: *mut Stack($E), memory: *mut arena.Arena) -> Result(?E, serde.Error) {
    if stack.done == stack.count {
        return .none;
    }
    let slot := stack.slot(stack.done);
    let edit := serde.ns_parse(E, slot.bytes.items, memory)!;
    slot.row.is_done = true;
    stack.done += 1;
    stack.listed_update();
    return .some(edit);
};

/// Forgets what is undone, for an edit that turned out to be none.
pub const Stack.redo_clear := fn(stack: *mut Stack($E)) {
    stack.count = stack.done;
    stack.listed_update();
};

pub const Stack.undo_count := fn(stack: *Stack($E)) -> u32 {
    return stack.done;
};

pub const Stack.redo_count := fn(stack: *Stack($E)) -> u32 {
    return stack.count - stack.done;
};

/// The number of the newest edit that is done. Two positions are equal only where the same edits are done, so a document
/// is unsaved while this differs from what it was at its save.
pub const Stack.position := fn(stack: *mut Stack($E)) -> u64 {
    return if stack.done == 0 { stack.evicted } else { stack.slot(stack.done - 1).row.number };
};

/// The row of an edit, 0 the oldest kept.
pub const Stack.row := fn(stack: *mut Stack($E), index: u32) -> Row
requires index < stack.count
{
    return stack.slot(index).row;
};

/// The edit itself, for a panel that prints it.
pub const Stack.at := fn(stack: *mut Stack($E), index: u32, memory: *mut arena.Arena) -> Result(E, serde.Error)
requires index < stack.count
{
    return serde.ns_parse(E, stack.slot(index).bytes.items, memory);
};

const Stack.listed_update := fn(stack: *mut Stack($E)) {
    context.live.set(stack.object, STACK_EDITS, stack.count);
    context.live.set(stack.object, STACK_UNDONE, stack.count - stack.done);
    if live.IS_MEASURING {
        let mut bytes: u64 = 0;
        for index in 0 .. stack.count {
            bytes += stack.slot(index).row.bytes;
        }
        context.live.set(stack.object, STACK_BYTES, bytes);
    }
};

/// The versions of one value. The first `record` is where it begins, so it takes two before there is something to undo.
pub const History := struct(T: type) { versions: Stack(T); };

pub const History.create := fn(
    memory: *mut arena.Arena,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> History($T) {
    return .{ versions = Stack(T).create(memory, options, site) };
};

#resource.Release
pub const History.destroy := fn(history: *mut History($T)) {
    history.versions.destroy();
};

pub const History.record := fn(
    history: *mut History($T),
    value: *T,
    site: meta.Location = meta.caller(),
) -> Result(void, serde.Error) {
    return history.versions.record(value, site);
};

/// Writes the version before into `value`, its strings and lists in `memory`. False, and `value` as it was, when it is
/// the oldest.
pub const History.undo := fn(
    history: *mut History($T),
    value: *mut T,
    memory: *mut arena.Arena,
) -> Result(b8, serde.Error) {
    let versions := &mut history.versions;
    if not history.can_undo() {
        return false;
    }
    let before := versions.at(versions.done - 2, memory)!;
    versions.step_back();
    *value = before;
    return true;
};

pub const History.redo := fn(
    history: *mut History($T),
    value: *mut T,
    memory: *mut arena.Arena,
) -> Result(b8, serde.Error) {
    let .some(after) := history.versions.redo(memory)! else {
        return false;
    };
    *value = after;
    return true;
};

pub const History.count := fn(history: *History($T)) -> u32 {
    return history.versions.count;
};

pub const History.can_undo := fn(history: *History($T)) -> b8 {
    return history.versions.done > 1;
};

pub const History.can_redo := fn(history: *History($T)) -> b8 {
    return history.versions.redo_count() > 0;
};
