//! A world at one tick as a client may know it, and the bytes from one such state to the next. What goes over, to whom,
//! how exactly and how often stands as a tag on the entity's fields. A field without one is never read here, so nothing
//! leaves the host by being forgotten.
scope frame;

const arena := scope "std/arena";
const convert := scope "std/convert";
const hash := scope "std/hash";
const iter := scope "std/iter";
const lanes := scope "engine/replicate/lanes";
const list := scope "std/list";
const math := scope "std/math";
const memory := scope "std/memory";
const meta := scope "std/meta";
const wire := scope "std/wire";
const world := scope "engine/world";

/// Players are counted from 1 and a number never comes back, so a field that still names one who left names nobody new.
pub const Player := distinct u32;

/// An entity as the host names it, for an event: "this door opened". `Server.reference` makes one and `Client.entity`
/// finds what stands for it. A handle itself means nothing on another machine.
pub const Reference := struct {
    slot: u32;
    generation: u32;
};

/// Whom a field goes to. `owner` and `team` go by the fields tagged `Owner` and `Team`.
pub const Audience := enum u8 {
    everyone;
    owner;
    /// The owner and whoever is on the entity's team.
    team;
    /// Everyone but the owner, who knows better already: the pose of their own hand.
    others;
};

/// On a field of an entity: it is sent.
pub const Sent := struct {
    to: Audience = .everyone;
    /// The smallest difference of a float that counts, `1.0 / 64.0`. 0 sends every bit.
    step: f64 = 0.0;
    /// Looked at in one snapshot of so many, spread over the entities, for what may be late: a health bar, a name's
    /// colour.
    every: u32 = 1;
    /// Drawn between two snapshots: a position, a turn. What is not blended takes its new value at once.
    is_blended: b8 = false;
};

pub const Sent.check := fn(sent: *Sent, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let mut found := list.DynamicArray(meta.Diagnostic).create(meta.arena());
    if sent.step < 0.0 {
        _ = found.push(.error(target.span, "the step of a field is 0 or more"));
    }
    if sent.every == 0 {
        _ = found.push(.error(target.span, "a field is looked at every 1 or more snapshots"));
    }
    return found.items;
};

/// On the field, a `?replicate.Player`, that says whose the entity is.
pub const Owner := struct {};

/// On the field, an integer or an enum, that says which team the entity is on.
pub const Team := struct {};

/// What a client is to an entity.
pub const Relation := enum u8 { other; ally; owner; };

pub const Column := struct(E: type) {
    field: meta.Field(E);
    sent: Sent;
    start: u64;
    count: u64;
};

/// The header of an entry has the mask and two bits more.
pub const COLUMNS_MAX: u64 = 62;

/// The fields that are sent, in their order.
pub const columns_of := fn(E: type) -> Slice(*Column(E)) {
    let mut columns := list.DynamicArray(Column(E)).create(meta.arena());
    let mut start: u64 = 0;
    for field in meta.fields(E) {
        if let .some(sent) := meta.tag_find(*field, Sent) {
            meta.check(
                lanes.has_lanes(field.type),
                .memory,
                f"`{field.name}` holds text, a list, a handle or a secret, and none of these goes with an entity",
            );
            meta.check(
                sent.step == 0.0 or not lanes.has_clause(field.type),
                .memory,
                f"rounded to its step, `{field.name}` could break its type's `requires`: send every bit of it",
            );
            let count := lanes.count_of(field.type);
            _ = columns.push(.{ field = *field, sent, start, count });
            start += count;
        }
    }
    meta.check(columns.items.count > 0, .memory, "no field of the entity is tagged `#replicate.Sent`");
    meta.check(columns.items.count <= COLUMNS_MAX, .memory, "an entity sends 62 fields at most");
    return columns.items;
};

pub const lanes_of := fn(E: type) -> u64 {
    let mut count: u64 = 0;
    for column in columns_of(E) {
        count += column.count;
    }
    return count;
};

/// Which columns a relation sees, a bit each.
pub const mask_of := fn(E: type, relation: Relation) -> u64 {
    let mut mask: u64 = 0;
    for index in 0 .. columns_of(E).count {
        let is_seen := switch columns_of(E)[index].sent.to {
            case .everyone: { true };
            case .owner: { relation == .owner };
            case .team: { relation != .other };
            case .others: { relation != .owner };
        };
        if is_seen {
            mask = mask | (1 << index);
        }
    }
    return mask;
};

/// The kinds of `E`, for the accounts: the values of its `kind`, or one.
pub const kinds_of := fn(E: type) -> u64 {
    unroll for field in meta.fields(E) {
        if field.name == "kind" and meta.kind(field.type) is .enum {
            return meta.values(field.type).count;
        }
    }
    return 1;
};

/// Two builds that differ in what they send differ here, and would misread each other.
pub const schema_of := fn(E: type) -> u64 {
    let mut hasher := hash.Hasher.create(0);
    for column in columns_of(E) {
        hasher.write(column.field.name.bytes());
        hasher.write(meta.type_info(column.field.type).name.bytes());
        hasher.write_word(column.count);
        hasher.write_word(convert.bits(column.sent.step));
        hasher.write_word(u64.(meta.enum_value(column.sent.to)));
    }
    return hasher.finish();
};

/// Rows in the order of their slots.
pub const Frame := struct {
    /// 0 for one never filled.
    tick: u64 = 0;
    count: u64 = 0;
    slots: Slice(*mut u32) = .{};
    generations: Slice(*mut u32) = .{};
    kinds: Slice(*mut u16) = .{};
    owners: Slice(*mut u32) = .{};
    teams: Slice(*mut s64) = .{};
    /// `lanes_of(E)` for each row.
    lanes: Slice(*mut s64) = .{};
};

pub const Frame.create := fn(into: *mut arena.Arena, E: type, rows: u64) -> Result(Frame, arena.OutOfMemory) {
    return .{
        slots = into.push_uninitialized(u32, rows)!,
        generations = into.push_uninitialized(u32, rows)!,
        kinds = into.push_uninitialized(u16, rows)!,
        owners = into.push_uninitialized(u32, rows)!,
        teams = into.push_uninitialized(s64, rows)!,
        lanes = into.push_uninitialized(s64, rows * lanes_of(E))!,
    };
};

/// Takes over all of `other`, of the same type and room.
pub const Frame.copy_from := fn(frame: *mut Frame, other: *Frame)
requires frame.slots.count == other.slots.count and frame.lanes.count == other.lanes.count
{
    let count := other.count;
    frame.tick = other.tick;
    frame.count = count;
    memory.copy(frame.slots[0 .. count], other.slots[0 .. count]);
    memory.copy(frame.generations[0 .. count], other.generations[0 .. count]);
    memory.copy(frame.kinds[0 .. count], other.kinds[0 .. count]);
    memory.copy(frame.owners[0 .. count], other.owners[0 .. count]);
    memory.copy(frame.teams[0 .. count], other.teams[0 .. count]);
    let lanes_count := if count == 0 { 0 } else { frame.lanes.count / frame.slots.count * count };
    memory.copy(frame.lanes[0 .. lanes_count], other.lanes[0 .. lanes_count]);
};

/// The row of `slot`, `.none` when it has none.
pub const Frame.row_of := fn(frame: *Frame, slot: u32) -> ?u64 {
    let mut low: u64 = 0;
    let mut high := frame.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        if frame.slots[middle] < slot {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    return if low < frame.count and frame.slots[low] == slot { .some(low) } else { .none };
};

/// The row of one entity and never of another that came to stand in its slot.
pub const Frame.row_of := fn(frame: *Frame, slot: u32, generation: u32) -> ?u64 {
    let row := frame.row_of(slot)?;
    return if frame.generations[row] == generation { .some(row) } else { .none };
};

/// Reads the entities `query` names into `frame`, and returns how many found no room. `number` counts snapshots, and
/// `before` is the last one, whose values stand for the columns whose turn it is not. Where `positions` has room, the
/// position of each row is put there too, so that whoever tests distances reads one flat array.
pub const Frame.capture := fn(
    frame: *mut Frame,
    kept: *world.World($E),
    query: world.Query(E),
    before: ?*Frame,
    positions: Slice(*mut f32x3),
    number: u64,
    tick: u64,
) -> u64 {
    const COLUMNS := columns_of(E);
    const LANES := lanes_of(E);
    frame.tick = tick;
    frame.count = 0;
    let mut left_out: u64 = 0;
    let mut old: u64 = 0;
    for row in kept.query(query) {
        if frame.count == frame.slots.count {
            left_out += 1;
            continue;
        }
        let at := frame.count;
        frame.count += 1;
        frame.slots[at] = row.slot;
        frame.generations[at] = row.handle().generation;
        frame.kinds[at] = kind_read(row);
        frame.owners[at] = owner_read(row);
        frame.teams[at] = team_read(row);
        if positions.count > 0 {
            positions[at] = row.transform().position;
        }
        let mut known: ?Slice(*s64) = .none;
        if let .some(last) := before {
            while old < last.count and last.slots[old] < row.slot limit iterations last.count {
                old += 1;
            }
            if old < last.count and last.slots[old] == row.slot and last.generations[old] == frame.generations[at] {
                known = .some(last.lanes[old * LANES .. (old + 1) * LANES]);
            }
        }
        let into := frame.lanes[at * LANES .. (at + 1) * LANES];
        unroll for column in COLUMNS {
            let part := into[column.start .. column.start + column.count];
            let is_turn := column.sent.every == 1 or (number + u64.(row.slot)) % u64.(column.sent.every) == 0;
            if let .some(values) := known and not is_turn {
                memory.copy(part, values[column.start .. column.start + column.count]);
            } else {
                lanes.write(part, row.at(column.field), column.sent.step);
            }
        }
    }
    return left_out;
};

const kind_read := fn(row: world.Row(*world.World($E))) -> u16 {
    const IS_DENSE := kind_is_dense(E);
    unroll for field in meta.fields(E) {
        if field.name == "kind" and meta.kind(field.type) is .enum {
            // Values that count from 0 without a gap are their own index.
            if IS_DENSE {
                return convert.truncate(u16, meta.enum_value(*row.at(field)));
            }
            for index in 0 .. meta.values(field.type).count {
                if meta.values(field.type)[index] == *row.at(field) {
                    return convert.truncate(u16, index);
                }
            }
        }
    }
    return 0;
};

/// Whether the values of the `kind` of `E`, if it has one, are 0, 1, 2 and so on in the order they are declared.
const kind_is_dense := fn(E: type) -> b8 {
    unroll for field in meta.fields(E) {
        if field.name == "kind" and meta.kind(field.type) is .enum {
            for index in 0 .. meta.values(field.type).count {
                if meta.enum_value(meta.values(field.type)[index]) != index {
                    return false;
                }
            }
        }
    }
    return true;
};

const owner_read := fn(row: world.Row(*world.World($E))) -> u32 {
    unroll for field in meta.fields(E) {
        if meta.tag_find(field, Owner) is .some(_) {
            meta.check(field.type == ?Player, .memory, "`#replicate.Owner` stands on a `?replicate.Player`");
            return if let .some(player) := *row.at(field) { u32.(player) } else { 0 };
        }
    }
    return 0;
};

const team_read := fn(row: world.Row(*world.World($E))) -> s64 {
    unroll for field in meta.fields(E) {
        if meta.tag_find(field, Team) is .some(_) {
            let mut lane: s64[1] = .{};
            lanes.write(lane[..], row.at(field), 0.0);
            return lane[0];
        }
    }
    return NO_TEAM;
};

/// Nobody is an ally of an entity without a team.
pub const NO_TEAM: s64 = s64.minimum;

/// A frame as one client has it: by row 0 for what it was not told of, and one more than its relation otherwise.
pub const Seen := struct {
    frame: *Frame;
    marks: Slice(*u8);
};

pub const mark_of := fn(relation: Relation) -> u8 {
    return meta.enum_value(relation) + 1;
};

const Seen.relation := fn(seen: *Seen, row: u64) -> ?Relation {
    return if seen.marks[row] == 0 { .none } else { Relation.from_value(seen.marks[row] - 1) };
};

/// What the bytes went to: by kind and column, and in the last place of each kind what stands around the columns.
pub const Account := struct {
    bytes: Slice(*mut u64);
    columns: u64;
};

pub const Account.create := fn(into: *mut arena.Arena, E: type) -> Result(Account, arena.OutOfMemory) {
    let columns := columns_of(E).count;
    return .{ bytes = into.push_slice(u64, kinds_of(E) * (columns + 1))!, columns };
};

/// `.none` for the column is what names the entity and says which fields follow.
pub const Account.read := fn(account: *Account, kind: u64, column: ?u64) -> u64 {
    return account.bytes[kind * (account.columns + 1) + column.or(account.columns)];
};

const Account.add := fn(account: *mut Account, kind: u64, column: u64, count: u64) {
    account.bytes[kind * (account.columns + 1) + column] += count;
};

const IS_NEW: u64 = 1;
const HAS_RELATION: u64 = 2;
const MASK_SHIFT: u32 = 2;

/// Writes what takes a client from `from` to `to`, from nothing without one. It goes: the slots that left, as gaps from
/// the last with a 0 at the end, then the entries that are new or differ, by the same gaps with a 0 at the end.
pub const write := fn(E: type, out: *mut wire.Writer, from: ?Seen, to: Seen, account: *mut Account) {
    const COLUMNS := columns_of(E);
    const LANES := lanes_of(E);
    const MASKS: u64[3] = .{ mask_of(E, .other), mask_of(E, .ally), mask_of(E, .owner) };
    if let .some(old) := from {
        let mut last: u64 = 0;
        // Both frames are in the order of their slots, so one merge finds each old slot's row in the new frame.
        let mut now_row: u64 = 0;
        for row in 0 .. old.frame.count {
            if old.marks[row] == 0 {
                continue;
            }
            let slot := old.frame.slots[row];
            while now_row < to.frame.count and to.frame.slots[now_row] < slot limit iterations to.frame.count {
                now_row += 1;
            }
            let is_there := now_row < to.frame.count and to.frame.slots[now_row] == slot and to.marks[now_row] != 0;
            if not is_there {
                out.unsigned(u64.(slot) + 1 - last);
                last = u64.(slot) + 1;
            }
        }
    }
    out.byte(0);
    let mut last: u64 = 0;
    let mut old_row: u64 = 0;
    for row in 0 .. to.frame.count {
        let .some(relation) := to.relation(row) else {
            continue;
        };
        let slot := to.frame.slots[row];
        let mut old_lanes: Slice(*s64) = .{};
        let mut old_relation: ?Relation = .none;
        if let .some(old) := from {
            while old_row < old.frame.count and old.frame.slots[old_row] < slot limit iterations old.frame.count {
                old_row += 1;
            }
            if old_row < old.frame.count and old.frame.slots[old_row] == slot
                and old.frame.generations[old_row] == to.frame.generations[row] {
                    old_relation = old.relation(old_row);
                    old_lanes = old.frame.lanes[old_row * LANES .. (old_row + 1) * LANES];
                }
        }
        let seen := MASKS[meta.enum_value(relation)];
        let known := if let .some(before) := old_relation { MASKS[meta.enum_value(before)] } else { 0 };
        let now := to.frame.lanes[row * LANES .. (row + 1) * LANES];
        let mut mask: u64 = 0;
        unroll for (index, column) in COLUMNS |> iter.enumerate() {
            let bit: u64 = 1 << index;
            if (seen & bit) != 0 and differs(old_lanes, (known & bit) != 0, now, column.start, column.count) {
                mask = mask | bit;
            }
        }
        let is_new := old_relation is .none;
        let has_relation := is_new or old_relation != .some(relation);
        if mask == 0 and not has_relation {
            continue;
        }
        let kind := u64.(to.frame.kinds[row]);
        let start := out.count;
        out.unsigned(u64.(slot) + 1 - last);
        last = u64.(slot) + 1;
        out.unsigned(
            (mask << MASK_SHIFT) | (if has_relation { HAS_RELATION } else { 0 }) | (if is_new { IS_NEW } else { 0 }),
        );
        if is_new {
            out.unsigned(u64.(to.frame.generations[row]));
        }
        if has_relation {
            out.byte(meta.enum_value(relation));
        }
        account.add(kind, COLUMNS.count, out.count - start);
        unroll for (index, column) in COLUMNS |> iter.enumerate() {
            let bit: u64 = 1 << index;
            if (mask & bit) != 0 {
                let before := out.count;
                let range := column.start .. column.start + column.count;
                lanes.delta_write(out, if (known & bit) != 0 { old_lanes[range] } else { .{} }, now[range]);
                account.add(kind, index, out.count - before);
            }
        }
    }
    out.byte(0);
};

/// Against zeros when the client has no value of the column.
const differs := fn(old: Slice(*s64), is_known: b8, now: Slice(*s64), start: u64, count: u64) -> b8 {
    for lane in start .. start + count {
        if now[lane] != (if is_known { old[lane] } else { 0 }) {
            return true;
        }
    }
    return false;
};

/// Reads what `write` wrote into `into`, whose marks are `marks`. `false` for bytes no host of this build writes, and
/// `into` is then not to be used. Slots stay below `slots_max`.
pub const read := fn(
    E: type,
    reader: *mut wire.Reader,
    from: ?Seen,
    into: *mut Frame,
    marks: Slice(*mut u8),
    slots_max: u64,
) -> b8 {
    const COLUMNS := columns_of(E);
    const LANES := lanes_of(E);
    const MASKS: u64[3] = .{ mask_of(E, .other), mask_of(E, .ally), mask_of(E, .owner) };
    into.count = 0;
    // The slots that left stand first, and are walked again beside the entries.
    let mut removed: wire.Reader = .{ bytes = reader.bytes, position = reader.position };
    let mut last: u64 = 0;
    loop limit iterations slots_max + 1 {
        let gap := reader.bounded(slots_max - last);
        if gap == 0 {
            break;
        }
        last += gap;
    }
    if reader.is_broken {
        return false;
    }
    let mut removed_next := removed.unsigned();
    let mut old_row: u64 = 0;
    last = 0;
    loop limit iterations slots_max + 1 {
        let gap := reader.bounded(slots_max - last);
        if reader.is_broken {
            return false;
        }
        let is_end := gap == 0;
        last += gap;
        let slot := if is_end { slots_max } else { last - 1 };
        // What stands before this slot stays as it was, but for what left.
        let mut base: ?u64 = .none;
        if let .some(old) := from {
            while old_row < old.frame.count limit iterations old.frame.count {
                let old_slot := u64.(old.frame.slots[old_row]);
                if old_slot > slot {
                    break;
                }
                if old.marks[old_row] != 0 {
                    if removed_next == old_slot + 1 {
                        let step := removed.unsigned();
                        removed_next = if step == 0 { 0 } else { removed_next + step };
                    } else if old_slot == slot {
                        base = .some(old_row);
                    } else if not row_copy(old, old_row, into, marks, LANES) {
                        return false;
                    }
                }
                old_row += 1;
            }
        }
        if is_end {
            break;
        }
        if into.count == into.slots.count {
            return false;
        }
        let header := reader.unsigned();
        let is_new := (header & IS_NEW) != 0;
        let has_relation := (header & HAS_RELATION) != 0;
        let mask := header >> MASK_SHIFT;
        if (not is_new and base is .none) or (is_new and not has_relation) {
            return false;
        }
        let row := into.count;
        into.count += 1;
        into.slots[row] = convert.exact(u32, slot);
        let now := into.lanes[row * LANES .. (row + 1) * LANES];
        let mut old_lanes: Slice(*s64) = .{};
        let mut known: u64 = 0;
        if is_new {
            into.generations[row] = convert.truncate(u32, reader.bounded(u64.(u32.maximum)));
        } else if let .some(old) := from and let .some(old_at) := base {
            into.generations[row] = old.frame.generations[old_at];
            marks[row] = old.marks[old_at];
            old_lanes = old.frame.lanes[old_at * LANES .. (old_at + 1) * LANES];
            known = MASKS[old.marks[old_at] - 1];
        }
        if has_relation {
            let .some(relation) := Relation.from_value(reader.byte()) else {
                return false;
            };
            marks[row] = mark_of(relation);
        }
        let seen := MASKS[marks[row] - 1];
        if reader.is_broken or (mask & ~seen) != 0 {
            return false;
        }
        unroll for (index, column) in COLUMNS |> iter.enumerate() {
            let bit: u64 = 1 << index;
            let range := column.start .. column.start + column.count;
            let is_known := (known & seen & bit) != 0;
            if (mask & bit) != 0 {
                lanes.delta_read(reader, if is_known { old_lanes[range] } else { .{} }, now[range]);
                if lanes.read(column.field.type, now[range], column.sent.step) is .none {
                    return false;
                }
            } else if is_known {
                memory.copy(now[range], old_lanes[range]);
            } else {
                memory.fill(now[range], 0);
            }
        }
    }
    // Something left that was never there.
    return removed_next == 0 and not removed.is_broken and reader.finish();
};

const row_copy := fn(old: Seen, old_row: u64, into: *mut Frame, marks: Slice(*mut u8), lanes_count: u64) -> b8 {
    let row := into.count;
    if row == into.slots.count {
        return false;
    }
    into.count += 1;
    into.slots[row] = old.frame.slots[old_row];
    into.generations[row] = old.frame.generations[old_row];
    marks[row] = old.marks[old_row];
    memory.copy(
        into.lanes[row * lanes_count .. (row + 1) * lanes_count],
        old.frame.lanes[old_row * lanes_count .. (old_row + 1) * lanes_count],
    );
    return true;
};

/// Writes the columns of `row` that its mark shows onto an entity: all of them, or only those that are blended or are
/// not. A column the client may not see goes back to what the entity's struct has by default.
pub const row_apply := fn(
    seen: *Seen,
    row: u64,
    into: world.Row(*mut world.World($E)),
    which: enum u8 { all; blended; other; },
) {
    const LANES := lanes_of(E);
    const MASKS: u64[3] = .{ mask_of(E, .other), mask_of(E, .ally), mask_of(E, .owner) };
    let mask := MASKS[seen.marks[row] - 1];
    let values := seen.frame.lanes[row * LANES .. (row + 1) * LANES];
    unroll for (index, column) in columns_of(E) |> iter.enumerate() {
        if which == .all or (which == .blended) == column.sent.is_blended {
            let range := column.start .. column.start + column.count;
            if (mask & (1 << index)) == 0 {
                *into.at(column.field) = meta.field_default(column.field).or(meta.default(column.field.type));
            } else if let .some(value) := lanes.read(column.field.type, values[range], column.sent.step) {
                *into.at(column.field) = value;
            }
        }
    }
};

/// Writes the blended columns between two rows of one entity.
pub const row_blend := fn(
    from: *Seen,
    from_row: u64,
    to: *Seen,
    to_row: u64,
    share: f32,
    into: world.Row(*mut world.World($E)),
) {
    const LANES := lanes_of(E);
    const MASKS: u64[3] = .{ mask_of(E, .other), mask_of(E, .ally), mask_of(E, .owner) };
    let mask := MASKS[from.marks[from_row] - 1] & MASKS[to.marks[to_row] - 1];
    unroll for (index, column) in columns_of(E) |> iter.enumerate() {
        if column.sent.is_blended and (mask & (1 << index)) != 0 {
            let first := from_row * LANES + column.start;
            let second := to_row * LANES + column.start;
            let start := from.frame.lanes[first .. first + column.count];
            let end := to.frame.lanes[second .. second + column.count];
            if let .some(before) := lanes.read(column.field.type, start, column.sent.step)
                and let .some(after) := lanes.read(column.field.type, end, column.sent.step) {
                    *into.at(column.field) = lanes.blend(&before, &after, share);
                }
        }
    }
};

/// The first column in which an entity is not what `row` says, `.none` when they agree. A float with a step may be one
/// step off, since the host sent it rounded.
pub const row_difference := fn(seen: *Seen, row: u64, entity: *$E) -> ?u64 {
    const LANES := lanes_of(E);
    const MASKS: u64[3] = .{ mask_of(E, .other), mask_of(E, .ally), mask_of(E, .owner) };
    let mask := MASKS[seen.marks[row] - 1];
    let values := seen.frame.lanes[row * LANES .. (row + 1) * LANES];
    let mut mine: s64[LANES] = .{};
    unroll for (index, column) in columns_of(E) |> iter.enumerate() {
        if (mask & (1 << index)) != 0 {
            let range := column.start .. column.start + column.count;
            let part := meta.field_get(*entity, column.field);
            lanes.write(mine[range], &part, column.sent.step);
            let slack: u64 = if column.sent.step > 0.0 { 1 } else { 0 };
            for lane in range {
                // Folded to 0, 1, 1, 2, 2: the size without the sign.
                let apart := (wire.signed_fold(mine[lane] -% values[lane]) +% 1) >> 1;
                if apart > slack and not turns_agree(column.field.type, values[range], mine[range]) {
                    return .some(index);
                }
            }
        }
    }
    return .none;
};

/// Two turns that are nearly one may leave out a different part and so look far apart as numbers.
const turns_agree := fn(T: type, left: Slice(*s64), right: Slice(*s64)) -> b8 {
    if T != math.Quaternion {
        return false;
    }
    let .some(first) := lanes.read(math.Quaternion, left, 0.0) else {
        return false;
    };
    let .some(second) := lanes.read(math.Quaternion, right, 0.0) else {
        return false;
    };
    return math.abs(math.dot(first.lanes, second.lanes)) > 0.99999;
};
