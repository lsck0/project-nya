//! Numbers as text and back, R-209, R-234. `language/core` attaches these to each scalar as `format`, `parse`,
//! `parse_with` and `parse_prefix`, which is how a program calls them. What `format` writes with no options, `parse`
//! reads back to the same bits, but for the sign and the payload of a NaN.
scope number;

const bits := scope "std/bits";
const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";
const text := scope "std/text";

// Padding

/// `part` with the padding its options ask for, on the right of it unless they align it.
pub const text_write := fn(out: *mut io.Writer, part: String, options: text.Options) -> Result(void, error.Error) {
    if options.width == 0 {
        return out.write(part);
    }
    let padding := padding_of(options, character_count(part.bytes()), .left);
    fill_write(out, options.fill, padding.before)!;
    out.write(part)!;
    return fill_write(out, options.fill, padding.after);
};

/// What `write` writes, padded as text is. It runs twice where a width is asked for: first only to be counted.
pub const padded_write := fn(
    out: *mut io.Writer,
    options: text.Options,
    $write: fn(into: *mut io.Writer) -> Result(void, error.Error),
) -> Result(void, error.Error) {
    if options.width == 0 {
        return write(out);
    }
    let mut count: u64 = 0;
    let mut room: u8[COUNTED_BYTES] = .{};
    let mut counting := io.Writer.through(room[..], .{ state = meta.any(&mut count), write = counted });
    write(&mut counting)!;
    counting.flush()!;
    let padding := padding_of(options, count, .left);
    fill_write(out, options.fill, padding.before)!;
    write(out)!;
    return fill_write(out, options.fill, padding.after);
};

const COUNTED_BYTES: u64 = 64;

const counted := fn(drain: *mut io.Drain, bytes: Slice(*u8)) -> Result(void, error.Error) {
    if let .some(count) := meta.cast_mut(u64, drain.state) {
        *count += character_count(bytes);
    }
};

const character_count := fn(bytes: Slice(*u8)) -> u64 {
    let mut count: u64 = 0;
    for byte in bytes {
        // Every byte but the later ones of a character.
        if (*byte & 0xC0) != 0x80 {
            count += 1;
        }
    }
    return count;
};

const Padding := struct {
    before: u64 = 0;
    after: u64 = 0;
};

const padding_of := fn(options: text.Options, count: u64, default: text.Alignment) -> Padding {
    if options.width <= count {
        return .{};
    }
    let missing := options.width - count;
    return switch options.alignment.or(default) {
        case .left: { .{ after = missing } };
        case .right: { .{ before = missing } };
        case .center: { .{ before = missing / 2, after = missing - missing / 2 } };
    };
};

/// The bytes of one run of padding written at once.
const FILL_BLOCK_BYTES: u64 = 64;

const fill_write := fn(out: *mut io.Writer, fill: char, count: u64) -> Result(void, error.Error) {
    let scalar := fill.value();
    if scalar >= 0x80 {
        for _ in 0 .. count {
            out.write(fill)!;
        }
        return .{};
    }
    // An ASCII fill is one byte, so a run of it is written in as few calls as the width needs.
    let mut run: u8[FILL_BLOCK_BYTES] = .{};
    storage.fill(run[..], convert.truncate(u8, scalar));
    let mut left := count;
    while left > 0 limit iterations count / FILL_BLOCK_BYTES + 1 {
        let step := math.min(left, FILL_BLOCK_BYTES);
        out.write(run[..step])!;
        left -= step;
    }
};

const zeros_write := fn(out: *mut io.Writer, count: u64) -> Result(void, error.Error) {
    let zeros := "0000000000000000";
    let mut left := count;
    while left > 0 limit none {
        let step := math.min(left, zeros.count);
        out.write(zeros[..step])!;
        left -= step;
    }
};

// Integers

/// 39 digits of a `u128`.
const INTEGER_BYTES_MAX: u64 = 39;

/// Decimal, or the digits of its bits under `x`. An integer has no precision.
pub const integer_write := fn(out: *mut io.Writer, value: $T, options: text.Options) -> Result(void, error.Error)
requires T: Integer and options.precision is .none
{
    let is_hexadecimal := options.form == .hexadecimal;
    let is_negative := value < T.zero and not is_hexadecimal;
    let magnitude := magnitude_of(value, is_hexadecimal);
    let mut bytes: u8[INTEGER_BYTES_MAX] = .{};
    // 64 bits divide in one instruction, 128 in a call.
    let start := if magnitude <= u64.maximum {
        digits_fill(convert.truncate(u64, magnitude), is_hexadecimal, bytes[..])
    } else {
        digits_fill(magnitude, is_hexadecimal, bytes[..])
    };
    let padding := padding_of(options, bytes.count - start + (if is_negative { 1 } else { 0 }), .right);
    fill_write(out, options.fill, padding.before)!;
    if is_negative {
        out.write('-')!;
    }
    out.write(bytes[start..])!;
    return fill_write(out, options.fill, padding.after);
};

/// The value without its sign, or the bits of its own width.
const magnitude_of := fn(value: $T, is_pattern: b8) -> u128 {
    if is_pattern {
        return convert.exact(u128, value.to_bits());
    }
    return if value < T.zero { 0 -% value.extended() } else { value.extended() };
};

/// Writes the digits against the end of `into` and returns where they start.
const digits_fill := fn(value: $U, is_hexadecimal: b8, into: Slice(*mut u8)) -> u64 {
    let mut left := value;
    let mut start := into.count;
    loop limit iterations INTEGER_BYTES_MAX {
        start -= 1;
        if is_hexadecimal {
            into[start] = "0123456789abcdef".bytes()[left & 15];
            left = left >> 4;
        } else {
            into[start] = '0' + convert.truncate(u8, left % 10);
            left = left / 10;
        }
        if left == 0 {
            return start;
        }
    }
};

pub const Radix := enum {
    /// `0x`, `0o` and `0b` as a literal has them, and decimal without one.
    auto;
    binary;
    octal;
    decimal;
    hexadecimal;
};

pub const ParseOptions := struct {
    radix: Radix = .decimal;
    /// Takes `_` between two digits, as a literal does.
    underscores: b8 = false;
};

const radix_number := fn(radix: Radix) -> u8 {
    return switch radix {
        case .binary: { 2 };
        case .octal: { 8 };
        case .auto, .decimal: { 10 };
        case .hexadecimal: { 16 };
    };
};

/// The radix of the digits from `at` on, never `.auto`, and where they start.
const radix_read := fn(bytes: Slice(*u8), at: u64, radix: Radix) -> (Radix, u64) {
    if radix != .auto {
        return (radix, at);
    }
    if at + 1 >= bytes.count or bytes[at] != '0' {
        return (.decimal, at);
    }
    return switch bytes[at + 1] {
        case 'x': { (.hexadecimal, at + 2) };
        case 'o': { (.octal, at + 2) };
        case 'b': { (.binary, at + 2) };
        case _: { (.decimal, at) };
    };
};

/// The digit at `at`, `.none` at the end and for any other byte.
const digit_at := fn(bytes: Slice(*u8), at: u64, radix: u8) -> ?u8 {
    if at >= bytes.count {
        return .none;
    }
    let value := text.hex_digit_value(bytes[at])?;
    return if value < radix { .some(value) } else { .none };
};

/// Whether the byte at `at` is a `_` that `options` take: between two digits.
const is_separator := fn(bytes: Slice(*u8), at: u64, radix: u8, options: ParseOptions) -> b8 {
    return options.underscores and at > 0 and at < bytes.count and bytes[at] == '_' and
        digit_at(bytes, at - 1, radix) is .some(_) and digit_at(bytes, at + 1, radix) is .some(_);
};

/// The integer `source` starts with, and the text after it.
pub const integer_prefix := fn(
    T: type,
    source: String,
    options: ParseOptions,
) -> Result((T, String), convert.ParseError)
requires T: Integer
{
    let bytes := source.bytes();
    if bytes.count == 0 {
        return .error(.empty);
    }
    let is_negative := T.minimum < T.zero and bytes[0] == '-';
    let (radix, start) := radix_read(bytes, if is_negative { 1 } else { 0 }, options.radix);
    let (magnitude, end) := if T.bits > 64 {
        magnitude_read(u128, bytes, start, radix_number(radix), options)!
    } else {
        let (narrow, narrow_end) := magnitude_read(u64, bytes, start, radix_number(radix), options)!;
        (u128.(narrow), narrow_end)
    };
    if not signed_fits(T, magnitude, is_negative) {
        return .error(.overflow);
    }
    let pattern := if is_negative { 0 -% magnitude } else { magnitude };
    return .value((wrapped(T, pattern), source[end..]));
};

const signed_fits := fn(T: type, magnitude: u128, is_negative: b8) -> b8 {
    let most := T.maximum.extended();
    return magnitude <= (if is_negative { most + 1 } else { most });
};

const wrapped := fn(T: type, pattern: u128) -> T {
    return T.wrapped(pattern);
};

/// The digits from `start` on in a `U`, and the byte after the last.
const magnitude_read := fn(
    U: type,
    bytes: Slice(*u8),
    start: u64,
    radix: u8,
    options: ParseOptions,
) -> Result((U, u64), convert.ParseError) {
    let mut magnitude := U.zero;
    let mut at := start;
    loop limit none {
        if let .some(digit) := digit_at(bytes, at, radix) {
            let (scaled, is_past) := U.multiply_overflow(magnitude, U.(radix));
            let (added, is_over) := U.add_overflow(scaled, U.(digit));
            if is_past or is_over {
                return .error(.overflow);
            }
            magnitude = added;
        } else if not is_separator(bytes, at, radix, options) {
            break;
        }
        at += 1;
    }
    return if at == start { .error(.invalid(at)) } else { .value((magnitude, at)) };
};

pub const integer_parse := fn(T: type, source: String, options: ParseOptions) -> Result(T, convert.ParseError)
requires T: Integer
{
    return all_read(source, integer_prefix(T, source, options)!);
};

/// The value, when nothing of `source` is left behind it.
const all_read := fn(source: String, read: ($T, String)) -> Result(T, convert.ParseError) {
    let (value, rest) := read;
    return if rest.count > 0 { .error(.invalid(source.count - rest.count)) } else { .value(value) };
};

// Decimal digits of floats

/// Every digit of any `f64` fits, 767 of them, and so does what decides how a longer text rounds.
const DIGITS_MAX: u64 = 800;

/// The most one shift moves, so that a digit and a carry stay inside 64 bits.
const SHIFT_MAX := 59;

/// The number 0.d1d2d3... times 10 to the `point`, without zeros at its end.
const Decimal := struct {
    /// Only the first `count` are written, and every reader stops there.
    digits: u8[DIGITS_MAX] = .{};
    count: u64 = 0;
    point: s64 = 0;
    /// Digits other than 0 were cut off behind the last.
    is_cut: b8 = false;
};

const Decimal.from := fn(value: u64) -> Decimal {
    let mut made: Decimal = .{};
    let mut bytes: u8[INTEGER_BYTES_MAX] = .{};
    let start := digits_fill(value, false, bytes[..]);
    for index in start .. bytes.count {
        made.push(bytes[index] - '0');
    }
    made.point = convert.exact(s64, made.count);
    made.trim();
    return made;
};

/// `value` times 2 to the `exponent`, exactly.
const Decimal.scaled := fn(value: u64, exponent: s64) -> Decimal {
    let mut made := Decimal.from(value);
    let mut left := math.abs(exponent);
    while left > 0 limit none {
        let step := math.min(left, SHIFT_MAX);
        let places := convert.exact(u64, step);
        if exponent > 0 {
            made.shift_left(places);
        } else {
            made.shift_right(places);
        }
        left -= step;
    }
    return made;
};

const Decimal.push := fn(value: *mut Decimal, digit: u8) {
    if value.count < DIGITS_MAX {
        value.digits[value.count] = digit;
        value.count += 1;
    } else if digit > 0 {
        value.is_cut = true;
    }
};

const Decimal.trim := fn(value: *mut Decimal) {
    while value.count > 0 and value.digits[value.count - 1] == 0 limit iterations DIGITS_MAX {
        value.count -= 1;
    }
    if value.count == 0 {
        value.point = 0;
    }
};

/// The digit `index` places behind the point's start, 0 past either end.
const Decimal.digit := fn(value: *Decimal, index: s64) -> u8 {
    let .some(at) := convert.checked(u64, index) else {
        return 0;
    };
    return if at < value.count { value.digits[at] } else { 0 };
};

/// Divides by 2 to the `places`, digit by digit from the first as on paper.
const Decimal.shift_right := fn(value: *mut Decimal, places: u64)
requires places <= SHIFT_MAX
{
    let mask := (u64.(1) << places) - 1;
    let count := value.count;
    let mut rest: u64 = 0;
    let mut read: u64 = 0;
    while rest >> places == 0 limit none {
        if read >= count and rest == 0 {
            value.count = 0;
            value.point = 0;
            return;
        }
        rest = rest * 10 + (if read < count { value.digits[read] } else { 0 });
        read += 1;
    }
    value.point -= convert.exact(s64, read) - 1;
    // What is written never passes what was read, but for the digits a remainder adds behind the last.
    value.count = 0;
    while read < count limit iterations DIGITS_MAX {
        let next := value.digits[read];
        value.push(convert.truncate(u8, rest >> places));
        rest = (rest & mask) * 10 + next;
        read += 1;
    }
    while rest > 0 limit none {
        value.push(convert.truncate(u8, rest >> places));
        rest = (rest & mask) * 10;
    }
    value.trim();
};

/// Multiplies by 2 to the `places`, digit by digit from the last.
const Decimal.shift_left := fn(value: *mut Decimal, places: u64)
requires places <= SHIFT_MAX
{
    if value.count == 0 {
        return;
    }
    let mut carry: u64 = 0;
    let mut index := value.count;
    while index > 0 limit iterations DIGITS_MAX {
        index -= 1;
        carry += u64.(value.digits[index]) << places;
        value.digits[index] = convert.truncate(u8, carry % 10);
        carry = carry / 10;
    }
    if carry > 0 {
        value.front_insert(carry);
    }
    value.trim();
};

/// Puts the digits of `carry` before the digits that stand, and counts them in. What no longer fits is cut off, and
/// `is_cut` says if it was more than zeros.
const Decimal.front_insert := fn(value: *mut Decimal, carry: u64) {
    let mut front: u8[INTEGER_BYTES_MAX] = .{};
    let start := digits_fill(carry, false, front[..]);
    let added := front.count - start;
    let kept := math.min(value.count, DIGITS_MAX - added);
    for at in kept .. value.count {
        if value.digits[at] > 0 {
            value.is_cut = true;
        }
    }
    storage.move(value.digits[..], 0 .. kept, added);
    for at in 0 .. added {
        value.digits[at] = front[start + at] - '0';
    }
    value.count = added + kept;
    value.point += convert.exact(s64, added);
};

/// Keeps `kept` digits. `rounds_up` adds one to the last of them.
const Decimal.cut := fn(value: *mut Decimal, kept: u64, rounds_up: b8) {
    if kept >= value.count {
        return;
    }
    value.count = kept;
    value.is_cut = false;
    if rounds_up {
        while value.count > 0 and value.digits[value.count - 1] == 9 limit iterations DIGITS_MAX {
            value.count -= 1;
        }
        if value.count == 0 {
            // 0.99 becomes 1.
            value.digits[0] = 1;
            value.count = 1;
            value.point += 1;
            return;
        }
        value.digits[value.count - 1] += 1;
    }
    value.trim();
};

/// Rounds to `kept` digits, a half to the even one.
const Decimal.round := fn(value: *mut Decimal, kept: u64) {
    if kept >= value.count {
        return;
    }
    let is_half := value.digits[kept] == 5 and kept + 1 == value.count and not value.is_cut;
    let is_odd := kept > 0 and value.digits[kept - 1] % 2 == 1;
    value.cut(kept, if is_half { is_odd } else { value.digits[kept] >= 5 });
};

/// More places behind the point than any float has digits there: the last one of the smallest is the 1074th.
const PLACES_MAX: u64 = 2000;

/// Rounds to `places` digits behind the decimal point.
const Decimal.round_places := fn(value: *mut Decimal, places: u64) {
    if let .some(kept) := convert.checked(u64, value.point + convert.exact(s64, math.min(places, PLACES_MAX))) {
        value.round(kept);
    } else {
        *value = .{};
    }
};

// Floats

/// Powers of ten that both a `f64` and its product with a 53-bit integer's digits keep exact, R-262.
const POWERS: f64[23] = .{
    1e0,
    1e1,
    1e2,
    1e3,
    1e4,
    1e5,
    1e6,
    1e7,
    1e8,
    1e9,
    1e10,
    1e11,
    1e12,
    1e13,
    1e14,
    1e15,
    1e16,
    1e17,
    1e18,
    1e19,
    1e20,
    1e21,
    1e22,
};

/// The parts of a float: `significand` times 2 to the `exponent`.
const Unpacked := struct {
    is_negative: b8;
    significand: u64;
    exponent: s64;
    /// The gap to the next float below is half the one above.
    is_lowest: b8;
};

const exponent_bias := fn(F: type) -> s64 {
    return (s64.(1) << (F.bits - F.significand_bits - 1)) - 1;
};

/// A finite float's parts.
const unpacked := fn(value: $F) -> Unpacked {
    let pattern: u64 = value.to_bits();
    let stored_bits := F.significand_bits - 1;
    let stored := pattern & ((u64.(1) << stored_bits) - 1);
    let field := (pattern >> stored_bits) & ((u64.(1) << (F.bits - F.significand_bits)) - 1);
    let is_normal := field != 0;
    return .{
        is_negative = pattern >> (F.bits - 1) != 0,
        significand = if is_normal { stored | (u64.(1) << stored_bits) } else { stored },
        exponent = convert.exact(s64, if is_normal { field } else { 1 }) - exponent_bias(F) - s64.(stored_bits),
        is_lowest = stored == 0 and field > 1,
    };
};

/// The fewest digits that read back as `parts`, the nearest to it among those: the digits of the number itself, cut
/// where they leave the numbers around it that round to it.
const shortest := fn(parts: Unpacked) -> Decimal {
    let mut exact := Decimal.scaled(parts.significand, parts.exponent);
    let upper := Decimal.scaled(parts.significand * 2 + 1, parts.exponent - 1);
    let lower := if parts.is_lowest {
        Decimal.scaled(parts.significand * 4 - 1, parts.exponent - 2)
    } else {
        Decimal.scaled(parts.significand * 2 - 1, parts.exponent - 1)
    };
    // A bound itself rounds to the even neighbour.
    let is_inclusive := parts.significand % 2 == 0;
    // How far the digits of `upper` have run ahead of the number's: not at all, by one in the last place, or more.
    let mut lead: u8 = 0;
    for at in 0 .. DIGITS_MAX {
        let place := convert.exact(s64, at);
        let kept := place - upper.point + exact.point;
        if kept >= convert.exact(s64, exact.count) {
            return exact;
        }
        let low := lower.digit(place - upper.point + lower.point);
        let middle := exact.digit(kept);
        let high := upper.digit(place);
        let is_last_of_lower := place - upper.point + lower.point + 1 == convert.exact(s64, lower.count);
        let can_cut := low != middle or (is_inclusive and is_last_of_lower);
        if lead == 0 and middle != high {
            lead = if middle + 1 < high { 2 } else { 1 };
        } else if lead == 1 and (middle != 9 or high != 0) {
            lead = 2;
        }
        let can_raise := lead > 0 and (is_inclusive or lead > 1 or at + 1 < upper.count);
        if can_cut or can_raise {
            let count := convert.exact(u64, kept + 1);
            if can_cut and can_raise {
                exact.round(count);
            } else {
                exact.cut(count, can_raise);
            }
            return exact;
        }
    }
    return exact;
};

/// Digits every `F` reads back apart, so a text of at most as many that reads back is the shortest one.
const digits_apart := fn(F: type) -> u64 {
    return if F == f64 { 15 } else { 6 };
};

/// `value` as an integer over a small power of ten, which most floats a program writes down are. It writes `found` and
/// says so, and leaves it alone otherwise.
const shortest_quick := fn(value: $F, parts: Unpacked, found: *mut Decimal) -> b8 {
    if F == f16 {
        return false;
    } else {
        let magnitude := convert.exact(f64, value) * (if parts.is_negative { -1.0 } else { 1.0 });
        let places_max := digits_apart(F);
        for places in 0 ..= places_max {
            let scaled := magnitude * POWERS[places];
            if scaled >= POWERS[places_max] {
                return false;
            }
            let whole := convert.round_nearest(u64, scaled);
            // Both sides of the division are exact in `F`, so it rounds once, as reading the text does.
            let read := convert.round_nearest(F, whole) / convert.round_nearest(F, POWERS[places]);
            if convert.exact(f64, read) == magnitude {
                *found = Decimal.from(whole);
                found.point -= if found.count > 0 { convert.exact(s64, places) } else { 0 };
                return true;
            }
        }
        return false;
    }
};

/// The shortest text that reads back to the same bits, or `precision` digits behind the point, always positional.
pub const float_write := fn(out: *mut io.Writer, value: $F, options: text.Options) -> Result(void, error.Error)
requires is_float(F) and options.form != .hexadecimal
{
    let pattern := convert.bits(value);
    if is_unbounded(value) {
        let is_number := (pattern & significand_mask(F)) == 0;
        let name := if not is_number { "nan" } else if parts_negative(value) { "-inf" } else { "inf" };
        let mut aligned := options;
        aligned.alignment = .some(options.alignment.or(.right));
        return text_write(out, name, aligned);
    }
    let parts := unpacked(value);
    let mut digits: Decimal = .{};
    let mut places: u64 = 0;
    if let .some(precision) := options.precision {
        digits = Decimal.scaled(parts.significand, parts.exponent);
        digits.round_places(precision);
        places = precision;
    } else {
        let is_quick := shortest_quick(value, parts, &mut digits);
        if not is_quick and parts.significand != 0 {
            digits = shortest(parts);
        }
        places = convert.saturate(u64, math.max(convert.exact(s64, digits.count) - digits.point, 1));
    }
    return positional_write(out, &digits, parts.is_negative, places, options);
};

const is_float := fn(F: type) -> b8 {
    return F == f16 or F == f32 or F == f64;
};

const significand_mask := fn(F: type) -> F.Bits {
    return (F.Bits.(1) << (F.significand_bits - 1)) - 1;
};

const infinity_of := fn(F: type) -> F {
    return F.infinity;
};

const parts_negative := fn(value: $F) -> b8 {
    return value.to_bits() >> (F.bits - 1) != 0;
};

/// An infinity or a NaN: every bit of the exponent set.
const is_unbounded := fn(value: $F) -> b8 {
    let field := F.infinity.to_bits();
    return (value.to_bits() & field) == field;
};

/// The digits of `digits` from the `from`th up to the `to`th as characters, a chunk at a time.
const digits_write := fn(out: *mut io.Writer, digits: *Decimal, from: u64, to: u64) -> Result(void, error.Error) {
    let mut chunk: u8[DIGIT_CHUNK_BYTES] = .{};
    let mut at := from;
    while at < to limit iterations DIGITS_MAX / DIGIT_CHUNK_BYTES + 1 {
        let step := math.min(to - at, DIGIT_CHUNK_BYTES);
        for index in 0 .. step {
            chunk[index] = digits.digits[at + index] + '0';
        }
        out.write(chunk[..step])!;
        at += step;
    }
};

const DIGIT_CHUNK_BYTES: u64 = 32;

/// `digits` with `places` of them behind the point.
const positional_write := fn(
    out: *mut io.Writer,
    digits: *Decimal,
    is_negative: b8,
    places: u64,
    options: text.Options,
) -> Result(void, error.Error) {
    let before := convert.saturate(u64, digits.point);
    let whole := math.max(before, 1);
    let sign: u64 = if is_negative { 1 } else { 0 };
    let count := math.add_saturate(sign + whole, if places > 0 { math.add_saturate(places, 1) } else { 0 });
    let padding := padding_of(options, count, .right);
    fill_write(out, options.fill, padding.before)!;
    if is_negative {
        out.write('-')!;
    }

    let whole_digits := math.min(before, digits.count);
    digits_write(out, digits, 0, whole_digits)!;
    zeros_write(out, whole - whole_digits)!;
    if places > 0 {
        out.write('.')!;
        let zeros := math.min(convert.saturate(u64, -digits.point), places);
        zeros_write(out, zeros)!;
        let rest := math.min(digits.count - whole_digits, places - zeros);
        digits_write(out, digits, whole_digits, whole_digits + rest)!;
        zeros_write(out, places - zeros - rest)!;
    }
    return fill_write(out, options.fill, padding.after);
};

// Reading floats

/// `significand` times 2 to the `exponent` in the nearest `F`, a half to the even one. `is_cut` says that a little more
/// than that was read. `.none` past the range.
const packed := fn(F: type, significand: u64, exponent: s64, is_cut: b8) -> ?F {
    if significand == 0 {
        return F.zero;
    }
    let shift := bits.leading_zeros(significand);
    let full := significand << shift;
    // The number is 1.xxx times 2 to the `power`.
    let power := exponent + 63 - convert.exact(s64, shift);
    let least := 1 - exponent_bias(F);
    let dropped := 64 - s64.(F.significand_bits) + math.max(least - power, 0);
    if dropped > 64 {
        return F.zero;
    }
    let places := convert.exact(u64, dropped);
    let kept: u64 = if places == 64 { 0 } else { full >> places };
    let rest := if places == 64 { full } else { full & ((u64.(1) << places) - 1) };
    let half: u64 = u64.(1) << (places - 1);
    let rounds_up := rest > half or (rest == half and (is_cut or kept % 2 == 1));
    // A carry out of the significand lands in the exponent, which is the next power of two.
    let field := convert.exact(u64, math.max(power, least) - least);
    if field > convert.exact(u64, 2 * exponent_bias(F)) {
        return .none;
    }
    let pattern := (field << (F.significand_bits - 1)) + kept + (if rounds_up { 1 } else { 0 });
    if pattern >= F.infinity.to_bits() {
        return .none;
    }
    return F.from_bits(convert.truncate(F.Bits, pattern));
};

/// Room for the digits of a `Decimal`, 42 words, or for 5 to the 1130th, 41, and for one word more to divide in.
const WORDS_MAX: u64 = 43;

/// The most decimal digits that one word always holds.
const WORD_DIGITS: u64 = 19;
/// 5 to the 27th, the highest power of it that one word holds.
const FIVES: u64 = 7_450_580_596_923_828_125;
const FIVES_POWER: u64 = 27;

/// A whole number, its lowest word first and its highest one not 0.
const Whole := struct {
    /// Only the first `count` are written, and every reader stops there.
    words: u64[WORDS_MAX] = .{};
    count: u64 = 0;
};

const Whole.multiply_add := fn(value: *mut Whole, factor: u64, addend: u64) {
    let mut carry := addend;
    for index in 0 .. value.count {
        let product := u128.(value.words[index]) * factor + carry;
        value.words[index] = convert.truncate(u64, product);
        carry = convert.truncate(u64, product >> 64);
    }
    if carry > 0 {
        value.words[value.count] = carry;
        value.count += 1;
    }
};

const Whole.multiply_fives := fn(value: *mut Whole, power: u64) {
    let mut left := power;
    while left >= FIVES_POWER limit none {
        value.multiply_add(FIVES, 0);
        left -= FIVES_POWER;
    }
    let mut rest: u64 = 1;
    for _ in 0 .. left {
        rest *= 5;
    }
    value.multiply_add(rest, 0);
};

/// Moves the highest bit to `room` places below the top of word `count - 1` and returns how far.
const Whole.lift := fn(value: *mut Whole, count: u64, room: u64 = 0) -> u64
requires value.count > 0 and count >= value.count and count <= WORDS_MAX
{
    let distance := (count - value.count) * 64 + bits.leading_zeros(value.words[value.count - 1]) - room;
    let moved := distance / 64;
    let places := distance % 64;
    let mut index := count;
    while index > 0 limit iterations WORDS_MAX {
        index -= 1;
        let high: u64 = if index >= moved { value.words[index - moved] } else { 0 };
        let low: u64 = if index > moved { value.words[index - moved - 1] } else { 0 };
        value.words[index] = convert.truncate(u64, (((u128.(high) << 64) | low) << places) >> 64);
    }
    value.count = count;
    return distance;
};

const Whole.compare := fn(left: *Whole, right: *Whole) -> Order {
    if left.count != right.count {
        return if left.count < right.count { .less } else { .greater };
    }
    let mut index := left.count;
    while index > 0 limit iterations WORDS_MAX {
        index -= 1;
        if left.words[index] != right.words[index] {
            return if left.words[index] < right.words[index] { .less } else { .greater };
        }
    }
    return .equal;
};

/// The nearest `F`, `.none` past its range: the exact quotient's first 64 bits, rounded. A short text such as `1e-323`
/// takes 80 products of one word, and 800 digits under 1,900, however many more were read.
const decimal_packed := fn(F: type, digits: *Decimal) -> ?F {
    // The widest range is that of `f64`: 1.8e308 down to 4.9e-324.
    if digits.count == 0 or digits.point < -330 {
        return F.zero;
    }
    if digits.point > 310 {
        return .none;
    }
    let mut dividend: Whole = .{};
    let mut read: u64 = 0;
    while read < digits.count limit iterations DIGITS_MAX {
        let end := math.min(read + WORD_DIGITS, digits.count);
        let mut part: u64 = 0;
        let mut factor: u64 = 1;
        for index in read .. end {
            part = part * 10 + digits.digits[index];
            factor *= 10;
        }
        dividend.multiply_add(factor, part);
        read = end;
    }
    // Ten to a power is five to it times two to it, and the twos go into the exponent.
    let scale := digits.point - convert.exact(s64, digits.count);
    let mut divisor: Whole = .{};
    divisor.multiply_add(1, 1);
    if scale >= 0 {
        dividend.multiply_fives(convert.exact(u64, scale));
    } else {
        divisor.multiply_fives(convert.exact(u64, -scale));
    }

    // Both to the same length, so that they are less than a factor of two apart. Then one word more, less one bit where
    // the dividend is the larger one, and the quotient fills 64 bits.
    let count := math.max(dividend.count, divisor.count);
    let divisor_places := divisor.lift(count);
    let mut dividend_places := dividend.lift(count);
    let room: u64 = if dividend.compare(&divisor) == .less { 0 } else { 1 };
    dividend_places += dividend.lift(count + 1, room);
    let (significand, has_rest) := quotient_of(&dividend, &divisor);
    let exponent := scale + convert.exact(s64, divisor_places) - convert.exact(s64, dividend_places);
    return packed(F, significand, exponent, has_rest or digits.is_cut);
};

/// One word's quotient, and whether something is left. The first words give it or up to two more, since the divisor's
/// highest bit is set: Knuth, "The Art of Computer Programming", volume 2, section 4.3.1, theorem B.
const quotient_of := fn(dividend: *Whole, divisor: *Whole) -> (u64, b8)
requires divisor.count > 0 and dividend.count == divisor.count + 1 and divisor.words[divisor.count - 1] >> 63 == 1
{
    let first := (u128.(dividend.words[divisor.count]) << 64) | dividend.words[divisor.count - 1];
    let mut quotient := convert.saturate(u64, first / divisor.words[divisor.count - 1]);
    loop limit iterations 3 {
        let mut product := *divisor;
        product.multiply_add(quotient, 0);
        let order := dividend.compare(&product);
        if order != .less {
            return (quotient, order == .greater);
        }
        quotient -= 1;
    }
};

/// Where a read exponent stops growing: past every float's range by more digits than a text can hold to bring it back,
/// and with room in 64 bits to add their count.
const EXPONENT_MAX: s64 = 100_000_000_000_000_000;

/// A float's digits as they are read: the first of them in `leading`, all that matter in `digits`.
const FloatText := struct {
    digits: Decimal = .{};
    leading: u64 = 0;
    /// How many digits stood behind the point.
    behind: s64 = 0;
};

const FloatText.push := fn(read: *mut FloatText, digit: u8, is_behind: b8) {
    if read.digits.count > 0 or digit > 0 {
        read.digits.push(digit);
        read.digits.point += if is_behind { 0 } else { 1 };
        if read.digits.count <= digits_apart(f64) {
            read.leading = read.leading * 10 + digit;
        }
    } else if is_behind {
        read.digits.point -= 1;
    }
    read.behind += if is_behind { 1 } else { 0 };
};

/// The float `source` starts with, and the text after it: digits with a fraction, an exponent or both, `inf` or `nan`,
/// and a `-` before any of them. Hexadecimal, `0x1.8p3`, where the options read it.
pub const float_prefix := fn(F: type, source: String, options: ParseOptions) -> Result((F, String), convert.ParseError)
requires is_float(F)
{
    let bytes := source.bytes();
    if bytes.count == 0 {
        return .error(.empty);
    }
    let is_negative := bytes[0] == '-';
    let start: u64 = if is_negative { 1 } else { 0 };
    if text.starts_with(source[start..], "inf") {
        return .value((signed(infinity_of(F), is_negative), source[start + 3..]));
    }
    if text.starts_with(source[start..], "nan") {
        return .value((signed(F.nan, is_negative), source[start + 3..]));
    }
    let (radix, digits_start) := radix_read(bytes, start, options.radix);
    let (magnitude, end) := switch radix {
        case .auto, .decimal: { decimal_read(F, bytes, digits_start, options)! };
        case .hexadecimal: { bits_read(F, bytes, digits_start, 4, options)! };
        case .octal: { bits_read(F, bytes, digits_start, 3, options)! };
        case .binary: { bits_read(F, bytes, digits_start, 1, options)! };
    };
    return .value((signed(magnitude, is_negative), source[end..]));
};

const signed := fn(magnitude: $F, is_negative: b8) -> F {
    if not is_negative {
        return magnitude;
    }
    return F.from_bits(magnitude.to_bits() | (F.Bits.(1) << (F.bits - 1)));
};

const decimal_read := fn(
    F: type,
    bytes: Slice(*u8),
    start: u64,
    options: ParseOptions,
) -> Result((F, u64), convert.ParseError) {
    let mut read: FloatText = .{};
    let mut at := digits_read(bytes, start, options, false, &mut read)!;
    if at < bytes.count and bytes[at] == '.' and digit_at(bytes, at + 1, 10) is .some(_) {
        at = digits_read(bytes, at + 1, options, true, &mut read)!;
    }
    let (exponent, end) := exponent_read(bytes, at, 'e', options);
    // Few digits and a small power of ten are both exact, so one operation rounds as the text does. `leading` and
    // `behind` count the zeros at the end too, so this is asked before they are cut off.
    let scale := exponent - read.behind;
    let is_short := read.digits.count <= digits_apart(F);
    if F != f16 and is_short and math.abs(scale) <= convert.exact(s64, if F == f64 { 22 } else { 10 }) {
        let power := convert.round_nearest(F, POWERS[convert.exact(u64, math.abs(scale))]);
        let whole_part := convert.round_nearest(F, read.leading);
        return .value((if scale < 0 { whole_part / power } else { whole_part * power }, end));
    }
    read.digits.trim();
    read.digits.point += if read.digits.count > 0 { exponent } else { 0 };
    let .some(value) := decimal_packed(F, &read.digits) else {
        return .error(.overflow);
    };
    return .value((value, end));
};

/// Reads a run of decimal digits into `read` and returns the byte after it.
const digits_read := fn(
    bytes: Slice(*u8),
    start: u64,
    options: ParseOptions,
    is_behind: b8,
    read: *mut FloatText,
) -> Result(u64, convert.ParseError) {
    let mut at := start;
    loop limit none {
        if let .some(digit) := digit_at(bytes, at, 10) {
            read.push(digit, is_behind);
        } else if not is_separator(bytes, at, 10, options) {
            break;
        }
        at += 1;
    }
    return if at == start { .error(.invalid(at)) } else { .value(at) };
};

/// The exponent behind `mark` and the byte after it, 0 where none stands: a mark without digits belongs to the rest.
const exponent_read := fn(bytes: Slice(*u8), start: u64, mark: u8, options: ParseOptions) -> (s64, u64) {
    if start >= bytes.count or text.to_ascii_lower(bytes[start]) != mark {
        return (0, start);
    }
    let is_signed := start + 1 < bytes.count and (bytes[start + 1] == '-' or bytes[start + 1] == '+');
    let is_negative := is_signed and bytes[start + 1] == '-';
    let digits_start := start + (if is_signed { 2 } else { 1 });
    let mut at := digits_start;
    let mut exponent: s64 = 0;
    loop limit none {
        if let .some(digit) := digit_at(bytes, at, 10) {
            exponent = math.min(exponent * 10 + digit, EXPONENT_MAX);
        } else if not is_separator(bytes, at, 10, options) {
            break;
        }
        at += 1;
    }
    if at == digits_start {
        return (0, start);
    }
    return (if is_negative { -exponent } else { exponent }, at);
};

/// Digits of `digit_bits` bits each, as many as there are. Only hexadecimal ones take a point and an exponent.
const bits_read := fn(
    F: type,
    bytes: Slice(*u8),
    start: u64,
    digit_bits: u8,
    options: ParseOptions,
) -> Result((F, u64), convert.ParseError) {
    let radix := u8.(1) << digit_bits;
    let is_hexadecimal := digit_bits == 4;
    let mut significand: u64 = 0;
    let mut exponent: s64 = 0;
    let mut is_cut := false;
    let mut is_behind := false;
    let mut at := start;
    loop limit none {
        if let .some(digit) := digit_at(bytes, at, radix) {
            if (significand >> (64 - digit_bits)) == 0 {
                significand = (significand << digit_bits) | digit;
                exponent -= if is_behind { digit_bits } else { 0 };
            } else {
                is_cut = is_cut or digit > 0;
                exponent += if is_behind { 0 } else { digit_bits };
            }
        } else if is_hexadecimal and not is_behind and at > start and at < bytes.count and bytes[at] == '.' and
            digit_at(bytes, at + 1, radix) is .some(_)
            {
                is_behind = true;
            } else if not is_separator(bytes, at, radix, options) {
                break;
            }
        at += 1;
    }
    if at == start {
        return .error(.invalid(at));
    }
    let (binary, end) := if is_hexadecimal { exponent_read(bytes, at, 'p', options) } else { (s64.(0), at) };
    let .some(value) := packed(F, significand, exponent + binary, is_cut) else {
        return .error(.overflow);
    };
    return .value((value, end));
};

pub const float_parse := fn(F: type, source: String, options: ParseOptions) -> Result(F, convert.ParseError)
requires is_float(F)
{
    return all_read(source, float_prefix(F, source, options)!);
};

/// `true` or `false`, and the text after it.
pub const boolean_prefix := fn(source: String) -> Result((b8, String), convert.ParseError) {
    if source.count == 0 {
        return .error(.empty);
    }
    if let .some(rest) := text.strip_prefix(source, "true") {
        return .value((true, rest));
    }
    if let .some(rest) := text.strip_prefix(source, "false") {
        return .value((false, rest));
    }
    return .error(.invalid(0));
};

pub const boolean_parse := fn(source: String) -> Result(b8, convert.ParseError) {
    return all_read(source, boolean_prefix(source)!);
};
