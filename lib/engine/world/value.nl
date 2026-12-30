//! Any plain value read through reflection: its digest, whether two are the same, the handles in it, and an edit
//! carried from one onto another. What a world saves, compares and restores itself with, R-225.
//!
//! Floats go by their bits, so `-0.0` and `0.0` differ and a NaN is itself, in one canonical form. Text goes by its
//! content and never by its address.
scope value;

const flags := scope "std/flags";
const handle := scope "std/handle";
const hash := scope "std/hash";
const list := scope "std/list";
const live := scope "std/live";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";

/// The bits every NaN is hashed as, so one computed on another machine gives the same digest.
const NAN_BITS: u64 = 0x7FF8000000000000;

/// What `is_plain` refuses, for a message.
pub const NOT_PLAIN: String =
    "a pointer, a slice, a growing container, a `b1` or a handle of this run alone, such as a `live.Object`";

/// Whether a value of `T` is all there is to it: no pointer, no container that grows, no function and no `b1`, which
/// has no address. `String` is the one exception, since nothing writes through one. A `list.Fixed` and a
/// `text.Fixed` are what they hold: how often one changed, was full or once held more tells no two apart.
///
/// A name that the running program alone gives a meaning is refused too, although it is a plain number: loaded by the
/// next run, it is nothing or something else. That is a `live.Object` and each type that says so of itself:
///
/// ```nya
/// pub const Voice.IS_OF_ONE_RUN: b8 = true;
/// ```
///
/// A `handle.Handle` is let through: a stale one is found out. A scene takes only those into its own world.
pub const is_plain := fn(T: type) -> b8 {
    return is_made_plain(T, false);
};

/// `is_plain`, and a type that is `IS_OF_ONE_RUN` as well: for a copy that goes back into the run it was taken in. A
/// `live.Object` is refused here too, since each copy of it would be closed.
pub const is_plain_in_run := fn(T: type) -> b8 {
    return is_made_plain(T, true);
};

const is_made_plain := fn(T: type, is_in_run: b8) -> b8
limit depth 64
{
    if T == String {
        return true;
    }
    if T == b1 or T == live.Object or meta.generic(T) == Slice {
        return false;
    }
    if not is_in_run and meta.is_attached(T, "IS_OF_ONE_RUN") {
        return false;
    }
    if meta.generic(T) == list.Fixed {
        return is_made_plain(meta.argument_types(T)[0], is_in_run);
    }
    return switch meta.kind(T) {
        case .integer, .float, .boolean, .vector, .enum: { true };
        case .struct, .tuple: {
            let mut plain := true;
            unroll for field in meta.fields(T) {
                plain = plain and is_made_plain(field.type, is_in_run);
            }
            plain
        };
        case .union: {
            let mut plain := true;
            unroll for variant in meta.variants(T) {
                plain = plain and (variant.type == void or is_made_plain(variant.type, is_in_run));
            }
            plain
        };
        case .array, .distinct: { is_made_plain(meta.part_types(T)[0], is_in_run) };
        case _: { false };
    };
};

pub const digest := fn(hasher: *mut hash.Hasher, item: *$T)
requires is_plain_in_run(T)
limit depth 64
{
    if T == String {
        hasher.write_word(item.count);
        hasher.write(item.bytes());
        return;
    } else if meta.generic(T) == text.Fixed {
        let words := item.view();
        digest(hasher, &words);
        return;
    } else if meta.generic(T) == list.Fixed {
        hasher.write_word(item.count);
        for part in item.view() {
            digest(hasher, part);
        }
        return;
    }
    switch meta.kind(T) {
        case .integer: {
            hasher.write_word(convert.truncate(u64, *item));
            if T.bits > 64 {
                hasher.write_word(convert.truncate(u64, *item >> 64));
            }
        };
        case .boolean: { hasher.write_word(if *item { 1 } else { 0 }); };
        case .float: { hasher.write_word(float_bits(*item)); };
        case .enum: { hasher.write_word(convert.truncate(u64, meta.enum_value(*item))); };
        case .vector, .array: {
            for index in 0 .. T.count {
                let part := (*item)[index];
                digest(hasher, &part);
            }
        };
        case .struct, .tuple: {
            unroll for field in meta.fields(T) {
                let part := meta.field_get(*item, field);
                digest(hasher, &part);
            }
        };
        case .union: {
            hasher.write_word(convert.truncate(u64, meta.enum_value(meta.variant(*item))));
            unroll for variant in meta.variants(T) {
                if variant.type != void {
                    if let .some(payload) := meta.variant_get(item, variant) {
                        digest(hasher, payload);
                    }
                }
            }
        };
        case .distinct: {
            let base := meta.part_types(T)[0].(*item);
            digest(hasher, &base);
        };
        case _: {};
    }
};

const float_bits := fn(item: $F) -> u64
requires F: Float
{
    return if item != item { NAN_BITS } else { convert.bits(convert.round_nearest(f64, item)) };
};

/// Whether two values are the same to the bit, by the rules of `digest`.
pub const is_same := fn(left: *$T, right: *T) -> b8
requires is_plain_in_run(T)
limit depth 64
{
    if T == String or meta.generic(T) == text.Fixed {
        return *left == *right;
    } else if meta.generic(T) == list.Fixed {
        let mut same := left.count == right.count;
        for index in 0 .. math.min(left.count, right.count) {
            same = same and is_same(&left.view()[index], &right.view()[index]);
        }
        return same;
    }
    return switch meta.kind(T) {
        case .float: { float_bits(*left) == float_bits(*right) };
        case .vector, .array: {
            let mut same := true;
            for index in 0 .. T.count {
                let part_left := (*left)[index];
                let part_right := (*right)[index];
                same = same and is_same(&part_left, &part_right);
            }
            same
        };
        case .struct, .tuple: {
            let mut same := true;
            unroll for field in meta.fields(T) {
                let part_left := meta.field_get(*left, field);
                let part_right := meta.field_get(*right, field);
                same = same and is_same(&part_left, &part_right);
            }
            same
        };
        case .union: { variants_are_same(left, right) };
        case .distinct: {
            let base_left := meta.part_types(T)[0].(*left);
            let base_right := meta.part_types(T)[0].(*right);
            is_same(&base_left, &base_right)
        };
        case _: { *left == *right };
    };
};

const variants_are_same := fn(left: *$T, right: *T) -> b8
limit depth 64
{
    if meta.variant(*left) != meta.variant(*right) {
        return false;
    }
    unroll for variant in meta.variants(T) {
        if variant.type != void {
            if let .some(payload) := meta.variant_get(left, variant) {
                let .some(other) := meta.variant_get(right, variant) else {
                    return false;
                };
                return is_same(payload, other);
            }
        }
    }
    return true;
};

/// `item` with every `Handle(E)` in it put through `replace`, which is handed `state` each time. A handle it has no
/// answer for becomes `.none` where it is optional and `lost`, which reaches no entity, where it is not.
pub const handles_replace := fn(
    item: $T,
    E: type,
    state: $C,
    $replace: fn(state: C, old: handle.Handle(E)) -> ?handle.Handle(E),
    lost: handle.Handle(E),
) -> T
requires is_plain(T)
limit depth 64
{
    if T == handle.Handle(E) {
        return replace(state, item).or(lost);
    } else if T == ?handle.Handle(E) {
        return if let .some(old) := item { replace(state, old) } else { .none };
    } else if not holds_handle(T, E) {
        return item;
    }
    let mut changed := item;
    if meta.generic(T) == list.Fixed {
        for part in changed.view() {
            *part = handles_replace(*part, E, state, replace, lost);
        }
        return changed;
    }
    switch meta.kind(T) {
        case .struct, .tuple: {
            unroll for field in meta.fields(T) {
                let part := meta.field_get(item, field);
                meta.field_set(&mut changed, field, handles_replace(part, E, state, replace, lost));
            }
        };
        case .array: {
            for index in 0 .. T.count {
                changed[index] = handles_replace(item[index], E, state, replace, lost);
            }
        };
        case .union: {
            unroll for variant in meta.variants(T) {
                if variant.type != void {
                    if let .some(payload) := meta.variant_get(&item, variant) {
                        let replaced := handles_replace(*payload, E, state, replace, lost);
                        return meta.variant_make(T, variant, replaced);
                    }
                }
            }
        };
        case .distinct: {
            changed = T.(handles_replace(meta.part_types(T)[0].(item), E, state, replace, lost));
        };
        case _: {};
    }
    return changed;
};

/// Whether a handle to an `E` stands anywhere in a `T`, so a field without one is never taken apart.
pub const holds_handle := fn(T: type, E: type) -> b8
limit depth 64
{
    if T == handle.Handle(E) {
        return true;
    } else if T == String {
        return false;
    } else if meta.generic(T) == list.Fixed {
        return holds_handle(meta.argument_types(T)[0], E);
    }
    let mut holds := false;
    switch meta.kind(T) {
        case .struct, .tuple: {
            unroll for field in meta.fields(T) {
                holds = holds or holds_handle(field.type, E);
            }
        };
        case .union: {
            unroll for variant in meta.variants(T) {
                holds = holds or (variant.type != void and holds_handle(variant.type, E));
            }
        };
        case .array, .distinct: { holds = holds_handle(meta.part_types(T)[0], E); };
        case _: {};
    }
    return holds;
};

/// Why a copy cannot go back into what it was taken from.
pub const CopyError := union {
    /// Nothing was taken into it.
    empty;
    /// It was made for one with room for another number of values.
    other_capacity;
};

/// Whether a handle to anything but an `E` stands in a `T`: into another world, or another module's.
pub const holds_handle_of_other := fn(T: type, E: type) -> b8
limit depth 64
{
    if meta.generic(T) == handle.Handle {
        return T != handle.Handle(E);
    } else if T == String {
        return false;
    } else if meta.generic(T) == list.Fixed {
        return holds_handle_of_other(meta.argument_types(T)[0], E);
    }
    let mut holds := false;
    switch meta.kind(T) {
        case .struct, .tuple: {
            unroll for field in meta.fields(T) {
                holds = holds or holds_handle_of_other(field.type, E);
            }
        };
        case .union: {
            unroll for variant in meta.variants(T) {
                holds = holds or (variant.type != void and holds_handle_of_other(variant.type, E));
            }
        };
        case .array, .distinct: { holds = holds_handle_of_other(meta.part_types(T)[0], E); };
        case _: {};
    }
    return holds;
};

/// Whether an edit carries over all of a struct or none of it, since its fields mean nothing apart.
const is_whole := fn(T: type) -> b8 {
    return T == String or meta.generic(T) == list.Fixed or meta.generic(T) == text.Fixed;
};

/// Writes onto `item` what an edit from `before` to `after` changed, wherever `item` still holds what `before` did, and
/// says how many places it wrote. Structs go field by field and a set of flags value by value, so what the game has
/// changed since stays.
pub const edit_carry := fn(item: *mut $T, before: *T, after: *T) -> u32
requires is_plain(T)
limit depth 64
{
    if meta.generic(T) == flags.flags {
        // The values the edit flipped, of those the item still holds as they were.
        let carried := (*before ^ *after) & ~(*item ^ *before);
        *item = *item ^ carried;
        return if carried == T.{} { 0 } else { 1 };
    } else if meta.kind(T) is .struct and not is_whole(T) {
        let mut written: u32 = 0;
        unroll for field in meta.fields(T) {
            let mut part := meta.field_get(*item, field);
            let part_before := meta.field_get(*before, field);
            let part_after := meta.field_get(*after, field);
            let count := edit_carry(&mut part, &part_before, &part_after);
            if count > 0 {
                meta.field_set(item, field, part);
                written += count;
            }
        }
        return written;
    }
    if is_same(before, after) or not is_same(item, before) {
        return 0;
    }
    *item = *after;
    return 1;
};
