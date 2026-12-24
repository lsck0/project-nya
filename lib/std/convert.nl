//! Conversions between numbers that may not keep the value, each named by its check or its rounding, R-031. One that
//! keeps every value is implicit and needs none of these.
scope convert;

const bits_of := scope "std/bits";
const iter := scope "std/iter";
const meta := scope "std/meta";
const .{ secret } := scope "std/text";

/// Why a text is no number, `invalid` the offset of its first wrong byte, R-234.
pub const ParseError := union {
    empty;
    invalid: u64;
    overflow;
};

/// The fields of a struct `T` as a type of its own, laid out as `T` is and without its `requires`. What comes from
/// outside is read into one, and `checked(T, parts)` makes the `T`, so no `T` stands anywhere before all of it is known
/// to be one. Where `T` is a `#secret` each field is one, so none of it shows either, R-208.
pub const Parts := fn(T: type) -> type
requires has_parts(T)
{
    let mut offsets: u64[] = .create(meta.arena());
    for field in meta.fields(T) {
        if offsets.push(field.offset) is .error(_) {
            meta.trap(.out_of_memory, "no memory is left for the layout of a struct's parts");
        }
    }
    let layout: meta.Layout = .{
        offsets = offsets.items,
        size = meta.size_of(T),
        alignment = meta.type_info(T).alignment,
    };
    return meta.struct_make(fields_kept(T), .some(layout));
};

/// The fields of `T`, with the tag on `T` that the struct made from them cannot carry itself.
const fields_kept := fn(T: type) -> Slice(*meta.FieldInfo) {
    let .some(hidden) := meta.tag_find(T, secret) else {
        return meta.fields(T);
    };
    let mut kept: meta.FieldInfo[] = .create(meta.arena());
    for field in meta.fields(T) {
        if kept.push(meta.field_tagged(*field, meta.any(&hidden))) is .error(_) {
            meta.trap(.out_of_memory, "no memory is left for the parts of a secret");
        }
    }
    return kept.items;
};

/// Not for an `@opaque` struct: its fields are its module's alone, R-133, and so is making one. Nor for one with a
/// `b1`, which has no byte offset of its own to keep, nor for `char`, whose way in is `char.from`. Nor for a union: one
/// made here is not known to number its tags as `T` does, R-170, so what reads input refuses one with a `requires`,
/// `union_help`.
pub const has_parts := fn(T: type) -> b8 {
    if T == char or meta.marks(T) |> iter.any(fn(mark) mark.name == "opaque") {
        return false;
    }
    if not (meta.kind(T) is .struct) {
        return false;
    }
    return not (meta.fields(T) |> iter.any(fn(field) field.type == b1));
};

/// Why no input is read into the union `T`, for the error at the call, and "" where nothing stands against it.
pub const union_help := fn(T: type) -> String {
    let is_asked := meta.clause(T).count > 0 or meta.marks(T) |> iter.any(fn(mark) mark.name == "niche");
    if not (meta.kind(T) is .union) or not is_asked {
        return "";
    }
    let refusing := if meta.clause(T).count > 0 { f"requires {meta.source(*meta.clause(T)[0])}" } else { "@niche" };
    let name := meta.type_info(T).name;
    let help := f"the union `{name}` has `{refusing}`, which nothing can ask of input before a `{name}` stands: read a \
        union of the same variants without it, and make the `{name}` from that with `convert.checked`";
    let .value(kept) := help.copy(meta.arena()) else {
        meta.trap(.out_of_memory, "no memory is left for the text of an error");
    };
    return kept;
};

/// `value` where `T` holds it exactly. `.none` for one out of range, for a fraction, a NaN or an infinity into an
/// integer, for one a float type would round, and for one that the `requires` or the `@niche` of a distinct type or of
/// a struct or a union refuses. That makes this the way in for input, R-154: a distinct `T` from its base, a struct
/// from its `Parts(T)`, and a union with a `requires` from a union of the same variants without one, R-240. Never
/// traps, in no build and whatever the clause does, but where the stack ends, R-240.
pub const checked := fn(T: type, value: $S) -> ?T {
    if S == T {
        return value;
    } else if meta.kind(T) is .distinct {
        let base := checked(meta.part_types(T)[0], value)?;
        return held(T, &base);
    } else if meta.kind(S) is .distinct {
        return checked(T, meta.part_types(S)[0].(value));
    } else if (meta.kind(T) is .struct or meta.kind(T) is .union) and meta.clause(T).count > 0 {
        let is_closed := meta.marks(T) |> iter.any(fn(mark) mark.name == "opaque");
        meta.check(not is_closed, .assert, "an `@opaque` type is made by its own module alone, R-133");
        // From its `Parts`, or from one written beside it with the same fields or variants and no clause. Any other
        // type is an error of `meta.value_broken`, R-240.
        return held(T, &value);
    } else if has_parts(T) {
        meta.check(S == Parts(T), .assert, "a struct is made from its `Parts` alone");
        return held(T, &value);
    } else if is_float(S) and is_float(T) {
        let near := T.nearest(value);
        // A NaN stays one, though it equals nothing.
        return if widest(S, near) == widest(T, value) or is_nan(value) { .some(near) } else { .none };
    } else if is_float(S) {
        // Saturating gives a wrong integer for what is out of range, which then differs from the value it came from.
        // Only a maximum that the float rounds up could meet a value past itself.
        let whole := T.saturated(widest(T, value));
        let is_same := is_held(Middle(T, S), whole) and widest(S, whole) == widest(T, value);
        return if is_same { .some(whole) } else { .none };
    } else if is_float(T) {
        return if is_held(T, value) { .some(T.nearest(value)) } else { .none };
    } else {
        return if is_in_range(T, value) { .some(low_bits(T, value)) } else { .none };
    }
};

/// The first entry of `T`'s clause that `value` breaks: the base of a distinct `T`, its `Parts`, or a struct or a union
/// of the same form without the clause. `.none` too where only the `@niche` of `T` refuses it.
pub const broken := fn(T: type, value: *$S) -> ?meta.Expression {
    // Without a clause only a `T` could be asked, R-240, and there is nothing to ask.
    return if meta.clause(T).count > 0 { meta.value_broken(T, value) } else { .none };
};

/// What stands at `value` as a `T`, asked where it stands: making a `T` first would trap on what this refuses.
const held := fn(T: type, value: *$S) -> ?T
requires meta.size_of(S) == meta.size_of(T) and meta.type_info(S).alignment == meta.type_info(T).alignment
{
    let is_refused := is_niche(T, value) or broken(T, value) is .some(_);
    return if is_refused { .none } else { .some(*meta.cast(*T, value)) };
};

/// Whether the bytes are those that `?T` keeps for its `.none`, R-330.
const is_niche := fn(T: type, value: *$S) -> b8 {
    if meta.marks(T) |> iter.any(fn(mark) mark.name == "niche") {
        // Read as a `?T`, the niche says so itself.
        let found := *meta.cast(*?T, value);
        return found is .none;
    }
    return false;
};

/// `base` as the distinct type over it, trapping as `T.(base)` does, R-154: with kind `predicate` where the clause
/// refuses it, and with kind `tag` where it is the niche, R-330.
const made := fn(T: type, base: $B) -> T {
    if is_niche(T, &base) {
        meta.trap(.tag, "a conversion met the value that its target keeps for `.none`");
    }
    if let .some(entry) := broken(T, &base) {
        // Shown as its base, for no `T` stands here, and not at all where `T` is a secret, R-208.
        let shown := if meta.holds_secret(T) { "<redacted>" } else { f"{base:?}" };
        meta.trap(.predicate, f"{meta.source(entry)}: {shown}");
    }
    return *meta.cast(*T, &base);
};

/// `value`, trapping with kind `overflow` where `checked` gives `.none`.
pub const exact := fn(T: type, value: $S) -> T {
    let .some(converted) := checked(T, value) else {
        meta.trap(.overflow, "a conversion met a value its target cannot hold");
    };
    return converted;
};

/// From a float, toward zero, trapping with kind `overflow` on what an integer target cannot hold. Between integers,
/// the low bits. A distinct `T` whose clause refuses the result traps with kind `predicate`, here and in the two below:
/// what comes from outside takes `checked`.
pub const truncate := fn(T: type, value: $S) -> T
requires (is_float(S) or not is_float(T))
{
    if S == T {
        return value;
    } else if meta.kind(T) is .distinct {
        return made(T, truncate(meta.part_types(T)[0], value));
    } else if meta.kind(S) is .distinct {
        return truncate(T, meta.part_types(S)[0].(value));
    } else if is_float(S) and is_float(T) {
        let near := T.nearest(value);
        let is_past := if widest(T, value) > Middle(T, S).zero {
            widest(S, near) > widest(T, value)
        } else {
            widest(S, near) < widest(T, value)
        };
        // The next float toward zero is one bit pattern down, for either sign and from an infinity too.
        return if is_past { T.from_bits(near.to_bits() - 1) } else { near };
    } else if is_float(S) {
        return T.truncated(widest(T, value));
    } else {
        return low_bits(T, value);
    }
};

/// To the nearest value, a half to the even one, trapping with kind `overflow` on what an integer target cannot hold.
/// Into a float a value past its range is an infinity.
pub const round_nearest := fn(T: type, value: $S) -> T
requires (is_float(S) or is_float(T))
{
    if S == T {
        return value;
    } else if meta.kind(T) is .distinct {
        return made(T, round_nearest(meta.part_types(T)[0], value));
    } else if meta.kind(S) is .distinct {
        return round_nearest(T, meta.part_types(S)[0].(value));
    } else if is_float(T) {
        return T.nearest(value);
    } else {
        return T.rounded(widest(T, value));
    }
};

/// Clamped to the finite range of `T`, a NaN to zero, also where `T` is the type of `value`. A fraction is cut toward
/// zero where `T` is an integer and rounded to the nearest where it is a float. Never traps but for the clause of a
/// distinct `T`, which is no range to clamp to.
pub const saturate := fn(T: type, value: $S) -> T {
    if S == T and not is_float(T) {
        return value;
    } else if meta.kind(T) is .distinct {
        return made(T, saturate(meta.part_types(T)[0], value));
    } else if meta.kind(S) is .distinct {
        return saturate(T, meta.part_types(S)[0].(value));
    } else if is_float(T) {
        let near := T.nearest(value);
        if is_nan(near) {
            return T.zero;
        }
        if widest(T, near) > widest(T, T.maximum) {
            return T.maximum;
        }
        return if widest(T, near) < widest(T, T.minimum) { T.minimum } else { near };
    } else if is_float(S) {
        return T.saturated(widest(T, value));
    } else {
        if is_in_range(T, value) {
            return low_bits(T, value);
        }
        return if value < S.zero { T.minimum } else { T.maximum };
    }
};

/// The unsigned integer of `T`'s width, for a distinct type its base's.
pub const BitsOf := fn(T: type) -> type {
    return if meta.kind(T) is .distinct { BitsOf(meta.part_types(T)[0]) } else { T.Bits };
};

/// The bits of `value` as the unsigned integer of its width. Every NaN gives the quiet one with a clear sign, R-042,
/// since processors differ in the bits of a new one. `value.to_bits()` keeps what is there.
pub const bits := fn(value: $T) -> BitsOf(T) {
    if meta.kind(T) is .distinct {
        return bits(meta.part_types(T)[0].(value));
    } else if is_float(T) {
        return if is_nan(value) { T.nan.to_bits() } else { value.to_bits() };
    } else {
        return value.to_bits();
    }
};

/// The number whose bits are `pattern`, a NaN with the bits it has there.
pub const from_bits := fn(T: type, pattern: BitsOf(T)) -> T {
    if meta.kind(T) is .distinct {
        return made(T, from_bits(meta.part_types(T)[0], pattern));
    } else {
        return T.from_bits(pattern);
    }
};

// What a type offers beside its shape, `T.wrapped`, is out of reach in a body its shape checks, so the bodies here are
// checked per instance, R-084.

const is_float := fn(T: type) -> b8 {
    if meta.kind(T) is .distinct {
        return is_float(meta.part_types(T)[0]);
    }
    return T == f16 or T == f32 or T == f64;
};

/// The float in which a conversion between the two types compares and rounds: it holds every value of the float among
/// them. An `f16` has no comparison of its own, R-199. Between the types a shader has it is an `f32`, since a shader
/// has no `f64`, R-091, and the results are the same, but on a device that takes subnormals for zero, R-095: there
/// `checked` makes a 0 of one, where a processor gives `.none`.
const Middle := fn(T: type, S: type) -> type {
    return if is_of_shaders(T) and is_of_shaders(S) { f32 } else { f64 };
};

const is_of_shaders := fn(T: type) -> b8 {
    return T == f16 or T == f32 or T == u32 or T == s32;
};

/// `value` in the `Middle` of its type and `Other`.
const widest := fn(Other: type, value: $S) -> Middle(Other, S) {
    return Middle(Other, S).nearest(value);
};

/// Asked of the bits, since a shader's compiler may take it that no value is a NaN.
const is_nan := fn(value: $F) -> b8 {
    let wide := widest(F, value);
    let magnitude := wide.to_bits() & (Middle(F, F).Bits.maximum >> 1);
    return magnitude > Middle(F, F).infinity.to_bits();
};

/// The low bits of an integer. Between two of one width they need no 128 bits, which a shader has not.
const low_bits := fn(T: type, value: $S) -> T {
    return if S.bits == T.bits { T.from_bits(value.to_bits()) } else { T.wrapped(value.extended()) };
};

/// Sign-extended to 128 bits, two numbers of one sign keep their order, and in one width they do as they are.
const is_in_range := fn(T: type, value: $S) -> b8 {
    if S.bits == T.bits {
        return if value < S.zero { T.minimum < T.zero } else { value.to_bits() <= T.maximum.to_bits() };
    } else if value < S.zero {
        return T.minimum < T.zero and value.extended() >= T.minimum.extended();
    } else {
        return value.extended() <= T.maximum.extended();
    }
};

/// Whether `F` holds the integer: its digits from the first set bit to the last fit the significand, and only `f16`
/// ends before the integers do.
const is_held := fn(F: type, whole: $I) -> b8 {
    const Magnitude := if I.bits < 32 { u32 } else { I.Bits };
    if F.significand_bits >= I.bits {
        return true;
    }
    let magnitude: Magnitude = if whole < I.zero { I.Bits.zero -% whole.to_bits() } else { whole.to_bits() };
    if magnitude == 0 {
        return true;
    }
    if F == f16 and magnitude > 65504 {
        return false;
    }
    return (magnitude >> bits_of.trailing_zeros(magnitude)) >> F.significand_bits == 0;
};
