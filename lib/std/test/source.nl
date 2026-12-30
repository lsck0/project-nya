//! Where every drawn value comes from: one sequence of choices, R-166. A seed, a fuzzer's input or an earlier sequence
//! gives the choices, and the sequence is what shrinks, so a type says only how it is drawn, never how it shrinks.
scope source;

const arena := scope "std/arena";
const bits := scope "std/bits";
const convert := scope "std/convert";
const iter := scope "std/iter";
const list := scope "std/list";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";

/// Past this many a value is taken to have no end, and the draw is rejected, but for a simulation, whose run may be long.
pub const CHOICES_MAX: u64 = 65536;

/// How often a value that breaks its type's own clause is drawn again before the whole case is rejected.
const REDRAWS_MAX: u32 = 32;

/// A drawn slice, string or list has at most this many elements.
pub const ELEMENTS_MAX: u64 = 64;

pub const Choice := struct {
    value: u64;
    /// The largest it could have been, so that every sequence can be walked.
    most: u64;
};

const Origin := union {
    /// The state of a splitmix generator.
    seed: u64;
    bytes: Slice(*u8);
    choices: Slice(*Choice);
};

pub const Source := struct {
    origin: Origin;
    /// How many bytes or choices of the origin are used.
    position: u64 = 0;
    /// Every choice made so far, which is what replays and shrinks.
    taken: Choice[];
    /// The clause no value was found for. The case is then no case at all.
    rejected_by: ?String = .none;
    /// How many choices there may be.
    choices_max: u64 = CHOICES_MAX;
    /// `choices_max` holds whatever draws, as in a shrinker that made room for so many and no more.
    is_limit_fixed: b8 = false;
    /// Where drawn slices and strings stand.
    memory: *mut arena.Arena;
};

/// The attached function a type draws its own values with, in place of the one made from its fields. An `@opaque` type
/// needs one, beside its declaration, since only its own module can make it:
///
/// ```nya
/// pub const Ticket.arbitrary := fn(source: *mut testing.Source) -> Ticket {
///     return Ticket.create(source.within(1 ..= SEATS_MAX));
/// };
/// ```
///
/// For another library's type without one, a test takes what its constructor takes and makes the value itself.
pub const Arbitrary := struct {};
pub const Arbitrary.arbitrary: fn(source: *mut Source) -> Self;

pub const Source.from_seed := fn(seed: u64, memory: *mut arena.Arena) -> Source {
    return .{ origin = .seed(seed), taken = list.DynamicArray(Choice).create(memory), memory };
};

pub const Source.from_bytes := fn(bytes: Slice(*u8), memory: *mut arena.Arena) -> Source {
    return .{ origin = .bytes(bytes), taken = list.DynamicArray(Choice).create(memory), memory };
};

/// Past the last choice every draw is 0, the simplest value of whatever is drawn.
pub const Source.from_choices := fn(choices: Slice(*Choice), memory: *mut arena.Arena) -> Source {
    return .{ origin = .choices(choices), taken = list.DynamicArray(Choice).create(memory), memory };
};

/// One round of splitmix64, which turns neighbouring numbers into unrelated ones.
pub const mix := fn(value: u64) -> u64 {
    let mut mixed := value;
    mixed = (mixed ^ (mixed >> 30)) *% 0xBF58476D1CE4E5B9;
    mixed = (mixed ^ (mixed >> 27)) *% 0x94D049BB133111EB;
    return mixed ^ (mixed >> 31);
};

pub const GOLDEN: u64 = 0x9E3779B97F4A7C15;

/// A simulation makes a choice at each crossing a fault can strike, so its run ends with its steps and never for their
/// number.
pub const Source.limit_lift := fn(source: *mut Source) {
    if not source.is_limit_fixed {
        source.choices_max = u64.maximum;
    }
};

/// The one primitive. Every other draw is made of these.
pub const Source.draw_bits := fn(source: *mut Source, count: u8) -> u64
requires count <= 64
{
    return if count == 0 { 0 } else { source.choose(u64.maximum >> (64 - count)) };
};

/// A number from 0 to `most`, each as often as any other but for the rounding of one part in 2 to the 64 over `most`, so
/// that a fault strikes as often as its weight says and no draw is ever thrown away. A fuzzer's bytes give fewer bits,
/// and more of them than `most` needs keep 0 the simplest.
const Source.choose := fn(source: *mut Source, most: u64) -> u64 {
    if most == 0 {
        return 0;
    }
    if source.taken.items.count >= source.choices_max {
        source.reject(f"a case draws at most {source.choices_max} choices");
        return 0;
    }
    let mut value: u64 = 0;
    switch &mut source.origin {
        case .seed(state): {
            *state = *state +% GOLDEN;
            value = scaled(mix(*state), 64, most);
        };
        case .bytes(bytes): {
            let count := (64 - bits.leading_zeros(most) + 7) / 8;
            let mut drawn: u64 = 0;
            for index in 0 .. count {
                if source.position < bytes.count {
                    drawn |= u64.(bytes[source.position]) << (index * 8);
                    source.position += 1;
                }
            }
            value = scaled(drawn, count * 8, most);
        };
        case .choices(choices): {
            if source.position < choices.count {
                value = math.min(choices[source.position].value, most);
                source.position += 1;
            }
        };
    }
    if source.taken.push(.{ value, most }) is .error(_) {
        source.reject("the memory for a case's choices is used up");
    }
    return value;
};

/// `drawn`, a number of `count` bits, as one from 0 to `most`: the high half of their product.
const scaled := fn(drawn: u64, count: u64, most: u64) -> u64 {
    return convert.truncate(u64, (u128.(drawn) * (u128.(most) + 1)) >> count);
};

/// Makes the running case none at all. `clause` says what no value was found for; the first one is kept.
pub const Source.reject := fn(source: *mut Source, clause: String) {
    if source.rejected_by is .none {
        source.rejected_by = .some(clause);
    }
};

/// A whole number from the range, its start the simplest.
pub const Source.within := fn(source: *mut Source, range: RangeInclusive($T)) -> T
requires T: Integer and range.start <= range.end
{
    let start := convert.truncate(u64, range.start);
    let span := convert.truncate(u64, range.end) -% start;
    return convert.truncate(T, start +% source.choose(span));
};

pub const Source.within := fn(source: *mut Source, range: Range($T)) -> T
requires T: Integer and range.start < range.end
{
    return source.within(range.start ..= range.end - 1);
};

/// At least `0.0` and below `1.0`.
pub const Source.fraction := fn(source: *mut Source) -> f64 {
    return convert.exact(f64, source.draw_bits(53)) / 9007199254740992.0;
};

/// True `percent` times in a hundred; the simplest is false.
pub const Source.chance := fn(source: *mut Source, percent: u32) -> b8
requires percent <= 100
{
    return source.within(0 ..= 99) >= 100 - percent;
};

pub const Source.pick := fn(source: *mut Source, items: Slice(*$T)) -> *T
requires items.count > 0
{
    return items[source.within(0 .. items.count)];
};

/// What one draw of a value came to.
const Drawn := union(T: type) {
    value: T;
    /// The entry of the type's own clause it does not meet. Another draw may.
    broken: String;
    /// The source rejected the case.
    rejected;
};

/// Any value of `T`, made from the parts of the type. `.none` once the case is rejected.
///
/// A number of 16 bits or less takes exactly its own bits, so that `std/test` can walk every value of a small type. A
/// wider one is small, near a bound or anything, in equal shares, since faults sit at bounds.
pub const Source.any := fn(source: *mut Source, T: type) -> ?T {
    let start := source.taken.items.count;
    let mut clause: String = "";
    for _ in 0 .. REDRAWS_MAX {
        // The choices of a value that was thrown away go too, so that a replay draws the kept one at once.
        source.taken.truncate(start);
        switch source.drawn(T) {
            case .value(value): { return .some(value); };
            case .rejected: { return .none; };
            case .broken(entry): { clause = entry; };
        }
        if source.origin is .choices(_) {
            // Only a shrunk sequence gets here, and it is another case than the one it came from.
            break;
        }
    }
    source.reject(f"no value of {meta.type_info(T).name} meets `{clause}`");
    return .none;
};

const Source.drawn := fn(source: *mut Source, T: type) -> Drawn(T)
requires T: Arbitrary
{
    return .value(T.arbitrary(source));
};

const Source.drawn := fn(source: *mut Source, T: type) -> Drawn(T) {
    if T == String {
        return if let .some(written) := source.string_draw() { .value(written) } else { .rejected };
    } else if meta.kind(T) is .struct {
        let .some(parts) := source.parts_draw(T) else {
            return .rejected;
        };
        return made(T, &parts);
    } else if meta.kind(T) is .distinct {
        let .some(base) := source.base_draw(T, meta.part_types(T)[0]) else {
            return .rejected;
        };
        return made(T, &base);
    } else if convert.union_help(T) != "" {
        meta.fail_at_value(
            meta.type_info(T).name,
            f"{convert.union_help(T)}, or attach `arbitrary`, the shape `testing.Arbitrary`",
        );
    } else {
        let .some(value) := source.unchecked(T) else {
            return .rejected;
        };
        return if let .some(entry) := meta.value_broken(T, &value) {
            .broken(meta.source(entry))
        } else {
            .value(value)
        };
    }
};

/// The `T` of these parts or this base. None is made before its clause is known to hold, since that would trap.
const made := fn(T: type, from: *$S) -> Drawn(T) {
    if S == T {
        return .value(*from);
    }
    if let .some(value) := convert.checked(T, *from) {
        return .value(value);
    }
    let entry := convert.broken(T, from);
    return .broken(if let .some(broken) := entry { meta.source(broken) } else { "@niche" });
};

/// What a struct is drawn into. One with a `b1` has no `Parts`, and is written field by field if it has no clause.
const Drawing := fn(T: type) -> type {
    let name := meta.type_info(T).name;
    if meta.marks(T) |> iter.any(fn(mark) mark.name == "opaque") {
        meta.fail_at_value(
            name,
            f"`{name}` is `@opaque`, so no test draws its fields. Attach `{name}.arbitrary`, the shape \
                `testing.Arbitrary`, in the scope that declares it, or let the test take what a constructor of \
                `{name}` takes and call it",
        );
    }
    if convert.has_parts(T) {
        return convert.Parts(T);
    }
    if meta.clause(T).count > 0 or meta.marks(T) |> iter.any(fn(mark) mark.name == "niche") {
        meta.fail_at_value(
            name,
            f"`{name}` has a `b1` and a `requires` or a `@niche`, so no test draws its fields: attach \
                `{name}.arbitrary`, the shape `testing.Arbitrary`",
        );
    }
    return T;
};

const Source.parts_draw := fn(source: *mut Source, T: type) -> ?Drawing(T) {
    let mut parts := meta.unwritten(Drawing(T));
    unroll for field in meta.fields(Drawing(T)) {
        let bounds := bounds_of(meta.clause(T), field, &parts);
        meta.field_set(&mut parts, field, source.bounded(field.type, bounds)?);
    }
    return .some(parts);
};

/// A value of a type that is neither a struct nor distinct. Its parts meet their clauses.
const Source.unchecked := fn(source: *mut Source, T: type) -> ?T {
    if T == char {
        return .some(source.character_draw());
    }
    switch meta.kind(T) {
        case .integer: {
            return .some(source.integer_draw(T));
        };
        case .float: {
            return .some(source.float_draw(T));
        };
        case .boolean: {
            return .some(source.draw_bits(1) == 1);
        };
        case .enum: {
            return .some(*source.pick(meta.values(T)));
        };
        case .tuple: {
            let mut value := meta.unwritten(T);
            unroll for field in meta.fields(T) {
                meta.field_set(&mut value, field, source.any(field.type)?);
            }
            return .some(value);
        };
        case .union: {
            let variants := meta.variants(T);
            let chosen := source.within(0 .. variants.count);
            let mut index: u64 = 0;
            unroll for variant in variants {
                if index == chosen {
                    return .some(meta.variant_make(T, variant, source.any(variant.type)?));
                }
                index += 1;
            }
            unreachable("the index drawn is one of the variants");
        };
        case .array(array): {
            let mut value := meta.unwritten(T);
            for index in 0 .. array.count {
                value[index] = source.any(array.element)?;
            }
            return .some(value);
        };
        case .slice(slice): {
            let items := source.slice_draw(slice.element)?;
            return .some(items);
        };
        case .pointer(pointer): {
            let one := source.slice_of(pointer.target, 1)?;
            return .some(&mut one[0]);
        };
        case _: {
            meta.check(false, .predicate, f"{T} has no values to draw; attach `arbitrary`, the shape `Arbitrary`");
        };
    }
    return .none;
};

const Source.integer_draw := fn(source: *mut Source, T: type) -> T
requires T: Integer
{
    let bits_count := meta.size_of(T) * 8;
    if bits_count <= 16 {
        return source.signed_from(T, source.draw_bits(convert.exact(u8, bits_count)));
    }
    switch source.draw_bits(2) {
        case 0: {
            return source.signed_from(T, source.draw_bits(8));
        };
        case 1: {
            // Within 8 of the largest or the smallest, or of a power of two.
            let near := source.draw_bits(3);
            let edge := switch source.draw_bits(2) {
                case 0: { convert.truncate(u64, T.maximum) -% near };
                case 1: { convert.truncate(u64, T.minimum) +% near };
                case 2: { (1 << source.within(0 .. bits_count)) +% near };
                case _: { (1 << source.within(0 .. bits_count)) -% near };
            };
            return convert.truncate(T, edge);
        };
        case _: {
            return source.signed_from(T, source.draw_bits(convert.exact(u8, bits_count)));
        };
    }
};

/// 0, -1, 1, -2, 2 for a signed type, so that small choices are small numbers of either sign.
const Source.signed_from := fn(_: *mut Source, T: type, drawn: u64) -> T
requires T: Integer
{
    if T.minimum == 0 {
        return convert.truncate(T, drawn);
    }
    let half := drawn >> 1;
    return convert.truncate(T, if (drawn & 1) == 1 { ~half } else { half });
};

const Source.float_draw := fn(source: *mut Source, T: type) -> T
requires T: Float
{
    const SPECIAL: T[_] = .{ 0.0, -0.0, 1.0, -1.0, 0.5, T.infinity, -T.infinity, T.nan, T.maximum, T.minimum_positive };
    switch source.draw_bits(2) {
        case 0: {
            return convert.round_nearest(T, source.signed_from(s64, source.draw_bits(12)));
        };
        case 1: {
            return *source.pick(SPECIAL[..]);
        };
        case 2: {
            return convert.round_nearest(T, (source.fraction() - 0.5) * 2000000.0);
        };
        case _: {
            return T.from_bits(convert.truncate(T.Bits, source.draw_bits(meta.size_of(T) * 8)));
        };
    }
};

const Source.character_draw := fn(source: *mut Source) -> char {
    // Two draws in four are printable ASCII; the rest are controls, quotes and what needs more than one byte.
    const SPECIAL: char[_] = .{
        '\0',
        '\n',
        '\r',
        '\t',
        '"',
        '\\',
        '\'',
        ' ',
        '\u{7F}',
        '\u{E9}',
        '\u{2028}',
        '\u{FEFF}',
    };
    switch source.draw_bits(2) {
        case 0: {
            return char.('a' + source.within(0 ..= 25));
        };
        case 1: {
            return char.(source.within(' ' ..= '~'));
        };
        case 2: {
            return *source.pick(SPECIAL[..]);
        };
        case _: {
            // The surrogates, 0xD800 to 0xDFFF, are no characters, so the numbers past them move down over the gap.
            let number := source.within(u32.(0) ..= 0x10F7FF);
            return char.(if number >= 0xD800 { number + 0x800 } else { number });
        };
    }
};

const CONTINUES_PERCENT: Slice(*u32) = .{ 50, 80, 97 };

/// Each element after a bit that says there is one, so that a shrinker drops an element by dropping its choices.
const Source.count_draw := fn(source: *mut Source) -> u64 {
    let mut count: u64 = 0;
    let continues_percent := *source.pick(CONTINUES_PERCENT);
    while count < ELEMENTS_MAX and source.chance(continues_percent) limit iterations ELEMENTS_MAX {
        count += 1;
    }
    return count;
};

const Source.slice_of := fn(source: *mut Source, Element: type, count: u64) -> ?Slice(*mut Element) {
    let .value(items) := source.memory.push_uninitialized(Element, count) else {
        source.reject("the memory for a case's values is used up");
        return .none;
    };
    for index in 0 .. count {
        items[index] = source.any(Element)?;
    }
    return .some(items);
};

const Source.slice_draw := fn(source: *mut Source, Element: type) -> ?Slice(*mut Element) {
    return source.slice_of(Element, source.count_draw());
};

const Source.string_draw := fn(source: *mut Source) -> ?String {
    let characters := source.slice_draw(char)?;
    let mut written := text.Buffer.create(source.memory);
    for character in characters {
        if written.write(*character) is .error(_) {
            source.reject("the memory for a case's values is used up");
            return .none;
        }
    }
    return .some(written.view());
};

/// What a draw is narrowed to, R-371: the comparisons of a clause that hold this value against a constant or a value
/// drawn before it.
pub const Bounds := struct(T: type) {
    minimum: ?T = .none;
    maximum: ?T = .none;
};

/// A value inside `bounds`. Only whole numbers are narrowed; every other type rejects what its clause refuses.
pub const Source.bounded := fn(source: *mut Source, T: type, bounds: Bounds(T)) -> ?T {
    if meta.kind(T) is .integer and (bounds.minimum is .some(_) or bounds.maximum is .some(_)) {
        let minimum := bounds.minimum.or(T.minimum);
        let maximum := bounds.maximum.or(T.maximum);
        if minimum > maximum {
            source.reject(f"a clause leaves nothing between {minimum} and {maximum}");
            return .none;
        }
        return .some(source.within(minimum ..= maximum));
    }
    return source.any(T);
};

const Source.base_draw := fn(source: *mut Source, T: type, Base: type) -> ?Base {
    let mut bounds: Bounds(Base) = .{};
    unroll for entry in meta.clause(T) {
        if meta.kind(Base) is .integer and entry.operator != .none {
            if entry.left.names.count == 1 and entry.left.names[0] == "value" and entry.right.names.count == 0 {
                bounds.narrow(entry.operator, meta.constant(Base, entry.right));
            } else if entry.right.names.count == 1 and entry.right.names[0] == "value" and entry.left.names.count == 0 {
                bounds.narrow(flipped(entry.operator), meta.constant(Base, entry.left));
            }
        }
    }
    return source.bounded(Base, bounds);
};

/// The bounds `clause` sets on one field of a struct's parts, or one parameter of a tuple of them, the ones before it
/// already drawn into `partial`.
pub const bounds_of := fn(
    $clause: Slice(*meta.Expression),
    $field: meta.FieldInfo,
    partial: *$P,
) -> Bounds(field.type) {
    let mut bounds: Bounds(field.type) = .{};
    unroll for entry in clause {
        if meta.kind(field.type) is .integer and entry.operator != .none {
            if meta.is_name(entry.left, field.name) {
                if let .some(other) := side_value(field, partial, entry.right) {
                    bounds.narrow(entry.operator, other);
                }
            } else if meta.is_name(entry.right, field.name) {
                if let .some(other) := side_value(field, partial, entry.left) {
                    bounds.narrow(flipped(entry.operator), other);
                }
            }
        }
    }
    return bounds;
};

/// The other side of a comparison: a constant, or a field that stands before `field`.
const side_value := fn($field: meta.FieldInfo, partial: *$P, $side: meta.Expression) -> ?field.type {
    if side.names.count == 0 {
        return .some(meta.constant(field.type, side));
    }
    unroll for earlier in meta.fields(P) {
        if earlier.name == field.name {
            return .none;
        }
        if earlier.type == field.type and meta.is_name(side, earlier.name) {
            return .some(meta.field_get(*partial, earlier));
        }
    }
    return .none;
};

pub const Bounds.narrow := fn(bounds: *mut Bounds($T), operator: meta.Operator, at: T)
requires T: Integer
{
    let mut minimum: ?T = .none;
    let mut maximum: ?T = .none;
    switch operator {
        case .equal: {
            minimum = .some(at);
            maximum = .some(at);
        };
        case .less: {
            maximum = .some(if at == T.minimum { at } else { at - 1 });
        };
        case .less_equal: {
            maximum = .some(at);
        };
        case .greater: {
            minimum = .some(if at == T.maximum { at } else { at + 1 });
        };
        case .greater_equal: {
            minimum = .some(at);
        };
        case .not_equal: {};
        case .none: {};
    }
    if let .some(least) := minimum {
        bounds.minimum = .some(math.max(bounds.minimum.or(least), least));
    }
    if let .some(most) := maximum {
        bounds.maximum = .some(math.min(bounds.maximum.or(most), most));
    }
};

pub const flipped := fn(operator: meta.Operator) -> meta.Operator {
    return switch operator {
        case .less: { .greater };
        case .less_equal: { .greater_equal };
        case .greater: { .less };
        case .greater_equal: { .less_equal };
        case _: { operator };
    };
};
