//! Exact rationals of up to 2,048 bits on either side of the bar: what an untyped number of an `.nc` file is until its
//! place gives it a type, R-261, R-411.
scope exact;

const .{ arena, bits, convert, math, meta } := scope "std";

pub const BITS_MAX: u64 = 2048;

/// Twice `BITS_MAX` with room for a carry and for the shift a division starts with.
const LIMBS_MAX: u64 = 132;

/// Little-endian, without zero limbs on top.
const Natural := struct {
    limbs: u32[LIMBS_MAX] = .{};
    count: u64 = 0;
};

/// `value * factor + term`, in place.
const Natural.extend := fn(value: *mut Natural, factor: u32, term: u32)
requires value.count < LIMBS_MAX
{
    let mut carry: u64 = term;
    for index in 0 .. value.count {
        let limb := u64.(value.limbs[index]) * factor + carry;
        value.limbs[index] = convert.truncate(u32, limb);
        carry = limb >> 32;
    }
    if carry != 0 {
        value.limbs[value.count] = convert.truncate(u32, carry);
        value.count += 1;
    }
};

/// `base` to the `exponent`, in as many multiplications as the exponent has bits, twice at most.
const Natural.power := fn(base: u32, exponent: u64) -> Natural
requires exponent <= POWER_MAX
{
    let mut made := Natural.from(1);
    let mut square := Natural.from(base);
    let mut rest := exponent;
    while rest > 0 limit iterations 10 {
        if rest % 2 == 1 {
            made = made.multiply(&square);
        }
        rest /= 2;
        if rest > 0 {
            square = square.multiply(&square);
        }
    }
    return made;
};

/// The greatest power of ten a number may be written with. 10^682 has 2,266 bits, 71 limbs, and 10^512, the greatest
/// square on the way to it, 54.
const POWER_MAX: u64 = 682;

/// How a number came to be, which decides whether a float type may round it, R-262.
pub const Form := enum {
    integer;
    /// A decimal literal with a point or an exponent, and every fold with a float operand.
    decimal;
    hexadecimal_float;
};

pub const Rational := struct {
    form: Form = .integer;
    /// Also of a zero, in a float.
    is_negative: b8 = false;
    /// Without a common factor, but for what `Scanned.fraction` gives.
    numerator: Natural = .{};
    denominator: Natural = .{};
};

const Natural.from := fn(value: u128) -> Natural {
    let mut made: Natural = .{};
    let mut rest := value;
    while rest != 0 limit iterations 4 {
        made.limbs[made.count] = convert.truncate(u32, rest);
        made.count += 1;
        rest = rest >> 32;
    }
    return made;
};

const Natural.trim := fn(value: *mut Natural) {
    while value.count > 0 and value.limbs[value.count - 1] == 0 limit none {
        value.count -= 1;
    }
};

const Natural.bits := fn(value: *Natural) -> u64 {
    if value.count == 0 {
        return 0;
    }
    return value.count * 32 - u64.(bits.leading_zeros(value.limbs[value.count - 1]));
};

/// The value, where it has `limbs_max` limbs or fewer, at most two, which is what a `u64` holds.
const Natural.low := fn(value: *Natural, limbs_max: u64) -> ?u64
requires limbs_max <= 2
{
    if value.count > limbs_max {
        return .none;
    }
    let mut made: u64 = 0;
    for index in 0 .. value.count {
        made |= u64.(value.limbs[index]) << (32 * index);
    }
    return .some(made);
};

/// The value, where it has four limbs or fewer, which is what a `u128` holds.
const Natural.wide := fn(value: *Natural) -> ?u128 {
    if value.count > 4 {
        return .none;
    }
    let mut made: u128 = 0;
    for index in 0 .. value.count {
        made |= u128.(value.limbs[index]) << (32 * index);
    }
    return .some(made);
};

const Natural.is_one := fn(value: *Natural) -> b8 {
    return value.count == 1 and value.limbs[0] == 1;
};

const Natural.compare := fn(left: *Natural, right: *Natural) -> Order {
    if left.count != right.count {
        return left.count.compare(&right.count);
    }
    let mut index := left.count;
    while index > 0 limit none {
        index -= 1;
        if left.limbs[index] != right.limbs[index] {
            return left.limbs[index].compare(&right.limbs[index]);
        }
    }
    return .equal;
};

const Natural.add := fn(left: *Natural, right: *Natural) -> Natural {
    let mut sum: Natural = .{};
    let mut carry: u64 = 0;
    for index in 0 .. math.max(left.count, right.count) {
        // Limbs above a count are zero.
        let limb := u64.(left.limbs[index]) + right.limbs[index] + carry;
        sum.limbs[index] = convert.truncate(u32, limb);
        carry = limb >> 32;
    }
    sum.count = math.max(left.count, right.count);
    if carry != 0 {
        sum.limbs[sum.count] = 1;
        sum.count += 1;
    }
    return sum;
};

const Natural.subtract := fn(left: *Natural, right: *Natural) -> Natural
requires not (left.compare(right) is .less)
{
    let mut rest: Natural = .{};
    let mut borrow: u64 = 0;
    for index in 0 .. left.count {
        let limb := u64.(left.limbs[index]) -% right.limbs[index] -% borrow;
        rest.limbs[index] = convert.truncate(u32, limb);
        borrow = limb >> 63;
    }
    rest.count = left.count;
    rest.trim();
    return rest;
};

const Natural.multiply := fn(left: *Natural, right: *Natural) -> Natural
requires left.count + right.count <= LIMBS_MAX
{
    let mut product: Natural = .{};
    for row in 0 .. left.count {
        let mut carry: u64 = 0;
        for column in 0 .. right.count {
            let limb := u64.(left.limbs[row]) * right.limbs[column] + product.limbs[row + column] + carry;
            product.limbs[row + column] = convert.truncate(u32, limb);
            carry = limb >> 32;
        }
        product.limbs[row + right.count] = convert.truncate(u32, carry);
    }
    product.count = left.count + right.count;
    product.trim();
    return product;
};

const Natural.shift_left := fn(value: *Natural, count: u64) -> Natural
requires value.bits() + count <= LIMBS_MAX * 32
{
    let limbs := count / 32;
    let bits := count % 32;
    let mut shifted: Natural = .{};
    let mut carry: u64 = 0;
    for index in 0 .. value.count {
        let limb := (u64.(value.limbs[index]) << bits) | carry;
        shifted.limbs[index + limbs] = convert.truncate(u32, limb);
        carry = limb >> 32;
    }
    shifted.count = value.count + limbs;
    if carry != 0 {
        shifted.limbs[shifted.count] = convert.truncate(u32, carry);
        shifted.count += 1;
    }
    shifted.trim();
    return shifted;
};

const Natural.shift_right := fn(value: *Natural, count: u64) -> Natural
requires count < 32
{
    let mut shifted: Natural = .{};
    for index in 0 .. value.count {
        let above: u64 = if index + 1 < value.count { value.limbs[index + 1] } else { 0 };
        shifted.limbs[index] = convert.truncate(u32, ((above << 32) | value.limbs[index]) >> count);
    }
    shifted.count = value.count;
    shifted.trim();
    return shifted;
};

/// The quotient and the remainder, by Knuth's algorithm D.
const Natural.divide := fn(left: *Natural, right: *Natural) -> (Natural, Natural)
requires right.count > 0
{
    if left.compare(right) is .less {
        return (.{}, *left);
    }
    let mut quotient: Natural = .{};
    if right.count == 1 {
        let divisor: u64 = right.limbs[0];
        let mut rest: u64 = 0;
        let mut index := left.count;
        while index > 0 limit none {
            index -= 1;
            let limb := (rest << 32) | left.limbs[index];
            quotient.limbs[index] = convert.truncate(u32, limb / divisor);
            rest = limb % divisor;
        }
        quotient.count = left.count;
        quotient.trim();
        return (quotient, Natural.from(rest));
    }

    // With the divisor's top bit set, a digit guessed from two limbs is at most two too large.
    let shift := u64.(bits.leading_zeros(right.limbs[right.count - 1]));
    let divisor := right.shift_left(shift);
    let mut rest := left.shift_left(shift);
    let places := right.count;
    let top: u64 = divisor.limbs[places - 1];
    let below: u64 = divisor.limbs[places - 2];
    let mut place := left.count - places + 1;
    while place > 0 limit none {
        place -= 1;
        let head := (u64.(rest.limbs[place + places]) << 32) | rest.limbs[place + places - 1];
        let mut digit := head / top;
        let mut over := head % top;
        while over < 0x1_0000_0000 and (digit >= 0x1_0000_0000 or
            digit * below > ((over << 32) | rest.limbs[place + places - 2])) limit iterations 3
            {
                digit -= 1;
                over += top;
            }
        let mut carry: u64 = 0;
        let mut borrow: u64 = 0;
        for index in 0 .. places {
            let product := digit * divisor.limbs[index] + carry;
            carry = product >> 32;
            let limb := u64.(rest.limbs[place + index]) -% (product & 0xFFFF_FFFF) -% borrow;
            rest.limbs[place + index] = convert.truncate(u32, limb);
            borrow = limb >> 63;
        }
        let limb := u64.(rest.limbs[place + places]) -% carry -% borrow;
        rest.limbs[place + places] = convert.truncate(u32, limb);
        if limb >> 63 != 0 {
            digit -= 1;
            let mut back: u64 = 0;
            for index in 0 .. places {
                let sum := u64.(rest.limbs[place + index]) + divisor.limbs[index] + back;
                rest.limbs[place + index] = convert.truncate(u32, sum);
                back = sum >> 32;
            }
            rest.limbs[place + places] = rest.limbs[place + places] +% convert.truncate(u32, back);
        }
        quotient.limbs[place] = convert.truncate(u32, digit);
    }
    quotient.count = left.count - places + 1;
    quotient.trim();
    rest.count = places;
    rest.trim();
    return (quotient, rest.shift_right(shift));
};

pub const Rational.from := fn(is_negative: b8, magnitude: u128) -> Rational {
    return .{ is_negative, numerator = Natural.from(magnitude), denominator = Natural.from(1) };
};

/// A number in as many limbs as it has, to keep: a `Rational` is a kilobyte.
pub const Kept := struct {
    form: Form;
    is_negative: b8;
    numerator: Slice(*u32);
    denominator: Slice(*u32);
};

pub const Rational.keep := fn(value: *Rational, memory: *mut arena.Arena) -> Result(Kept, arena.OutOfMemory) {
    return .value(
        .{
            form = value.form,
            is_negative = value.is_negative,
            numerator = memory.copy(value.numerator.limbs[..value.numerator.count])!,
            denominator = memory.copy(value.denominator.limbs[..value.denominator.count])!,
        },
    );
};

pub const Kept.number := fn(kept: *Kept) -> Rational {
    let mut made: Rational = .{ form = kept.form, is_negative = kept.is_negative };
    natural_fill(&mut made.numerator, kept.numerator);
    natural_fill(&mut made.denominator, kept.denominator);
    return made;
};

pub const Kept.bytes := fn(kept: *Kept) -> u64 {
    return meta.type_info(Kept).size + (kept.numerator.count + kept.denominator.count) * 4;
};

const natural_fill := fn(value: *mut Natural, limbs: Slice(*u32)) {
    for index in 0 .. limbs.count {
        value.limbs[index] = limbs[index];
    }
    value.count = limbs.count;
};

/// `.none` past `BITS_MAX`. A number of 128 bits or less is reduced in a `u128`, and one over 1 is not reduced at all.
const Rational.make := fn(form: Form, is_negative: b8, numerator: Natural, denominator: Natural) -> ?Rational {
    if denominator.is_one() {
        if numerator.bits() > BITS_MAX {
            return .none;
        }
        let is_signed := is_negative and (numerator.count > 0 or form != .integer);
        return .some(.{ form, is_negative = is_signed, numerator, denominator });
    }
    if let .some(top) := numerator.wide() and let .some(bottom) := denominator.wide() {
        let divisor := divisor_greatest(top, bottom);
        let is_signed := is_negative and (top > 0 or form != .integer);
        return .some(
            .{
                form,
                is_negative = is_signed,
                numerator = Natural.from(top / divisor),
                denominator = Natural.from(bottom / divisor),
            },
        );
    }
    let mut divisor := denominator;
    let mut rest := numerator;
    while rest.count > 0 limit none {
        let (_, remainder) := divisor.divide(&rest);
        divisor = rest;
        rest = remainder;
    }
    let (top, _) := numerator.divide(&divisor);
    let (bottom, _) := denominator.divide(&divisor);
    if top.bits() > BITS_MAX or bottom.bits() > BITS_MAX {
        return .none;
    }
    let is_signed := is_negative and (top.count > 0 or form != .integer);
    return .some(.{ form, is_negative = is_signed, numerator = top, denominator = bottom });
};

/// Euclid's algorithm on `u128`s: the greatest number that divides both, `denominator` where the numerator is zero.
const divisor_greatest := fn(numerator: u128, denominator: u128) -> u128 {
    let mut divisor := denominator;
    let mut rest := numerator;
    while rest > 0 limit iterations 256 {
        let remainder := divisor % rest;
        divisor = rest;
        rest = remainder;
    }
    return divisor;
};

pub const Rational.is_zero := fn(value: *Rational) -> b8 {
    return value.numerator.count == 0;
};

/// What an operation on the number costs, in limbs multiplied, so that a caller can bound the work.
pub const Rational.cost := fn(value: *Rational) -> u64 {
    let limbs := value.numerator.count + value.denominator.count;
    return limbs * limbs;
};

pub const Rational.negate := fn(value: *Rational) -> Rational {
    let mut negated := *value;
    negated.is_negative = not value.is_negative and (value.form != .integer or not value.is_zero());
    return negated;
};

const form_of := fn(left: *Rational, right: *Rational) -> Form {
    return if left.form == .integer and right.form == .integer { .integer } else { .decimal };
};

/// The sum where every part is a limb, so that no product or sum passes a `u128`; `.none` where one is wider. Of one
/// sign the terms add, else the lesser leaves the greater, and two that cancel give +0, as rounding to nearest does.
const Rational.add_small := fn(left: *Rational, right: *Rational, form: Form) -> ?Rational {
    let .some(left_top) := left.numerator.low(1) else {
        return .none;
    };
    let .some(left_bottom) := left.denominator.low(1) else {
        return .none;
    };
    let .some(right_top) := right.numerator.low(1) else {
        return .none;
    };
    let .some(right_bottom) := right.denominator.low(1) else {
        return .none;
    };
    let ours := u128.(left_top) * right_bottom;
    let theirs := u128.(right_top) * left_bottom;
    let denominator := Natural.from(u128.(left_bottom) * right_bottom);
    if left.is_negative == right.is_negative {
        return Rational.make(form, left.is_negative, Natural.from(ours + theirs), denominator);
    }
    if ours == theirs {
        return Rational.make(form, false, .{}, denominator);
    }
    if ours > theirs {
        return Rational.make(form, left.is_negative, Natural.from(ours - theirs), denominator);
    }
    return Rational.make(form, right.is_negative, Natural.from(theirs - ours), denominator);
};

/// The product where every part is at most two limbs, so that none passes a `u128`; `.none` where one is wider.
const Rational.multiply_small := fn(left: *Rational, right: *Rational, is_negative: b8) -> ?Rational {
    let .some(left_top) := left.numerator.low(2) else {
        return .none;
    };
    let .some(left_bottom) := left.denominator.low(2) else {
        return .none;
    };
    let .some(right_top) := right.numerator.low(2) else {
        return .none;
    };
    let .some(right_bottom) := right.denominator.low(2) else {
        return .none;
    };
    let top := Natural.from(u128.(left_top) * right_top);
    let bottom := Natural.from(u128.(left_bottom) * right_bottom);
    return Rational.make(form_of(left, right), is_negative, top, bottom);
};

pub const Rational.add := fn(left: *Rational, right: *Rational) -> ?Rational {
    let form := form_of(left, right);
    if let .some(small) := Rational.add_small(left, right, form) {
        return small;
    }
    let ours := left.numerator.multiply(&right.denominator);
    let theirs := right.numerator.multiply(&left.denominator);
    let denominator := left.denominator.multiply(&right.denominator);
    if left.is_negative == right.is_negative {
        return Rational.make(form, left.is_negative, ours.add(&theirs), denominator);
    }
    // Two terms of different signs that cancel give +0, as rounding to nearest does.
    return switch ours.compare(&theirs) {
        case .equal: { Rational.make(form, false, .{}, denominator) };
        case .greater: { Rational.make(form, left.is_negative, ours.subtract(&theirs), denominator) };
        case .less: { Rational.make(form, right.is_negative, theirs.subtract(&ours), denominator) };
    };
};

pub const Rational.multiply := fn(left: *Rational, right: *Rational) -> ?Rational {
    let is_negative := left.is_negative != right.is_negative;
    if let .some(small) := Rational.multiply_small(left, right, is_negative) {
        return small;
    }
    return Rational.make(
        form_of(left, right),
        is_negative,
        left.numerator.multiply(&right.numerator),
        left.denominator.multiply(&right.denominator),
    );
};

/// Two integers divide toward zero, everything else exactly.
pub const Rational.divide := fn(left: *Rational, right: *Rational) -> ?Rational
requires not right.is_zero()
{
    let form := form_of(left, right);
    let is_negative := left.is_negative != right.is_negative;
    if form == .integer {
        let (quotient, _) := left.numerator.divide(&right.numerator);
        return Rational.make(form, is_negative, quotient, Natural.from(1));
    }
    return Rational.make(
        form,
        is_negative,
        left.numerator.multiply(&right.denominator),
        left.denominator.multiply(&right.numerator),
    );
};

/// The remainder of the division toward zero, which has the sign of `left`.
pub const Rational.remainder := fn(left: *Rational, right: *Rational) -> ?Rational
requires left.form == .integer and right.form == .integer and not right.is_zero()
{
    let (_, rest) := left.numerator.divide(&right.numerator);
    return Rational.make(.integer, left.is_negative, rest, Natural.from(1));
};

pub const Rational.compare := fn(left: *Rational, right: *Rational) -> Order {
    if left.is_zero() and right.is_zero() {
        return .equal;
    }
    let is_below := left.is_negative and not left.is_zero();
    let is_other_below := right.is_negative and not right.is_zero();
    if is_below != is_other_below {
        return if is_below { .less } else { .greater };
    }
    // Whole numbers compare by their numerators alone.
    if left.denominator.is_one() and right.denominator.is_one() {
        return if is_below {
            right.numerator.compare(&left.numerator)
        } else {
            left.numerator.compare(&right.numerator)
        };
    }
    let ours := left.numerator.multiply(&right.denominator);
    let theirs := right.numerator.multiply(&left.denominator);
    return if is_below { theirs.compare(&ours) } else { ours.compare(&theirs) };
};

/// The integer it is, `.none` for a fraction and for one `T` does not hold.
pub const Rational.integer := fn(value: *Rational, T: type) -> ?T {
    let (whole, rest) := value.numerator.divide(&value.denominator);
    if rest.count > 0 or whole.count > 4 {
        return .none;
    }
    let mut magnitude: u128 = 0;
    for index in 0 .. whole.count {
        magnitude |= u128.(whole.limbs[index]) << (32 * index);
    }
    if not value.is_negative {
        return convert.checked(T, magnitude);
    }
    // The magnitude of `s128.minimum` has no positive `s128`.
    if magnitude > 1 << 127 {
        return .none;
    }
    return convert.checked(T, convert.truncate(s128, 0 -% magnitude));
};

/// The nearest `F`, ties to even, and whether it is the number itself. `.none` past the range of `F`.
pub const Rational.nearest := fn(value: *Rational, F: type) -> ?(F, b8) {
    // The digits of the significand, and the exponents of the least normal number and of the greatest.
    let (digits, exponent_minimum, exponent_maximum): (s64, s64, s64) = if F == f16 {
        (11, -14, 15)
    } else if F == f32 {
        (24, -126, 127)
    } else {
        (53, -1022, 1023)
    };
    let mut magnitude: f64 = 0.0;
    let mut is_exact := true;
    if not value.is_zero() {
        // 2^exponent <= the number < 2^(exponent + 1), one less than the difference of the bits where it falls short.
        let mut exponent := s64.(convert.exact(u32, value.numerator.bits())) -
            convert.exact(u32, value.denominator.bits());
        if scaled(&value.numerator, 0 - exponent).compare(&scaled(&value.denominator, exponent)) is .less {
            exponent -= 1;
        }
        let mut unit := math.max(exponent, exponent_minimum) - digits + 1;
        let divisor := scaled(&value.denominator, unit);
        let (quotient, rest) := scaled(&value.numerator, 0 - unit).divide(&divisor);
        let mut significand: u64 = u64.(quotient.limbs[0]) | (u64.(quotient.limbs[1]) << 32);
        is_exact = rest.count == 0;
        let half := rest.shift_left(1).compare(&divisor);
        if half is .greater or (half is .equal and significand % 2 == 1) {
            significand += 1;
        }
        magnitude = convert.exact(f64, significand);
        // Every step is exact, since the result is a multiple of the least bit `F` has there.
        while unit > 0 and magnitude <= f64.maximum limit none {
            magnitude = magnitude * 2.0;
            unit -= 1;
        }
        while unit < 0 limit none {
            magnitude = magnitude * 0.5;
            unit += 1;
        }
        if exponent > exponent_maximum or magnitude > convert.exact(f64, F.maximum) {
            return .none;
        }
    }
    return .some((convert.exact(F, if value.is_negative { -magnitude } else { magnitude }), is_exact));
};

/// Shifted up by `count` bits, and as it is for a negative one: the other side of the bar takes that shift.
const scaled := fn(value: *Natural, count: s64) -> Natural {
    return if count > 0 { value.shift_left(convert.exact(u64, count)) } else { *value };
};

/// The digits for a message: exact for an integer of up to 128 bits, else the nearest `f64`'s.
pub const Rational.words := fn(value: *Rational) -> String {
    if value.form == .integer {
        if let .some(whole) := value.integer(s128) {
            return f"{whole}";
        }
        return f"an integer of {value.numerator.bits()} bits";
    }
    return switch value.nearest(f64) {
        case .some(rounded): { f"{rounded.0}" };
        case .none: { "a number past f64" };
    };
};

/// A number token taken apart, R-262, before any of it is computed: what one costs is told by what it is, not by how
/// long it is, for `1e-600` has six bytes.
pub const Scanned := struct {
    token: String;
    form: Form;
    radix: u32;
    /// The digits, with the point and the `_` among them.
    first: u64;
    end: u64;
    /// The digits, read as an integer, are multiplied by the radix to this power, by 2 to it in hexadecimal.
    power: s64;
    /// Of a decimal that is not 0: it is at least 10^(magnitude - 1) and less than 10^magnitude.
    magnitude: ?s64;
};

/// The error is the first wrong byte, inside the token.
pub const scan := fn(token: String) -> Result(Scanned, union { invalid: u64; }) {
    let bytes := token.bytes();
    let radix: u32 = if bytes.count > 1 and bytes[0] == '0' {
        switch bytes[1] {
            case 'x': { 16 };
            case 'o': { 8 };
            case 'b': { 2 };
            case _: { 10 };
        }
    } else {
        10
    };
    let first: u64 = if radix == 10 { 0 } else { 2 };
    // Those from the first that is not 0.
    let mut digits: s64 = 0;
    let mut fraction_digits: s64 = 0;
    let mut has_point := false;
    let mut at := first;
    while at < bytes.count limit none {
        let byte := bytes[at];
        let has_digit_behind := at + 1 < bytes.count and digit_value(bytes[at + 1], radix) is .some(_);
        if byte == '_' {
            if at == first or not has_digit_behind or digit_value(bytes[at - 1], radix) is .none {
                return .error(.invalid(at));
            }
            if radix == 10 and at == 1 and bytes[0] == '0' {
                return .error(.invalid(0));
            }
        } else if byte == '.' {
            if has_point or at == first or not has_digit_behind or (radix != 10 and radix != 16) {
                return .error(.invalid(at));
            }
            has_point = true;
        } else if let .some(digit) := digit_value(byte, radix) {
            if radix == 10 and at == 1 and bytes[0] == '0' {
                return .error(.invalid(0));
            }
            digits += if digits > 0 or digit > 0 { 1 } else { 0 };
            fraction_digits += if has_point { 1 } else { 0 };
        } else {
            break;
        }
        at += 1;
    }
    let end := at;
    if end == first {
        return .error(.invalid(if at < bytes.count { at } else { 0 }));
    }

    let mark: u8 = if radix == 16 { 'p' } else { 'e' };
    let has_exponent := at < bytes.count and (bytes[at] == mark or bytes[at] == mark - 32);
    let mut exponent: s64 = 0;
    if has_exponent {
        if radix != 10 and radix != 16 {
            return .error(.invalid(at));
        }
        at += 1;
        let is_negative := at < bytes.count and bytes[at] == '-';
        if at < bytes.count and (bytes[at] == '-' or bytes[at] == '+') {
            at += 1;
        }
        let digits_at := at;
        while at < bytes.count and digit_value(bytes[at], 10) is .some(_) limit none {
            // Far past every limit, more digits change nothing.
            exponent = math.min(exponent * 10 + (bytes[at] - '0'), 1_000_000);
            at += 1;
        }
        if at == digits_at {
            return .error(.invalid(math.min(at, bytes.count - 1)));
        }
        if is_negative {
            exponent = -exponent;
        }
    }
    if at < bytes.count {
        return .error(.invalid(at));
    }
    if radix == 16 and has_point and not has_exponent {
        return .error(.invalid(0));
    }
    let form: Form = if not has_point and not has_exponent {
        .integer
    } else if radix == 16 {
        .hexadecimal_float
    } else {
        .decimal
    };
    // Four bits in each hexadecimal digit after the point.
    let power := exponent - (if radix == 16 { 4 * fraction_digits } else { fraction_digits });
    let magnitude: ?s64 = if radix == 10 and digits > 0 { .some(digits + power) } else { .none };
    return .value(.{ token, form, radix, first, end, power, magnitude });
};

/// The number, `.none` past `BITS_MAX` on either side of the bar.
pub const Scanned.number := fn(scanned: *Scanned) -> ?Rational {
    let read := scanned.fraction()?;
    return Rational.make(read.form, false, read.numerator, read.denominator);
};

/// The number as it is spelled, not reduced, to be converted once by `integer` or `nearest`: to find the common factor
/// costs a hundred times what either does. `.none` where the digits or the power are past what `number` takes.
pub const Scanned.fraction := fn(scanned: *Scanned) -> ?Rational {
    let bytes := scanned.token.bytes();
    let mut significand: Natural = .{};
    for index in scanned.first .. scanned.end {
        let .some(digit) := digit_value(bytes[index], scanned.radix) else {
            continue;
        };
        significand.extend(scanned.radix, digit);
        if significand.bits() > BITS_MAX {
            return .none;
        }
    }
    let one := Natural.from(1);
    if significand.count == 0 {
        return .some(.{ form = scanned.form, denominator = one });
    }
    let steps := convert.saturate(u64, if scanned.power < 0 { -scanned.power } else { scanned.power });
    if steps > (if scanned.radix == 10 { POWER_MAX } else { BITS_MAX }) {
        return .none;
    }
    let scale := if scanned.radix == 10 { Natural.power(10, steps) } else { one.shift_left(steps) };
    if scanned.power < 0 {
        return .some(.{ form = scanned.form, numerator = significand, denominator = scale });
    }
    // A product has as many bits as its factors together, or one less.
    if significand.bits() + scale.bits() > BITS_MAX + 1 {
        return .none;
    }
    return .some(.{ form = scanned.form, numerator = significand.multiply(&scale), denominator = one });
};

const digit_value := fn(byte: u8, radix: u32) -> ?u8 {
    let value: u8 = switch byte {
        case '0' ..= '9': { byte - '0' };
        case 'a' ..= 'f': { byte - 'a' + 10 };
        case 'A' ..= 'F': { byte - 'A' + 10 };
        case _: { return .none; };
    };
    return if value < radix { .some(value) } else { .none };
};
