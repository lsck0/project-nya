//! A field as a fixed number of whole numbers, "lanes". Two states of an entity then differ by subtraction, a number
//! that changed little takes a byte, and a float is as precise as its tag says and no more.
scope lanes;

const convert := scope "std/convert";
const flags := scope "std/flags";
const math := scope "std/math";
const meta := scope "std/meta";
const plain := scope "std/serde/plain";
const wire := scope "std/wire";

/// Beyond this many steps a float is cut off, far outside any world and well inside what a difference can hold.
const STEPS_MAX: f64 = 1099511627776.0;
/// A turn is its three smallest parts, ten bits each, and which one is missing: about a tenth of a degree.
const TURN_BITS: u32 = 10;
const TURN_STEPS: f64 = 511.0;
/// The three smaller parts of a unit quaternion never exceed the root of a half.
const TURN_PART_MAX: f64 = 0.7071067811865476;

/// Whether a value of `T` has lanes: what a message can hold and always holds as much of. Text and lists have no fixed
/// size, a handle means nothing in another process and would tell a client of an entity it may not know, and what is
/// tagged `#secret` stays where it is. `plain.is_plain` also refuses a union with a `requires` of its own, which
/// `meta.variant_make` in `read` would trap on.
pub const has_lanes := fn(T: type) -> b8 {
    return plain.is_plain(T) and plain.plain_bytes_max(T) is .some(_);
};

/// Whether `T` or a part of it refuses some values with a `requires`. Rounded to a step, a good value may be one of
/// them.
pub const has_clause := fn(T: type) -> b8
requires has_lanes(T)
limit depth 16
{
    if meta.clause(T).count > 0 {
        return true;
    }
    return switch meta.kind(T) {
        case .vector, .array, .distinct: { has_clause(meta.part_types(T)[0]) };
        case .struct, .tuple: {
            let mut any := false;
            unroll for field in meta.fields(T) {
                any = any or has_clause(field.type);
            }
            any
        };
        case .union: {
            let mut any := false;
            unroll for variant in meta.variants(T) {
                any = any or (variant.type != void and has_clause(variant.type));
            }
            any
        };
        case _: { false };
    };
};

pub const count_of := fn(T: type) -> u64
requires has_lanes(T)
limit depth 16
{
    if T == math.Quaternion or T == char or meta.generic(T) == flags.Flags {
        return 1;
    }
    let mut count: u64 = 0;
    switch meta.kind(T) {
        case .vector, .array: { count = T.count * count_of(meta.part_types(T)[0]); };
        case .distinct: { count = count_of(meta.part_types(T)[0]); };
        case .struct, .tuple: {
            unroll for field in meta.fields(T) {
                count += count_of(field.type);
            }
        };
        case .union: {
            // Which one it is, then room for each.
            count = 1;
            unroll for variant in meta.variants(T) {
                if variant.type != void {
                    count += count_of(variant.type);
                }
            }
        };
        case _: { count = 1; };
    }
    return count;
};

/// Fills all of `out`. `step` is the smallest difference of a float that is kept, and 0 keeps every bit.
pub const write := fn(out: Slice(*mut s64), item: *$T, step: f64)
requires out.count == count_of(T)
limit depth 16
{
    if T == math.Quaternion {
        out[0] = turn_write(item);
        return;
    } else if meta.generic(T) == flags.Flags {
        out[0] = convert.truncate(s64, item.word);
        return;
    } else if T == char {
        out[0] = s64.(item.value());
        return;
    }
    switch meta.kind(T) {
        case .integer: { out[0] = convert.truncate(s64, *item); };
        case .boolean: { out[0] = if *item { 1 } else { 0 }; };
        case .enum: { out[0] = convert.truncate(s64, meta.enum_value(*item)); };
        case .float: { out[0] = float_write(convert.round_nearest(f64, *item), step); };
        case .vector, .array: {
            const EACH := count_of(meta.part_types(T)[0]);
            for index in 0 .. T.count {
                let part := (*item)[index];
                write(out[index * EACH .. (index + 1) * EACH], &part, step);
            }
        };
        case .distinct: {
            let base := meta.part_types(T)[0].(*item);
            write(out, &base, step);
        };
        case .struct, .tuple: {
            let mut at: u64 = 0;
            unroll for field in meta.fields(T) {
                const EACH := count_of(field.type);
                let part := meta.field_get(*item, field);
                write(out[at .. at + EACH], &part, step);
                at += EACH;
            }
        };
        case .union: {
            for lane in out {
                *lane = 0;
            }
            out[0] = convert.truncate(s64, meta.enum_value(meta.variant(*item)));
            let mut at: u64 = 1;
            unroll for variant in meta.variants(T) {
                if variant.type != void {
                    const EACH := count_of(variant.type);
                    if let .some(payload) := meta.variant_get(item, variant) {
                        write(out[at .. at + EACH], payload, step);
                    }
                    at += EACH;
                }
            }
        };
        case _: {};
    }
};

/// The value back, `.none` for lanes no value has, a `requires` of the type among the reasons: they came from another
/// machine.
pub const read := fn(T: type, lanes: Slice(*s64), step: f64) -> ?T
requires lanes.count == count_of(T)
limit depth 16
{
    if T == math.Quaternion {
        return .some(turn_read(lanes[0]));
    } else if T == char {
        return char.from(convert.checked(u32, lanes[0])?);
    } else if meta.generic(T) == flags.Flags {
        let .some(word) := convert.checked(meta.argument_types(T)[1], lanes[0]) else {
            return .none;
        };
        return if (word & ~T.all.word) == 0 { .some(.{ word }) } else { .none };
    }
    switch meta.kind(T) {
        case .integer: {
            // A `u64` went out as the `s64` of the same bits.
            if meta.size_of(T) == 8 {
                return .some(convert.truncate(T, lanes[0]));
            }
            return convert.checked(T, lanes[0]);
        };
        case .boolean: {
            return if lanes[0] == 0 or lanes[0] == 1 { .some(lanes[0] == 1) } else { .none };
        };
        case .enum: {
            let .some(number) := convert.checked(meta.part_types(T)[0], lanes[0]) else {
                return .none;
            };
            return T.from_value(number);
        };
        case .float: {
            let wide := float_read(lanes[0], step)?;
            return .some(convert.round_nearest(T, wide));
        };
        case .vector, .array: {
            const EACH := count_of(meta.part_types(T)[0]);
            let mut items := meta.unwritten(T);
            for index in 0 .. T.count {
                items[index] = read(meta.part_types(T)[0], lanes[index * EACH .. (index + 1) * EACH], step)?;
            }
            return .some(items);
        };
        case .distinct: { return convert.checked(T, read(meta.part_types(T)[0], lanes, step)?); };
        case .struct, .tuple: {
            // A struct is read as its parts first, since one that its own clause refuses would trap.
            const Read := if meta.kind(T) is .struct { convert.Parts(T) } else { T };
            let mut parts := meta.unwritten(Read);
            let mut at: u64 = 0;
            unroll for field in meta.fields(Read) {
                const EACH := count_of(field.type);
                meta.field_set(&mut parts, field, read(field.type, lanes[at .. at + EACH], step)?);
                at += EACH;
            }
            return convert.checked(T, parts);
        };
        case .union: {
            let mut at: u64 = 1;
            unroll for variant in meta.variants(T) {
                let is_it := lanes[0] == convert.truncate(s64, meta.enum_value(variant));
                if variant.type == void {
                    if is_it {
                        return .some(meta.variant_make(T, variant, .{}));
                    }
                } else {
                    const EACH := count_of(variant.type);
                    if is_it {
                        let payload := read(variant.type, lanes[at .. at + EACH], step)?;
                        return .some(meta.variant_make(T, variant, payload));
                    }
                    at += EACH;
                }
            }
            return .none;
        };
        case _: { return .none; };
    }
};

/// Between two values for a drawing: floats and turns blend, and what has nothing in between is `from`.
pub const blend := fn(from: *$T, to: *T, share: f32) -> T
limit depth 16
{
    if T == math.Quaternion {
        return from.slerp(*to, share);
    }
    let mut item := *from;
    switch meta.kind(T) {
        case .float: { item = math.lerp(*from, *to, convert.round_nearest(T, share)); };
        case .vector, .array: {
            for index in 0 .. T.count {
                let start := (*from)[index];
                let end := (*to)[index];
                item[index] = blend(&start, &end, share);
            }
        };
        case .struct: {
            // Halfway between two values may be none that a `requires` allows.
            if meta.generic(T) != flags.Flags and meta.clause(T).count == 0 {
                unroll for field in meta.fields(T) {
                    let start := meta.field_get(*from, field);
                    let end := meta.field_get(*to, field);
                    meta.field_set(&mut item, field, blend(&start, &end, share));
                }
            }
        };
        case _: {};
    }
    return item;
};

const float_write := fn(item: f64, step: f64) -> s64 {
    // A game that computed nonsense sends 0, since the other side refuses anything else.
    if not math.is_finite(item) {
        return 0;
    }
    if step == 0.0 {
        return convert.truncate(s64, convert.bits(item));
    }
    return convert.round_nearest(s64, math.clamp(item / step, -STEPS_MAX ..= STEPS_MAX));
};

const float_read := fn(lane: s64, step: f64) -> ?f64 {
    if step != 0.0 {
        let steps := convert.round_nearest(f64, lane);
        return if math.abs(steps) <= STEPS_MAX { .some(steps * step) } else { .none };
    }
    let bits := convert.truncate(u64, lane);
    let item := convert.from_bits(f64, bits);
    return if math.is_finite(item) and math.abs(item) <= f64.(f32.maximum) { .some(item) } else { .none };
};

const turn_write := fn(turn: *math.Quaternion) -> s64 {
    let unit := if math.is_finite(math.dot(turn.lanes, turn.lanes)) and math.dot(turn.lanes, turn.lanes) > 0.0 {
        turn.normalize()
    } else {
        math.Quaternion.identity
    };
    let mut largest: u64 = 0;
    for index in u64.(1) .. 4 {
        if math.abs(unit.lanes[index]) > math.abs(unit.lanes[largest]) {
            largest = index;
        }
    }
    // A turn and its negative are the same turn, so the missing part is always positive.
    let sign: f64 = if unit.lanes[largest] < 0.0 { -1.0 } else { 1.0 };
    let mut packed := largest;
    for index in u64.(0) .. 4 {
        if index != largest {
            let share := math.clamp(f64.(unit.lanes[index]) * sign / TURN_PART_MAX, -1.0 ..= 1.0);
            packed = (packed << TURN_BITS) | convert.round_nearest(u64, (share + 1.0) * TURN_STEPS);
        }
    }
    return convert.exact(s64, packed);
};

/// Any 32 bits are a turn, and more than those are cut off.
const turn_read := fn(lane: s64) -> math.Quaternion {
    let packed := convert.truncate(u64, lane) & 0xFFFFFFFF;
    let largest := packed >> (3 * TURN_BITS);
    let mut turn: math.Quaternion = .{ lanes = .{ 0, 0, 0, 0 } };
    let mut rest: f64 = 1.0;
    let mut place: u32 = 3;
    for index in u64.(0) .. 4 {
        if index != largest {
            place -= 1;
            let steps := (packed >> (place * TURN_BITS)) & 0x3FF;
            let part := (convert.round_nearest(f64, steps) / TURN_STEPS - 1.0) * TURN_PART_MAX;
            turn.lanes[index] = convert.round_nearest(f32, part);
            rest -= part * part;
        }
    }
    turn.lanes[largest] = convert.round_nearest(f32, math.sqrt(math.max(rest, 0.0)));
    return turn.normalize();
};

/// Writes how `lanes` differ from `from`, which is empty for "from nothing".
pub const delta_write := fn(out: *mut wire.Writer, from: Slice(*s64), lanes: Slice(*s64))
requires (from.count == 0 or from.count == lanes.count)
{
    for index in 0 .. lanes.count {
        out.signed(lanes[index] -% (if from.count == 0 { 0 } else { from[index] }));
    }
};

pub const delta_read := fn(reader: *mut wire.Reader, from: Slice(*s64), lanes: Slice(*mut s64))
requires (from.count == 0 or from.count == lanes.count)
{
    for index in 0 .. lanes.count {
        lanes[index] = reader.signed() +% (if from.count == 0 { 0 } else { from[index] });
    }
};
