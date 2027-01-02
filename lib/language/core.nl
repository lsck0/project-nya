//! The prelude, R-258: every file sees its `pub` declarations without an import. The compiler finds the language
//! items among them by their `@lang` marks, R-401, and the operators and conversions are intrinsics, R-247.
scope core;

const meta := scope "std/meta";

/// The result of every function written without `->`: a struct without fields, whose one value is `.{}`, R-115.
@lang(.void)
pub const void := struct {};

/// The type of `return`, `break`, `continue` and a `loop` without `break`: a union without variants, R-060.
@lang(.noreturn)
pub const noreturn := union {};

/// The one text type, R-107: a read-only view of `count` bytes from `start`, always valid UTF-8. A `"..."` literal is
/// one, its bytes in read-only data with a zero byte after them, outside the count, R-106.
@lang(.string)
pub const String := struct {
    start: *u8;
    count: meta.Count;
};

/// A Unicode scalar value, R-108: `char.from` checks one, and a character literal is one, R-100.
@lang(.char)
@niche(0x110000)
@opaque
pub const char := struct {
    scalar: u32;
};

const SURROGATE_FIRST: u32 = 0xD800;
const SURROGATE_LAST: u32 = 0xDFFF;
const SCALAR_LAST: u32 = 0x10FFFF;

/// The type C's number type `name` is on the target, as wide and as signed, R-304.
@intrinsic("meta.c_type") const c_type: fn(name: String) -> type;

// C's number types, each its own type, which takes a literal as its base does and converts by name alone.
/// C's `char`, R-304.
pub const c_char := pub distinct c_type("char");
/// C's `signed char`, R-304.
pub const c_schar := pub distinct c_type("signed char");
/// C's `unsigned char`, R-304.
pub const c_uchar := pub distinct c_type("unsigned char");
/// C's `short`, R-304.
pub const c_short := pub distinct c_type("short");
/// C's `unsigned short`, R-304.
pub const c_ushort := pub distinct c_type("unsigned short");
/// C's `int`, R-304.
pub const c_int := pub distinct c_type("int");
/// C's `unsigned int`, R-304.
pub const c_uint := pub distinct c_type("unsigned int");
/// C's `long`, R-304.
pub const c_long := pub distinct c_type("long");
/// C's `unsigned long`, R-304.
pub const c_ulong := pub distinct c_type("unsigned long");
/// C's `long long`, R-304.
pub const c_longlong := pub distinct c_type("long long");
/// C's `unsigned long long`, R-304.
pub const c_ulonglong := pub distinct c_type("unsigned long long");
/// C's `float`, R-304.
pub const c_float := pub distinct c_type("float");
/// C's `double`, R-304.
pub const c_double := pub distinct c_type("double");

/// C's `long double`, R-304, whose format is another on each target and none of nya's: it goes to C and comes from C,
/// lies in memory as C has it, and has no operator, no literal and no conversion. `meta.zero` gives its zero.
@lang(.c_longdouble) @opaque
pub const c_longdouble := struct {
    bytes: c_type("long double");
};

/// The address of a C function of a function type, `c_fn(fn(value: c_int) -> c_int)`, which only C calls or gives, R-201.
/// One that may be null is optional, `?c_fn(...)`.
@intrinsic("meta.c_fn") pub const c_fn: fn(F: type) -> type;

/// The groups the operators join, tightest first, R-269. The syntax pass reads this literal as data, and nothing
/// evaluates it.
@lang(.precedence)
pub const PRECEDENCE := meta.precedence_groups(
    .{
        .multiply = .{ higher_than = .{ .add } },
        .add = .{ higher_than = .{ .shift } },
        .shift = .{ higher_than = .{ .range } },
        .range = .{ higher_than = .{ .annotation }, associativity = .none },
        .annotation = .{ higher_than = .{ .pipe } },
        .pipe = .{ higher_than = .{ .compare } },
        .compare = .{ higher_than = .{ .equal }, associativity = .none },
        .equal = .{ higher_than = .{ .test }, associativity = .none },
        .test = .{ higher_than = .{ .not } },
        .bit_and = .{ higher_than = .{ .bit_xor } },
        .bit_xor = .{ higher_than = .{ .bit_or } },
        .bit_or = .{ higher_than = .{ .not } },
        .not = .{ higher_than = .{ .and, .or } },
        .and = .{},
        .or = .{},
    },
);

// The integer operators, both operands of one type, R-116: `+ - *`, their wrapping forms `+% -% *%`, R-032, and the
// comparisons on every integer scalar, `/ % & ^ | ~` on the unsigned ones and prefix `-` on the signed ones; `==` and
// `!=` on `b8`, R-030. The shifts of the unsigned ones take a count of any unsigned type and give the type of the value
// they shift.
@precedence(.add) @intrinsic("u8.add") pub const u8.(_ + _): fn(left: u8, right: u8) -> u8;
@precedence(.add) @intrinsic("u8.subtract") pub const u8.(_ - _): fn(left: u8, right: u8) -> u8;
@precedence(.multiply) @intrinsic("u8.multiply") pub const u8.(_ * _): fn(left: u8, right: u8) -> u8;
@precedence(.add) @intrinsic("u8.add_wrap") pub const u8.(_ +% _): fn(left: u8, right: u8) -> u8;
@precedence(.add) @intrinsic("u8.subtract_wrap") pub const u8.(_ -% _): fn(left: u8, right: u8) -> u8;
@precedence(.multiply) @intrinsic("u8.multiply_wrap") pub const u8.(_ *% _): fn(left: u8, right: u8) -> u8;
@precedence(.multiply) @intrinsic("u8.divide") pub const u8.(_ / _): fn(left: u8, right: u8) -> u8;
@precedence(.multiply) @intrinsic("u8.remainder") pub const u8.(_ % _): fn(left: u8, right: u8) -> u8;
@precedence(.bit_and) @intrinsic("u8.bit_and") pub const u8.(_ & _): fn(left: u8, right: u8) -> u8;
@precedence(.bit_xor) @intrinsic("u8.bit_xor") pub const u8.(_ ^ _): fn(left: u8, right: u8) -> u8;
@precedence(.bit_or) @intrinsic("u8.bit_or") pub const u8.(_ | _): fn(left: u8, right: u8) -> u8;
@intrinsic("u8.bit_not") pub const u8.(~_): fn(value: u8) -> u8;
@precedence(.shift) @intrinsic("u8.shift_left") pub const u8.(_ << _): fn(value: u8, count: $U) -> u8
requires U: Unsigned;
@precedence(.shift) @intrinsic("u8.shift_right") pub const u8.(_ >> _): fn(value: u8, count: $U) -> u8
requires U: Unsigned;
@precedence(.equal) @intrinsic("u8.equal") pub const u8.(_ == _): fn(left: u8, right: u8) -> b8;
@precedence(.equal) @intrinsic("u8.not_equal") pub const u8.(_ != _): fn(left: u8, right: u8) -> b8;
@precedence(.compare) @intrinsic("u8.compare_less") pub const u8.(_ < _): fn(left: u8, right: u8) -> b8;
@precedence(.compare) @intrinsic("u8.compare_less_equal") pub const u8.(_ <= _): fn(left: u8, right: u8) -> b8;
@precedence(.compare) @intrinsic("u8.compare_greater") pub const u8.(_ > _): fn(left: u8, right: u8) -> b8;
@precedence(.compare) @intrinsic("u8.compare_greater_equal") pub const u8.(_ >= _): fn(left: u8, right: u8) -> b8;

@precedence(.add) @intrinsic("u16.add") pub const u16.(_ + _): fn(left: u16, right: u16) -> u16;
@precedence(.add) @intrinsic("u16.subtract") pub const u16.(_ - _): fn(left: u16, right: u16) -> u16;
@precedence(.multiply) @intrinsic("u16.multiply") pub const u16.(_ * _): fn(left: u16, right: u16) -> u16;
@precedence(.add) @intrinsic("u16.add_wrap") pub const u16.(_ +% _): fn(left: u16, right: u16) -> u16;
@precedence(.add) @intrinsic("u16.subtract_wrap") pub const u16.(_ -% _): fn(left: u16, right: u16) -> u16;
@precedence(.multiply) @intrinsic("u16.multiply_wrap") pub const u16.(_ *% _): fn(left: u16, right: u16) -> u16;
@precedence(.multiply) @intrinsic("u16.divide") pub const u16.(_ / _): fn(left: u16, right: u16) -> u16;
@precedence(.multiply) @intrinsic("u16.remainder") pub const u16.(_ % _): fn(left: u16, right: u16) -> u16;
@precedence(.bit_and) @intrinsic("u16.bit_and") pub const u16.(_ & _): fn(left: u16, right: u16) -> u16;
@precedence(.bit_xor) @intrinsic("u16.bit_xor") pub const u16.(_ ^ _): fn(left: u16, right: u16) -> u16;
@precedence(.bit_or) @intrinsic("u16.bit_or") pub const u16.(_ | _): fn(left: u16, right: u16) -> u16;
@intrinsic("u16.bit_not") pub const u16.(~_): fn(value: u16) -> u16;
@precedence(.shift) @intrinsic("u16.shift_left") pub const u16.(_ << _): fn(value: u16, count: $U) -> u16
requires U: Unsigned;
@precedence(.shift) @intrinsic("u16.shift_right") pub const u16.(_ >> _): fn(value: u16, count: $U) -> u16
requires U: Unsigned;
@precedence(.equal) @intrinsic("u16.equal") pub const u16.(_ == _): fn(left: u16, right: u16) -> b8;
@precedence(.equal) @intrinsic("u16.not_equal") pub const u16.(_ != _): fn(left: u16, right: u16) -> b8;
@precedence(.compare) @intrinsic("u16.compare_less") pub const u16.(_ < _): fn(left: u16, right: u16) -> b8;
@precedence(.compare) @intrinsic("u16.compare_less_equal") pub const u16.(_ <= _): fn(left: u16, right: u16) -> b8;
@precedence(.compare) @intrinsic("u16.compare_greater") pub const u16.(_ > _): fn(left: u16, right: u16) -> b8;
@precedence(.compare) @intrinsic("u16.compare_greater_equal") pub const u16.(_ >= _): fn(left: u16, right: u16) -> b8;

@precedence(.add) @intrinsic("u32.add") pub const u32.(_ + _): fn(left: u32, right: u32) -> u32;
@precedence(.add) @intrinsic("u32.subtract") pub const u32.(_ - _): fn(left: u32, right: u32) -> u32;
@precedence(.multiply) @intrinsic("u32.multiply") pub const u32.(_ * _): fn(left: u32, right: u32) -> u32;
@precedence(.add) @intrinsic("u32.add_wrap") pub const u32.(_ +% _): fn(left: u32, right: u32) -> u32;
@precedence(.add) @intrinsic("u32.subtract_wrap") pub const u32.(_ -% _): fn(left: u32, right: u32) -> u32;
@precedence(.multiply) @intrinsic("u32.multiply_wrap") pub const u32.(_ *% _): fn(left: u32, right: u32) -> u32;
@precedence(.multiply) @intrinsic("u32.divide") pub const u32.(_ / _): fn(left: u32, right: u32) -> u32;
@precedence(.multiply) @intrinsic("u32.remainder") pub const u32.(_ % _): fn(left: u32, right: u32) -> u32;
@precedence(.bit_and) @intrinsic("u32.bit_and") pub const u32.(_ & _): fn(left: u32, right: u32) -> u32;
@precedence(.bit_xor) @intrinsic("u32.bit_xor") pub const u32.(_ ^ _): fn(left: u32, right: u32) -> u32;
@precedence(.bit_or) @intrinsic("u32.bit_or") pub const u32.(_ | _): fn(left: u32, right: u32) -> u32;
@intrinsic("u32.bit_not") pub const u32.(~_): fn(value: u32) -> u32;
@precedence(.shift) @intrinsic("u32.shift_left") pub const u32.(_ << _): fn(value: u32, count: $U) -> u32
requires U: Unsigned;
@precedence(.shift) @intrinsic("u32.shift_right") pub const u32.(_ >> _): fn(value: u32, count: $U) -> u32
requires U: Unsigned;
@precedence(.equal) @intrinsic("u32.equal") pub const u32.(_ == _): fn(left: u32, right: u32) -> b8;
@precedence(.equal) @intrinsic("u32.not_equal") pub const u32.(_ != _): fn(left: u32, right: u32) -> b8;
@precedence(.compare) @intrinsic("u32.compare_less") pub const u32.(_ < _): fn(left: u32, right: u32) -> b8;
@precedence(.compare) @intrinsic("u32.compare_less_equal") pub const u32.(_ <= _): fn(left: u32, right: u32) -> b8;
@precedence(.compare) @intrinsic("u32.compare_greater") pub const u32.(_ > _): fn(left: u32, right: u32) -> b8;
@precedence(.compare) @intrinsic("u32.compare_greater_equal") pub const u32.(_ >= _): fn(left: u32, right: u32) -> b8;

@precedence(.add) @intrinsic("u64.add") pub const u64.(_ + _): fn(left: u64, right: u64) -> u64;
@precedence(.add) @intrinsic("u64.subtract") pub const u64.(_ - _): fn(left: u64, right: u64) -> u64;
@precedence(.multiply) @intrinsic("u64.multiply") pub const u64.(_ * _): fn(left: u64, right: u64) -> u64;
@precedence(.add) @intrinsic("u64.add_wrap") pub const u64.(_ +% _): fn(left: u64, right: u64) -> u64;
@precedence(.add) @intrinsic("u64.subtract_wrap") pub const u64.(_ -% _): fn(left: u64, right: u64) -> u64;
@precedence(.multiply) @intrinsic("u64.multiply_wrap") pub const u64.(_ *% _): fn(left: u64, right: u64) -> u64;
@precedence(.multiply) @intrinsic("u64.divide") pub const u64.(_ / _): fn(left: u64, right: u64) -> u64;
@precedence(.multiply) @intrinsic("u64.remainder") pub const u64.(_ % _): fn(left: u64, right: u64) -> u64;
@precedence(.bit_and) @intrinsic("u64.bit_and") pub const u64.(_ & _): fn(left: u64, right: u64) -> u64;
@precedence(.bit_xor) @intrinsic("u64.bit_xor") pub const u64.(_ ^ _): fn(left: u64, right: u64) -> u64;
@precedence(.bit_or) @intrinsic("u64.bit_or") pub const u64.(_ | _): fn(left: u64, right: u64) -> u64;
@intrinsic("u64.bit_not") pub const u64.(~_): fn(value: u64) -> u64;
@precedence(.shift) @intrinsic("u64.shift_left") pub const u64.(_ << _): fn(value: u64, count: $U) -> u64
requires U: Unsigned;
@precedence(.shift) @intrinsic("u64.shift_right") pub const u64.(_ >> _): fn(value: u64, count: $U) -> u64
requires U: Unsigned;
@precedence(.equal) @intrinsic("u64.equal") pub const u64.(_ == _): fn(left: u64, right: u64) -> b8;
@precedence(.equal) @intrinsic("u64.not_equal") pub const u64.(_ != _): fn(left: u64, right: u64) -> b8;
@precedence(.compare) @intrinsic("u64.compare_less") pub const u64.(_ < _): fn(left: u64, right: u64) -> b8;
@precedence(.compare) @intrinsic("u64.compare_less_equal") pub const u64.(_ <= _): fn(left: u64, right: u64) -> b8;
@precedence(.compare) @intrinsic("u64.compare_greater") pub const u64.(_ > _): fn(left: u64, right: u64) -> b8;
@precedence(.compare) @intrinsic("u64.compare_greater_equal") pub const u64.(_ >= _): fn(left: u64, right: u64) -> b8;

@precedence(.add) @intrinsic("u128.add") pub const u128.(_ + _): fn(left: u128, right: u128) -> u128;
@precedence(.add) @intrinsic("u128.subtract") pub const u128.(_ - _): fn(left: u128, right: u128) -> u128;
@precedence(.multiply) @intrinsic("u128.multiply") pub const u128.(_ * _): fn(left: u128, right: u128) -> u128;
@precedence(.add) @intrinsic("u128.add_wrap") pub const u128.(_ +% _): fn(left: u128, right: u128) -> u128;
@precedence(.add) @intrinsic("u128.subtract_wrap") pub const u128.(_ -% _): fn(left: u128, right: u128) -> u128;
@precedence(.multiply) @intrinsic("u128.multiply_wrap") pub const u128.(_ *% _): fn(left: u128, right: u128) -> u128;
@precedence(.multiply) @intrinsic("u128.divide") pub const u128.(_ / _): fn(left: u128, right: u128) -> u128;
@precedence(.multiply) @intrinsic("u128.remainder") pub const u128.(_ % _): fn(left: u128, right: u128) -> u128;
@precedence(.bit_and) @intrinsic("u128.bit_and") pub const u128.(_ & _): fn(left: u128, right: u128) -> u128;
@precedence(.bit_xor) @intrinsic("u128.bit_xor") pub const u128.(_ ^ _): fn(left: u128, right: u128) -> u128;
@precedence(.bit_or) @intrinsic("u128.bit_or") pub const u128.(_ | _): fn(left: u128, right: u128) -> u128;
@intrinsic("u128.bit_not") pub const u128.(~_): fn(value: u128) -> u128;
@precedence(.shift) @intrinsic("u128.shift_left") pub const u128.(_ << _): fn(value: u128, count: $U) -> u128
requires U: Unsigned;
@precedence(.shift) @intrinsic("u128.shift_right") pub const u128.(_ >> _): fn(value: u128, count: $U) -> u128
requires U: Unsigned;
@precedence(.equal) @intrinsic("u128.equal") pub const u128.(_ == _): fn(left: u128, right: u128) -> b8;
@precedence(.equal) @intrinsic("u128.not_equal") pub const u128.(_ != _): fn(left: u128, right: u128) -> b8;
@precedence(.compare) @intrinsic("u128.compare_less") pub const u128.(_ < _): fn(left: u128, right: u128) -> b8;
@precedence(.compare) @intrinsic("u128.compare_less_equal") pub const u128.(_ <= _): fn(left: u128, right: u128) -> b8;
@precedence(.compare) @intrinsic("u128.compare_greater") pub const u128.(_ > _): fn(left: u128, right: u128) -> b8;
@precedence(.compare) @intrinsic("u128.compare_greater_equal") pub const u128.(_ >= _): fn(
    left: u128,
    right: u128,
) -> b8;

@precedence(.add) @intrinsic("s8.add") pub const s8.(_ + _): fn(left: s8, right: s8) -> s8;
@precedence(.add) @intrinsic("s8.subtract") pub const s8.(_ - _): fn(left: s8, right: s8) -> s8;
@precedence(.multiply) @intrinsic("s8.multiply") pub const s8.(_ * _): fn(left: s8, right: s8) -> s8;
@precedence(.add) @intrinsic("s8.add_wrap") pub const s8.(_ +% _): fn(left: s8, right: s8) -> s8;
@precedence(.add) @intrinsic("s8.subtract_wrap") pub const s8.(_ -% _): fn(left: s8, right: s8) -> s8;
@precedence(.multiply) @intrinsic("s8.multiply_wrap") pub const s8.(_ *% _): fn(left: s8, right: s8) -> s8;
@intrinsic("s8.negate") pub const s8.(-_): fn(value: s8) -> s8;
@precedence(.equal) @intrinsic("s8.equal") pub const s8.(_ == _): fn(left: s8, right: s8) -> b8;
@precedence(.equal) @intrinsic("s8.not_equal") pub const s8.(_ != _): fn(left: s8, right: s8) -> b8;
@precedence(.compare) @intrinsic("s8.compare_less") pub const s8.(_ < _): fn(left: s8, right: s8) -> b8;
@precedence(.compare) @intrinsic("s8.compare_less_equal") pub const s8.(_ <= _): fn(left: s8, right: s8) -> b8;
@precedence(.compare) @intrinsic("s8.compare_greater") pub const s8.(_ > _): fn(left: s8, right: s8) -> b8;
@precedence(.compare) @intrinsic("s8.compare_greater_equal") pub const s8.(_ >= _): fn(left: s8, right: s8) -> b8;

@precedence(.add) @intrinsic("s16.add") pub const s16.(_ + _): fn(left: s16, right: s16) -> s16;
@precedence(.add) @intrinsic("s16.subtract") pub const s16.(_ - _): fn(left: s16, right: s16) -> s16;
@precedence(.multiply) @intrinsic("s16.multiply") pub const s16.(_ * _): fn(left: s16, right: s16) -> s16;
@precedence(.add) @intrinsic("s16.add_wrap") pub const s16.(_ +% _): fn(left: s16, right: s16) -> s16;
@precedence(.add) @intrinsic("s16.subtract_wrap") pub const s16.(_ -% _): fn(left: s16, right: s16) -> s16;
@precedence(.multiply) @intrinsic("s16.multiply_wrap") pub const s16.(_ *% _): fn(left: s16, right: s16) -> s16;
@intrinsic("s16.negate") pub const s16.(-_): fn(value: s16) -> s16;
@precedence(.equal) @intrinsic("s16.equal") pub const s16.(_ == _): fn(left: s16, right: s16) -> b8;
@precedence(.equal) @intrinsic("s16.not_equal") pub const s16.(_ != _): fn(left: s16, right: s16) -> b8;
@precedence(.compare) @intrinsic("s16.compare_less") pub const s16.(_ < _): fn(left: s16, right: s16) -> b8;
@precedence(.compare) @intrinsic("s16.compare_less_equal") pub const s16.(_ <= _): fn(left: s16, right: s16) -> b8;
@precedence(.compare) @intrinsic("s16.compare_greater") pub const s16.(_ > _): fn(left: s16, right: s16) -> b8;
@precedence(.compare) @intrinsic("s16.compare_greater_equal") pub const s16.(_ >= _): fn(left: s16, right: s16) -> b8;

@precedence(.add) @intrinsic("s32.add") pub const s32.(_ + _): fn(left: s32, right: s32) -> s32;
@precedence(.add) @intrinsic("s32.subtract") pub const s32.(_ - _): fn(left: s32, right: s32) -> s32;
@precedence(.multiply) @intrinsic("s32.multiply") pub const s32.(_ * _): fn(left: s32, right: s32) -> s32;
@precedence(.add) @intrinsic("s32.add_wrap") pub const s32.(_ +% _): fn(left: s32, right: s32) -> s32;
@precedence(.add) @intrinsic("s32.subtract_wrap") pub const s32.(_ -% _): fn(left: s32, right: s32) -> s32;
@precedence(.multiply) @intrinsic("s32.multiply_wrap") pub const s32.(_ *% _): fn(left: s32, right: s32) -> s32;
@intrinsic("s32.negate") pub const s32.(-_): fn(value: s32) -> s32;
@precedence(.equal) @intrinsic("s32.equal") pub const s32.(_ == _): fn(left: s32, right: s32) -> b8;
@precedence(.equal) @intrinsic("s32.not_equal") pub const s32.(_ != _): fn(left: s32, right: s32) -> b8;
@precedence(.compare) @intrinsic("s32.compare_less") pub const s32.(_ < _): fn(left: s32, right: s32) -> b8;
@precedence(.compare) @intrinsic("s32.compare_less_equal") pub const s32.(_ <= _): fn(left: s32, right: s32) -> b8;
@precedence(.compare) @intrinsic("s32.compare_greater") pub const s32.(_ > _): fn(left: s32, right: s32) -> b8;
@precedence(.compare) @intrinsic("s32.compare_greater_equal") pub const s32.(_ >= _): fn(left: s32, right: s32) -> b8;

@precedence(.add) @intrinsic("s64.add") pub const s64.(_ + _): fn(left: s64, right: s64) -> s64;
@precedence(.add) @intrinsic("s64.subtract") pub const s64.(_ - _): fn(left: s64, right: s64) -> s64;
@precedence(.multiply) @intrinsic("s64.multiply") pub const s64.(_ * _): fn(left: s64, right: s64) -> s64;
@precedence(.add) @intrinsic("s64.add_wrap") pub const s64.(_ +% _): fn(left: s64, right: s64) -> s64;
@precedence(.add) @intrinsic("s64.subtract_wrap") pub const s64.(_ -% _): fn(left: s64, right: s64) -> s64;
@precedence(.multiply) @intrinsic("s64.multiply_wrap") pub const s64.(_ *% _): fn(left: s64, right: s64) -> s64;
@intrinsic("s64.negate") pub const s64.(-_): fn(value: s64) -> s64;
@precedence(.equal) @intrinsic("s64.equal") pub const s64.(_ == _): fn(left: s64, right: s64) -> b8;
@precedence(.equal) @intrinsic("s64.not_equal") pub const s64.(_ != _): fn(left: s64, right: s64) -> b8;
@precedence(.compare) @intrinsic("s64.compare_less") pub const s64.(_ < _): fn(left: s64, right: s64) -> b8;
@precedence(.compare) @intrinsic("s64.compare_less_equal") pub const s64.(_ <= _): fn(left: s64, right: s64) -> b8;
@precedence(.compare) @intrinsic("s64.compare_greater") pub const s64.(_ > _): fn(left: s64, right: s64) -> b8;
@precedence(.compare) @intrinsic("s64.compare_greater_equal") pub const s64.(_ >= _): fn(left: s64, right: s64) -> b8;

@precedence(.add) @intrinsic("s128.add") pub const s128.(_ + _): fn(left: s128, right: s128) -> s128;
@precedence(.add) @intrinsic("s128.subtract") pub const s128.(_ - _): fn(left: s128, right: s128) -> s128;
@precedence(.multiply) @intrinsic("s128.multiply") pub const s128.(_ * _): fn(left: s128, right: s128) -> s128;
@precedence(.add) @intrinsic("s128.add_wrap") pub const s128.(_ +% _): fn(left: s128, right: s128) -> s128;
@precedence(.add) @intrinsic("s128.subtract_wrap") pub const s128.(_ -% _): fn(left: s128, right: s128) -> s128;
@precedence(.multiply) @intrinsic("s128.multiply_wrap") pub const s128.(_ *% _): fn(left: s128, right: s128) -> s128;
@intrinsic("s128.negate") pub const s128.(-_): fn(value: s128) -> s128;
@precedence(.equal) @intrinsic("s128.equal") pub const s128.(_ == _): fn(left: s128, right: s128) -> b8;
@precedence(.equal) @intrinsic("s128.not_equal") pub const s128.(_ != _): fn(left: s128, right: s128) -> b8;
@precedence(.compare) @intrinsic("s128.compare_less") pub const s128.(_ < _): fn(left: s128, right: s128) -> b8;
@precedence(.compare) @intrinsic("s128.compare_less_equal") pub const s128.(_ <= _): fn(left: s128, right: s128) -> b8;
@precedence(.compare) @intrinsic("s128.compare_greater") pub const s128.(_ > _): fn(left: s128, right: s128) -> b8;
@precedence(.compare) @intrinsic("s128.compare_greater_equal") pub const s128.(_ >= _): fn(
    left: s128,
    right: s128,
) -> b8;

// The float operators, IEEE 754, R-116: `+ - * /`, prefix `-`, which flips the sign, and the comparisons, where a NaN
// is unequal to every value and in order with none. Floats have no `%`.
@precedence(.add) @intrinsic("f32.float_add") pub const f32.(_ + _): fn(left: f32, right: f32) -> f32;
@precedence(.add) @intrinsic("f32.float_subtract") pub const f32.(_ - _): fn(left: f32, right: f32) -> f32;
@precedence(.multiply) @intrinsic("f32.float_multiply") pub const f32.(_ * _): fn(left: f32, right: f32) -> f32;
@precedence(.multiply) @intrinsic("f32.float_divide") pub const f32.(_ / _): fn(left: f32, right: f32) -> f32;
@intrinsic("f32.float_negate") pub const f32.(-_): fn(value: f32) -> f32;
@precedence(.equal) @intrinsic("f32.equal") pub const f32.(_ == _): fn(left: f32, right: f32) -> b8;
@precedence(.equal) @intrinsic("f32.not_equal") pub const f32.(_ != _): fn(left: f32, right: f32) -> b8;
@precedence(.compare) @intrinsic("f32.compare_less") pub const f32.(_ < _): fn(left: f32, right: f32) -> b8;
@precedence(.compare) @intrinsic("f32.compare_less_equal") pub const f32.(_ <= _): fn(left: f32, right: f32) -> b8;
@precedence(.compare) @intrinsic("f32.compare_greater") pub const f32.(_ > _): fn(left: f32, right: f32) -> b8;
@precedence(.compare) @intrinsic("f32.compare_greater_equal") pub const f32.(_ >= _): fn(left: f32, right: f32) -> b8;

@precedence(.add) @intrinsic("f64.float_add") pub const f64.(_ + _): fn(left: f64, right: f64) -> f64;
@precedence(.add) @intrinsic("f64.float_subtract") pub const f64.(_ - _): fn(left: f64, right: f64) -> f64;
@precedence(.multiply) @intrinsic("f64.float_multiply") pub const f64.(_ * _): fn(left: f64, right: f64) -> f64;
@precedence(.multiply) @intrinsic("f64.float_divide") pub const f64.(_ / _): fn(left: f64, right: f64) -> f64;
@intrinsic("f64.float_negate") pub const f64.(-_): fn(value: f64) -> f64;
@precedence(.equal) @intrinsic("f64.equal") pub const f64.(_ == _): fn(left: f64, right: f64) -> b8;
@precedence(.equal) @intrinsic("f64.not_equal") pub const f64.(_ != _): fn(left: f64, right: f64) -> b8;
@precedence(.compare) @intrinsic("f64.compare_less") pub const f64.(_ < _): fn(left: f64, right: f64) -> b8;
@precedence(.compare) @intrinsic("f64.compare_less_equal") pub const f64.(_ <= _): fn(left: f64, right: f64) -> b8;
@precedence(.compare) @intrinsic("f64.compare_greater") pub const f64.(_ > _): fn(left: f64, right: f64) -> b8;
@precedence(.compare) @intrinsic("f64.compare_greater_equal") pub const f64.(_ >= _): fn(left: f64, right: f64) -> b8;

@precedence(.equal) @intrinsic("b8.equal") pub const b8.(_ == _): fn(left: b8, right: b8) -> b8;
@precedence(.equal) @intrinsic("b8.not_equal") pub const b8.(_ != _): fn(left: b8, right: b8) -> b8;

// `T.(x)` over each number type that widens into `T`, R-031, R-044: to a wider integer type of the same signedness,
// from an unsigned type to a wider signed one, or into a float that holds every value of it. Every other conversion is
// a `std/convert` call.
@intrinsic("u8.convert.u16") pub const u16.(_): fn(value: u8) -> u16;

@intrinsic("u8.convert.u32") pub const u32.(_): fn(value: u8) -> u32;
@intrinsic("u16.convert.u32") pub const u32.(_): fn(value: u16) -> u32;

@intrinsic("u8.convert.u64") pub const u64.(_): fn(value: u8) -> u64;
@intrinsic("u16.convert.u64") pub const u64.(_): fn(value: u16) -> u64;
@intrinsic("u32.convert.u64") pub const u64.(_): fn(value: u32) -> u64;

@intrinsic("u8.convert.u128") pub const u128.(_): fn(value: u8) -> u128;
@intrinsic("u16.convert.u128") pub const u128.(_): fn(value: u16) -> u128;
@intrinsic("u32.convert.u128") pub const u128.(_): fn(value: u32) -> u128;
@intrinsic("u64.convert.u128") pub const u128.(_): fn(value: u64) -> u128;

@intrinsic("u8.convert.s16") pub const s16.(_): fn(value: u8) -> s16;
@intrinsic("s8.convert.s16") pub const s16.(_): fn(value: s8) -> s16;

@intrinsic("u8.convert.s32") pub const s32.(_): fn(value: u8) -> s32;
@intrinsic("u16.convert.s32") pub const s32.(_): fn(value: u16) -> s32;
@intrinsic("s8.convert.s32") pub const s32.(_): fn(value: s8) -> s32;
@intrinsic("s16.convert.s32") pub const s32.(_): fn(value: s16) -> s32;

@intrinsic("u8.convert.s64") pub const s64.(_): fn(value: u8) -> s64;
@intrinsic("u16.convert.s64") pub const s64.(_): fn(value: u16) -> s64;
@intrinsic("u32.convert.s64") pub const s64.(_): fn(value: u32) -> s64;
@intrinsic("s8.convert.s64") pub const s64.(_): fn(value: s8) -> s64;
@intrinsic("s16.convert.s64") pub const s64.(_): fn(value: s16) -> s64;
@intrinsic("s32.convert.s64") pub const s64.(_): fn(value: s32) -> s64;

@intrinsic("u8.convert.s128") pub const s128.(_): fn(value: u8) -> s128;
@intrinsic("u16.convert.s128") pub const s128.(_): fn(value: u16) -> s128;
@intrinsic("u32.convert.s128") pub const s128.(_): fn(value: u32) -> s128;
@intrinsic("u64.convert.s128") pub const s128.(_): fn(value: u64) -> s128;
@intrinsic("s8.convert.s128") pub const s128.(_): fn(value: s8) -> s128;
@intrinsic("s16.convert.s128") pub const s128.(_): fn(value: s16) -> s128;
@intrinsic("s32.convert.s128") pub const s128.(_): fn(value: s32) -> s128;
@intrinsic("s64.convert.s128") pub const s128.(_): fn(value: s64) -> s128;
@intrinsic("u8.convert.f32") pub const f32.(_): fn(value: u8) -> f32;
@intrinsic("u16.convert.f32") pub const f32.(_): fn(value: u16) -> f32;
@intrinsic("s8.convert.f32") pub const f32.(_): fn(value: s8) -> f32;
@intrinsic("s16.convert.f32") pub const f32.(_): fn(value: s16) -> f32;
@intrinsic("u8.convert.f64") pub const f64.(_): fn(value: u8) -> f64;
@intrinsic("u16.convert.f64") pub const f64.(_): fn(value: u16) -> f64;
@intrinsic("u32.convert.f64") pub const f64.(_): fn(value: u32) -> f64;
@intrinsic("s8.convert.f64") pub const f64.(_): fn(value: s8) -> f64;
@intrinsic("s16.convert.f64") pub const f64.(_): fn(value: s16) -> f64;
@intrinsic("s32.convert.f64") pub const f64.(_): fn(value: s32) -> f64;
@intrinsic("f32.convert.f64") pub const f64.(_): fn(value: f32) -> f64;

// The control forms, R-275: templates over the core `switch` and `loop`, R-267, each body one `quote` a use copies,
// R-268. An operand of a plain type is evaluated once, where the quote places it; `meta.Code` is lazy, and
// `meta.LoopBody` lazy code the template's own loop owns, so a bare `break` in it leaves that loop, R-271. An `else`
// takes a block or another `if`, R-061.
pub const (if _ {_}) := fn(condition: b8, $then: meta.Code) -> meta.Code {
    return quote {
        switch $condition {
            case true: { $then };
            case false: {};
        }
    };
};

pub const (if _ {_} else _) := fn(condition: b8, $then: meta.Code, $otherwise: meta.Code) -> meta.Code {
    return quote {
        switch $condition {
            case true: { $then };
            case false: { $otherwise };
        }
    };
};

// `if let` is one arm, its let-chain the arm's guard, R-276.
pub const (if let _ := _ {_}) := fn($binding: meta.Pattern, value: $T, $then: meta.Code) -> meta.Code {
    return quote {
        switch $value {
            case $binding: { $then };
            case _: {};
        }
    };
};

pub const (if let _ := _ {_} else _) := fn(
    $binding: meta.Pattern,
    value: $T,
    $then: meta.Code,
    $otherwise: meta.Code,
) -> meta.Code {
    return quote {
        switch $value {
            case $binding: { $then };
            case _: { $otherwise };
        }
    };
};

pub const (if let _ := _ and _ {_}) := fn(
    $binding: meta.Pattern,
    value: $T,
    $guard: meta.Code,
    $then: meta.Code,
) -> meta.Code {
    return quote {
        switch $value {
            case $binding if $guard: { $then };
            case _: {};
        }
    };
};

pub const (if let _ := _ and _ {_} else _) := fn(
    $binding: meta.Pattern,
    value: $T,
    $guard: meta.Code,
    $then: meta.Code,
    $otherwise: meta.Code,
) -> meta.Code {
    return quote {
        switch $value {
            case $binding if $guard: { $then };
            case _: { $otherwise };
        }
    };
};

// A condition before the first `let` is what the `switch` reads, and the entries after it are the guard, R-276.
pub const (if _ and _ {_}) := fn(condition: b8, $guard: meta.Code, $then: meta.Code) -> meta.Code {
    return quote {
        switch $condition {
            case true if $guard: { $then };
            case _: {};
        }
    };
};

pub const (if _ and _ {_} else _) := fn(
    condition: b8,
    $guard: meta.Code,
    $then: meta.Code,
    $otherwise: meta.Code,
) -> meta.Code {
    return quote {
        switch $condition {
            case true if $guard: { $then };
            case _: { $otherwise };
        }
    };
};

// A guard that only leaves, `if count == 0: return;`: the one statement behind the `:` is the body, R-270.
pub const (if _: _) := fn(condition: b8, $leave: meta.Code) -> meta.Code {
    return quote {
        switch $condition {
            case true: { $leave };
            case false: {};
        }
    };
};

pub const (if let _ := _: _) := fn($binding: meta.Pattern, value: $T, $leave: meta.Code) -> meta.Code {
    return quote {
        switch $value {
            case $binding: { $leave };
            case _: {};
        }
    };
};

pub const (if let _ := _ and _: _) := fn(
    $binding: meta.Pattern,
    value: $T,
    $guard: meta.Code,
    $leave: meta.Code,
) -> meta.Code {
    return quote {
        switch $value {
            case $binding if $guard: { $leave };
            case _: {};
        }
    };
};

pub const (if _ and _: _) := fn(condition: b8, $guard: meta.Code, $leave: meta.Code) -> meta.Code {
    return quote {
        switch $condition {
            case true if $guard: { $leave };
            case _: {};
        }
    };
};

// The names the pattern binds are the statement's, so the statements after it read them.
pub const (let _ := _ else {_}) := fn($binding: meta.Pattern, value: $T, $otherwise: meta.Code) -> meta.Code {
    return quote {
        let $binding := switch $value {
            case $binding: { $binding };
            case _: { $otherwise };
        };
    };
};

// A `with` replaces what a place holds for its block, R-200. The new value is evaluated before the old one is saved, so
// what that evaluation writes to the place is what comes back. The value of it all is the block's, built before that.
pub const (with _ = _ {_}) := fn($place: meta.Code, $value: meta.Code, $body: meta.Code) -> meta.Code {
    return quote {
        {
            let place := &mut $place;
            let mut replacement := *place;
            replacement = $value;
            let replaced := *place;
            defer *place = replaced;
            *place = replacement;
            $body
        }
    };
};

// A `while`'s condition is lazy, so it runs on every iteration, and one without a `limit` hands `limit none` on, R-067.
pub const (while _ {_}) := fn($condition: meta.Code, $body: meta.LoopBody) -> meta.Code {
    return quote {
        loop limit none {
            switch $condition {
                case true: { $body };
                case false: { break; };
            }
        }
    };
};

pub const (while _ limit _ {_}) := fn($condition: meta.Code, $bound: meta.Limit, $body: meta.LoopBody) -> meta.Code {
    return quote {
        loop limit $bound {
            switch $condition {
                case true: { $body };
                case false: { break; };
            }
        }
    };
};

pub const (while:_ _ {_}) := fn($label: meta.Code, $condition: meta.Code, $body: meta.LoopBody) -> meta.Code {
    return quote {
        loop:$label limit none {
            switch $condition {
                case true: { $body };
                case false: { break; };
            }
        }
    };
};

pub const (while:_ _ limit _ {_}) := fn(
    $label: meta.Code,
    $condition: meta.Code,
    $bound: meta.Limit,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop:$label limit $bound {
            switch $condition {
                case true: { $body };
                case false: { break; };
            }
        }
    };
};

pub const (while let _ := _ {_}) := fn($binding: meta.Pattern, $value: meta.Code, $body: meta.LoopBody) -> meta.Code {
    return quote {
        loop limit none {
            switch $value {
                case $binding: { $body };
                case _: { break; };
            }
        }
    };
};

pub const (while let _ := _ limit _ {_}) := fn(
    $binding: meta.Pattern,
    $value: meta.Code,
    $bound: meta.Limit,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop limit $bound {
            switch $value {
                case $binding: { $body };
                case _: { break; };
            }
        }
    };
};

pub const (while let _ := _ and _ {_}) := fn(
    $binding: meta.Pattern,
    $value: meta.Code,
    $guard: meta.Code,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop limit none {
            switch $value {
                case $binding if $guard: { $body };
                case _: { break; };
            }
        }
    };
};

pub const (while let _ := _ and _ limit _ {_}) := fn(
    $binding: meta.Pattern,
    $value: meta.Code,
    $guard: meta.Code,
    $bound: meta.Limit,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop limit $bound {
            switch $value {
                case $binding if $guard: { $body };
                case _: { break; };
            }
        }
    };
};

pub const (while _ and _ {_}) := fn($condition: meta.Code, $guard: meta.Code, $body: meta.LoopBody) -> meta.Code {
    return quote {
        loop limit none {
            switch $condition {
                case true if $guard: { $body };
                case _: { break; };
            }
        }
    };
};

pub const (while _ and _ limit _ {_}) := fn(
    $condition: meta.Code,
    $guard: meta.Code,
    $bound: meta.Limit,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop limit $bound {
            switch $condition {
                case true if $guard: { $body };
                case _: { break; };
            }
        }
    };
};

pub const (while:_ _ and _ {_}) := fn(
    $label: meta.Code,
    $condition: meta.Code,
    $guard: meta.Code,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop:$label limit none {
            switch $condition {
                case true if $guard: { $body };
                case _: { break; };
            }
        }
    };
};

pub const (while:_ _ and _ limit _ {_}) := fn(
    $label: meta.Code,
    $condition: meta.Code,
    $guard: meta.Code,
    $bound: meta.Limit,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop:$label limit $bound {
            switch $condition {
                case true if $guard: { $body };
                case _: { break; };
            }
        }
    };
};

pub const (while:_ let _ := _ {_}) := fn(
    $label: meta.Code,
    $binding: meta.Pattern,
    $value: meta.Code,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop:$label limit none {
            switch $value {
                case $binding: { $body };
                case _: { break; };
            }
        }
    };
};

pub const (while:_ let _ := _ limit _ {_}) := fn(
    $label: meta.Code,
    $binding: meta.Pattern,
    $value: meta.Code,
    $bound: meta.Limit,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop:$label limit $bound {
            switch $value {
                case $binding: { $body };
                case _: { break; };
            }
        }
    };
};

pub const (while:_ let _ := _ and _ {_}) := fn(
    $label: meta.Code,
    $binding: meta.Pattern,
    $value: meta.Code,
    $guard: meta.Code,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop:$label limit none {
            switch $value {
                case $binding if $guard: { $body };
                case _: { break; };
            }
        }
    };
};

pub const (while:_ let _ := _ and _ limit _ {_}) := fn(
    $label: meta.Code,
    $binding: meta.Pattern,
    $value: meta.Code,
    $guard: meta.Code,
    $bound: meta.Limit,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop:$label limit $bound {
            switch $value {
                case $binding if $guard: { $body };
                case _: { break; };
            }
        }
    };
};

// A `for` walks what its operand's `walk` returns, R-059, and answers to its loop variable as to a label, R-230.
pub const (for _ in _ {_}) := fn($binding: meta.Pattern, walked: $T, $body: meta.LoopBody) -> meta.Code {
    return quote {
        let mut walk := $walked.walk();
        loop limit none {
            switch walk.next() {
                case .some($binding): { $body };
                case .none: { break; };
            }
        }
    };
};

pub const (for:_ _ in _ {_}) := fn(
    $label: meta.Code,
    $binding: meta.Pattern,
    walked: $T,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        let mut walk := $walked.walk();
        loop:$label limit none {
            switch walk.next() {
                case .some($binding): { $body };
                case .none: { break; };
            }
        }
    };
};

// The boolean operators, R-101: the left of `and` and `or` runs once and the right only when it decides.
@precedence(.and)
pub const (_ and _) := fn(left: b8, $right: meta.Code) -> meta.Code {
    return quote {
        switch $left {
            case true: { $right };
            case false: { false };
        }
    };
};

@precedence(.or)
pub const (_ or _) := fn(left: b8, $right: meta.Code) -> meta.Code {
    return quote {
        switch $left {
            case true: { true };
            case false: { $right };
        }
    };
};

@precedence(.not)
pub const (not _) := fn(value: b8) -> meta.Code {
    return quote {
        switch $value {
            case true: { false };
            case false: { true };
        }
    };
};

/// A value or none, R-034, which `?T` names.
@lang(.option)
pub const Option := union(T: type) {
    @implicit some: T;
    none;
};

/// A value or the error that stands in its place, R-035.
@lang(.result)
pub const Result := union(T: type, E: type) {
    @implicit value: T;
    error: E;
};

/// The scalar value of a character, R-108.
pub const char.value := fn(character: char) -> u32 { return character.scalar; };

/// The character whose scalar value is `value`, or none where no character has it.
pub const char.from := fn(value: u32) -> Option(char) {
    if value > SCALAR_LAST {
        return .none;
    }
    if value >= SURROGATE_FIRST and value <= SURROGATE_LAST {
        return .none;
    }
    return .some(char.{ scalar = value });
};

// The comparisons of characters by scalar value, R-108; no arithmetic.
@precedence(.equal)
pub const char.(_ == _) := fn(left: char, right: char) -> b8 { return left.scalar == right.scalar; };
@precedence(.equal)
pub const char.(_ != _) := fn(left: char, right: char) -> b8 { return left.scalar != right.scalar; };
@precedence(.compare)
pub const char.(_ < _) := fn(left: char, right: char) -> b8 { return left.scalar < right.scalar; };
@precedence(.compare)
pub const char.(_ <= _) := fn(left: char, right: char) -> b8 { return left.scalar <= right.scalar; };
@precedence(.compare)
pub const char.(_ > _) := fn(left: char, right: char) -> b8 { return left.scalar > right.scalar; };
@precedence(.compare)
pub const char.(_ >= _) := fn(left: char, right: char) -> b8 { return left.scalar >= right.scalar; };

// Texts compare by their bytes, R-110.
@precedence(.equal)
pub const String.(_ == _) := fn(left: String, right: String) -> b8 {
    return left.count == right.count and bytes_are_equal(left.start, right.start, left.count);
};
@precedence(.equal)
pub const String.(_ != _) := fn(left: String, right: String) -> b8 { return not (left == right); };

const bytes_are_equal := fn(left: *u8, right: *u8, count: u64) -> b8 {
    let mut index: u64 = 0;
    while index < count limit none {
        if *meta.element(left, index) != *meta.element(right, index) {
            return false;
        }
        index = index + 1;
    }
    return true;
};

/// The index of the case that `text` is of a `switch` over a string, R-111, or `CASE_NONE`. The checker builds the
/// rest: `cases`, the bytes of all of them one after another, `longest`, the bytes of the longest, and `table`, an open
/// hash table whose slots, a power of two of them, are four words each: a case's hash, where its bytes start and end in
/// `cases`, and its index, `CASE_NONE` in a free slot, which there is always one of.
@lang(.string_switch)
const string_case_find := fn(text: String, cases: String, longest: u64, table: Slice(*u32)) -> u32 {
    let count: u64 = text.count;
    if count > longest {
        return CASE_NONE;
    }
    let hash := bytes_hash(text);
    let slot_last: u64 = table.count / 4 - 1;
    let mut slot := u64.(hash) & slot_last;
    loop limit none {
        let words := meta.element(table.start, slot * 4);
        let index := *meta.element(words, 3);
        if index == CASE_NONE {
            return CASE_NONE;
        }
        if *words == hash {
            let start := u64.(*meta.element(words, 1));
            let end := u64.(*meta.element(words, 2));
            if text == String.{ start = meta.element(cases.start, start), count = meta.count_of(end - start) } {
                return index;
            }
        }
        slot = (slot + 1) & slot_last;
    }
};
const CASE_NONE: u32 = 0xFFFFFFFF;

/// FNV-1a over 32 bits, which the checker computes alike for each case.
const bytes_hash := fn(text: String) -> u32 {
    let mut hash: u64 = 0x811C9DC5;
    let count: u64 = text.count;
    let mut index: u64 = 0;
    while index < count limit none {
        let byte: u64 = u64.(*meta.element(text.start, index));
        hash = ((hash ^ byte) * 0x01000193) & 0xFFFFFFFF;
        index = index + 1;
    }
    return u64_low(hash);
};
@intrinsic("u64.convert_wrap.u32") const u64_low: fn(value: u64) -> u32;

/// What a postfix operator answers, R-036: go on with a value, or return early with what `from_residual` of the
/// function's return type takes.
@lang(.branch)
pub const Branch := union(T: type, R: type) {
    proceed: T;
    stop: R;
};

pub const Option.(_?) := fn(option: Option($T)) -> Branch(T, void) {
    return switch option {
        case .some(value): { .proceed(value) };
        case .none: { .stop(.{}) };
    };
};

pub const Option.from_residual := fn(residual: void) -> Option($T) {
    return .none;
};

/// Only a union's variants lie in R-253's lattice, so an error of any other type takes no `!`.
pub const Result.(_!) := fn(result: Result($T, $E)) -> Branch(T, E)
requires meta.kind(E) is .union
{
    return switch result {
        case .value(value): { .proceed(value) };
        case .error(failure): { .stop(failure) };
    };
};

/// Drops the error.
pub const Result.(_?) := fn(result: Result($T, $E)) -> Branch(T, void) {
    return switch result {
        case .value(value): { .proceed(value) };
        case .error(_): { .stop(.{}) };
    };
};

pub const Result.from_residual := fn(residual: $E) -> Result($T, E) {
    return .error(residual);
};

/// The types whose values may be failures, R-056: `defer(.error)` runs where a returned one is, `defer(.success)` at
/// every other exit.
pub const Fallible := struct {};
@lang(.fallible)
const Fallible.is_failure: fn(value: *Self) -> b8;

pub const Option.is_failure := fn(value: *Option($T)) -> b8 {
    return switch *value {
        case .none: { true };
        case .some(_): { false };
    };
};

pub const Result.is_failure := fn(value: *Result($T, $E)) -> b8 {
    return switch *value {
        case .value(_): { false };
        case .error(_): { true };
    };
};

pub const Branch.is_failure := fn(value: *Branch($T, $R)) -> b8 {
    return switch *value {
        case .proceed(_): { false };
        case .stop(_): { true };
    };
};

/// `count` values of `T` in the value itself, R-277, which `T[count]` names. Its parameters read as fields.
pub const Array := struct(T: type, count: u64) {
    items: meta.storage(T, count);
};

/// The list hook of an array, `.{ 1, 2, 3 }`, R-280, which fills its storage in order.
pub const Array.(.{ _ }) := fn(T: type, literal: meta.Literal) -> meta.Code {
    return meta.storage_literal(T, .{ items = literal });
};

/// A run of `count` values from `start`, which `P`, a `*T` or a `*mut T`, says how to reach, R-277.
@lang(.slice)
pub const Slice := struct(P: type) {
    start: P = meta.dangling(P);
    count: meta.Count = 0;
} requires meta.kind(P) is .pointer;

/// The struct hook of literals, `.{ name = value }`, R-280.
@lang(.literal_struct)
pub const type.(.{ _ }) := fn(T: type, literal: meta.Literal) -> meta.Code {
    return meta.storage_literal(T, literal);
};

// The type operators, R-034, R-277: `u8[3][4]` is three rows of four, up to four sizes.
pub const type.(?_) := fn(T: type) -> type { return Option(T); };
pub const type.(_[_]) := fn(T: type, a: u64) -> type { return Array(T, a); };
pub const type.(_[_][_]) := fn(T: type, a: u64, b: u64) -> type { return Array(Array(T, b), a); };
pub const type.(_[_][_][_]) := fn(T: type, a: u64, b: u64, c: u64) -> type {
    return Array(Array(Array(T, c), b), a);
};
pub const type.(_[_][_][_][_]) := fn(T: type, a: u64, b: u64, c: u64, d: u64) -> type {
    return Array(Array(Array(Array(T, d), c), b), a);
};

/// The types that add, R-223, whose ranges `(_ .. _)` builds.
pub const Addable := struct {};
const Addable.(_ + _): fn(left: Self, right: Self) -> Self;

/// The unsigned integer types, R-223, which count a shift, R-116. What it includes of `Integer` and the shifts
/// themselves join it with the phase that brings each.
pub const Unsigned := struct {};
const Unsigned.(_ / _): fn(left: Self, right: Self) -> Self;
const Unsigned.(_ % _): fn(left: Self, right: Self) -> Self;
const Unsigned.(_ & _): fn(left: Self, right: Self) -> Self;
const Unsigned.(_ | _): fn(left: Self, right: Self) -> Self;
const Unsigned.(_ ^ _): fn(left: Self, right: Self) -> Self;
const Unsigned.(~_): fn(value: Self) -> Self;

/// The integer types, R-223, which index: `offset` is the value where a `u64` holds it, and otherwise, a negative one
/// included, a number past any count.
pub const Integer := struct {};
const Integer.offset: fn(value: Self) -> u64;

@intrinsic("u8.convert.u64") pub const u8.offset: fn(value: u8) -> u64;
@intrinsic("u16.convert.u64") pub const u16.offset: fn(value: u16) -> u64;
@intrinsic("u32.convert.u64") pub const u32.offset: fn(value: u32) -> u64;
pub const u64.offset := fn(value: u64) -> u64 { return value; };
pub const u128.offset := fn(value: u128) -> u64 {
    return switch value > 18446744073709551615 {
        case true: { 18446744073709551615 };
        case false: { u128_low(value) };
    };
};
pub const s8.offset := fn(value: s8) -> u64 { return s64_bits(s64.(value)); };
pub const s16.offset := fn(value: s16) -> u64 { return s64_bits(s64.(value)); };
pub const s32.offset := fn(value: s32) -> u64 { return s64_bits(s64.(value)); };
@intrinsic("s64.convert_wrap.u64") pub const s64.offset: fn(value: s64) -> u64;
pub const s128.offset := fn(value: s128) -> u64 {
    return switch value < 0 {
        case true: { 18446744073709551615 };
        case false: {
            switch value > 18446744073709551615 {
                case true: { 18446744073709551615 };
                case false: { s128_low(value) };
            }
        };
    };
};
@intrinsic("s64.convert_wrap.u64") const s64_bits: fn(value: s64) -> u64;
@intrinsic("u128.convert_wrap.u64") const u128_low: fn(value: u128) -> u64;
@intrinsic("s128.convert_wrap.u64") const s128_low: fn(value: s128) -> u64;

/// The values from `start` up to `end`, `end` not among them, R-278.
pub const Range := struct(T: type) {
    start: T;
    end: T;
};

/// The values from `start` up to `end`, `end` among them, so `0..=255` fits a `u8`, R-278.
pub const RangeInclusive := struct(T: type) {
    start: T;
    end: T;
};

/// The values from `start` on, `start..`, R-278.
pub const RangeFrom := struct(T: type) {
    start: T;
};

/// The whole of what it indexes, `..`, R-278: without bounds of its own it slices and never walks.
pub const RangeFull := struct {};

@precedence(.range)
pub const (_ .. _) := fn(start: $T, end: T) -> Range(T)
requires T: Addable
{
    return Range(T).{ start, end };
};
@precedence(.range)
pub const (_ ..= _) := fn(start: $T, end: T) -> RangeInclusive(T)
requires T: Addable
{
    return RangeInclusive(T).{ start, end };
};
/// The characters from `start` to `end`, R-108, the one range of them: an exclusive one would need the character after
/// its last.
@precedence(.range)
pub const char.(_ ..= _) := fn(start: char, end: char) -> RangeInclusive(char) {
    return RangeInclusive(char).{ start, end };
};
@precedence(.range)
pub const (_ ..) := fn(start: $T) -> RangeFrom(T)
requires T: Addable
{
    return RangeFrom(T).{ start };
};
@precedence(.range)
pub const (.. _) := fn(end: $T) -> Range(T)
requires T: Integer
{
    return Range(T).{ start = T.(0), end };
};
@precedence(.range)
pub const (..) := fn() -> RangeFull {
    return .{};
};

/// The offset an index stands for, below `count` or a trap: `0 <= index and index < count` in one unsigned compare,
/// since a negative index is past any count, R-278.
const bound := fn(index: $I, count: u64) -> u64
requires I: Integer
{
    let at := index.offset();
    switch at < count {
        case true: {};
        case false: { meta.trap(.bounds, "index out of bounds"); };
    }
    return at;
};

/// The offset a slice's start or end stands for, `count` at most or a trap.
const edge := fn(index: $I, count: u64) -> u64
requires I: Integer
{
    let at := index.offset();
    switch at <= count {
        case true: {};
        case false: { meta.trap(.bounds, "slice out of bounds"); };
    }
    return at;
};

/// The run of values a range takes.
const Span := struct {
    start: u64;
    count: u64;
};

/// The ranges that slice, R-223: `within` is the run they take of `count` values, or a trap, R-278.
const Slicing := struct {};
const Slicing.within: fn(range: Self, count: u64) -> Span;

const Range.within := fn(range: Range($T), count: u64) -> Span
requires T: Integer
{
    let end := edge(range.end, count);
    let start := edge(range.start, end);
    return Span.{ start, count = end - start };
};

const RangeInclusive.within := fn(range: RangeInclusive($T), count: u64) -> Span
requires T: Integer
{
    let last := bound(range.end, count);
    let end := last + 1;
    let start := bound(range.start, end);
    return Span.{ start, count = end - start };
};

const RangeFrom.within := fn(range: RangeFrom($T), count: u64) -> Span
requires T: Integer
{
    let start := edge(range.start, count);
    return Span.{ start, count = count - start };
};

const RangeFull.within := fn(range: RangeFull, count: u64) -> Span {
    return Span.{ start = 0, count };
};

// Indexing and slicing, R-278: a place through the pointer `(_[_])` returns, reading or writing as the place needs, and
// a run of values as a `Slice`.
pub const Array.(_[_]) := fn(array: *Array($T, $count), index: $I) -> *T
requires T != b1 and I: Integer
{
    let at := index.offset();
    switch at < count {
        case true: {};
        case false: { meta.trap(.bounds, "index out of bounds"); };
    }
    return meta.element(meta.storage_start(&array.items), at);
};
pub const Array.(_[_]) := fn(array: *mut Array($T, $count), index: $I) -> *mut T
requires T != b1 and I: Integer
{
    let at := index.offset();
    switch at < count {
        case true: {};
        case false: { meta.trap(.bounds, "index out of bounds"); };
    }
    return meta.element(meta.storage_start(&mut array.items), at);
};
pub const Array.(_[_]) := fn(array: *Array($T, $count), range: $R) -> Slice(*T)
requires T != b1 and R: Slicing
{
    let taken := range.within(count);
    let start := meta.element(meta.storage_start(&array.items), taken.start);
    return Slice(*T).{ start, count = meta.count_of(taken.count) };
};
pub const Array.(_[_]) := fn(array: *mut Array($T, $count), range: $R) -> Slice(*mut T)
requires T != b1 and R: Slicing
{
    let taken := range.within(count);
    let start := meta.element(meta.storage_start(&mut array.items), taken.start);
    return Slice(*mut T).{ start, count = meta.count_of(taken.count) };
};
pub const Slice.(_[_]) := fn(slice: Slice($P), index: $I) -> P
requires I: Integer
{
    let at := index.offset();
    switch at < slice.count {
        case true: {};
        case false: { meta.trap(.bounds, "index out of bounds"); };
    }
    return meta.element(slice.start, at);
};
pub const Slice.(_[_]) := fn(slice: Slice($P), range: $R) -> Slice(P)
requires R: Slicing
{
    let taken := range.within(slice.count);
    return Slice(P).{ start = meta.element(slice.start, taken.start), count = meta.count_of(taken.count) };
};

/// The bytes of a text, R-107.
pub const String.bytes := fn(text: String) -> Slice(*u8) {
    return Slice(*u8).{ start = text.start, count = text.count };
};
/// The text in a range of bytes, R-107, which starts and ends where a character does or traps.
pub const String.(_[_]) := fn(text: String, range: $R) -> String
requires R: Slicing
{
    let taken := range.within(text.count);
    switch is_character_edge(text, taken.start) and is_character_edge(text, taken.start + taken.count) {
        case true: {};
        case false: { meta.trap(.bounds, "slice inside a character"); };
    }
    return String.{ start = meta.element(text.start, taken.start), count = meta.count_of(taken.count) };
};
/// Whether a character starts at the byte `at` of a text, or the text ends there.
const is_character_edge := fn(text: String, at: u64) -> b8 {
    let count: u64 = text.count;
    return at == count or (*meta.element(text.start, at) & 0xC0) != 0x80;
};

// An array of `b1` is packed, R-277: its bits have no address, so it is read and written by value and has no slice.
pub const Array.(_[_]) := fn(array: *Array(b1, $count), index: $I) -> b1
requires I: Integer
{
    return meta.storage_bit(&array.items, bound(index, count));
};
pub const Array.(_[_] = _) := fn(array: *mut Array(b1, $count), index: $I, value: b1)
requires I: Integer
{
    meta.storage_bit_set(&mut array.items, bound(index, count), value);
};

// Walking, R-194: `walk` gives the iterator a `for` drives, whose `next` gives a value or `none` once it is done.

/// The walk of a slice or array, a pointer to each value in order.
pub const SliceWalk := struct(P: type) {
    at: P;
    left: u64;
} requires meta.kind(P) is .pointer;

pub const Slice.walk := fn(slice: Slice($P)) -> SliceWalk(P) {
    return SliceWalk(P).{ at = slice.start, left = slice.count };
};
pub const Array.walk := fn(array: *Array($T, $count)) -> SliceWalk(*T)
requires T != b1
{
    return SliceWalk(*T).{ at = meta.storage_start(&array.items), left = count };
};
pub const Array.walk := fn(array: *mut Array($T, $count)) -> SliceWalk(*mut T)
requires T != b1
{
    return SliceWalk(*mut T).{ at = meta.storage_start(&mut array.items), left = count };
};
pub const SliceWalk.next := fn(walk: *mut SliceWalk($P)) -> Option(P) {
    switch walk.left {
        case 0: { return .none; };
        case _: {};
    }
    let value := walk.at;
    walk.at = meta.element(value, 1);
    walk.left = walk.left - 1;
    return .some(value);
};

/// How many entries are left, exactly.
pub const SliceWalk.size_hint := fn(walk: *SliceWalk($P)) -> Option(u64) {
    return .some(walk.left);
};

/// Skips up to `count` entries in one step and returns how many it skipped, fewer where the walk ends first.
pub const SliceWalk.advance := fn(walk: *mut SliceWalk($P), count: u64) -> u64 {
    let skipped := if count < walk.left { count } else { walk.left };
    walk.at = meta.element(walk.at, skipped);
    walk.left = walk.left - skipped;
    return skipped;
};

/// The walk of a text's characters, R-109: the bytes not yet read, which start at a character and hold whole ones.
pub const StringWalk := struct {
    at: *u8;
    left: u64;
};
pub const String.walk := fn(text: String) -> StringWalk {
    return StringWalk.{ at = text.start, left = text.count };
};
pub const StringWalk.next := fn(walk: *mut StringWalk) -> Option(char) {
    if walk.left == 0 {
        return .none;
    }
    let first_byte := u32.(*walk.at);
    let width := character_width(first_byte);
    let mut scalar: u32 = switch width {
        case 1: { first_byte };
        case 2: { first_byte & 0x1F };
        case 3: { first_byte & 0x0F };
        case _: { first_byte & 0x07 };
    };
    let mut index: u64 = 1;
    while index < width limit none {
        let next_byte := u32.(*meta.element(walk.at, index));
        scalar = (scalar << 6) | (next_byte & 0x3F);
        index = index + 1;
    }
    walk.at = meta.element(walk.at, width);
    walk.left = walk.left - width;
    return .some(char.{ scalar });
};
/// How many bytes of UTF-8 a character has, by its first one.
const character_width := fn(first_byte: u32) -> u64 {
    if first_byte < 0x80 {
        return 1;
    }
    if first_byte < 0xE0 {
        return 2;
    }
    return if first_byte < 0xF0 { 3 } else { 4 };
};

/// A range of integers walks itself, from its start up.
pub const Range.walk := fn(range: Range($T)) -> Range(T)
requires T: Integer
{ return range; };
pub const Range.next := fn(range: *mut Range($T)) -> Option(T)
requires T: Integer
{
    switch range.start < range.end {
        case true: {};
        case false: { return .none; };
    }
    let value := range.start;
    range.start = value + 1;
    return .some(value);
};

/// How many values the range has left, `.none` where it starts below zero over a 128-bit type, and at most the largest
/// `u64` where a 128-bit range holds more. A narrower one is exact: the difference is taken in the type where `start` is
/// not negative, and from the magnitudes of its ends where it is, which a `u64` holds.
const Range.remaining := fn(range: *Range($T)) -> Option(u64)
requires T: Integer
{
    switch range.start < range.end {
        case true: {};
        case false: { return .some(0); };
    }
    switch range.start < T.(0) {
        case false: { return .some((range.end - range.start).offset()); };
        case true: {};
    }
    switch meta.size_of(T) > 8 {
        case true: { return .none; };
        case false: {};
    }
    let below := offset_magnitude(range.start);
    return switch range.end < T.(0) {
        case true: { .some(below - offset_magnitude(range.end)) };
        case false: { .some(below + range.end.offset()) };
    };
};

/// How far below zero a negative integer of at most 64 bits is: `offset` holds it as the `u64` that is 2^64 less than
/// that.
const offset_magnitude := fn(value: $T) -> u64
requires T: Integer
{
    return (18446744073709551615 - value.offset()) + 1;
};

/// How many values are left, exactly, where `Range.remaining` knows it.
pub const Range.size_hint := fn(range: *Range($T)) -> Option(u64)
requires T: Integer
{
    return range.remaining();
};

/// The walk of a range whose end is in it, which stops at the end without passing it, so `0..=255` ends over a `u8`.
pub const RangeInclusiveWalk := struct(T: type) {
    at: T;
    end: T;
    done: b8;
};
pub const RangeInclusive.walk := fn(range: RangeInclusive($T)) -> RangeInclusiveWalk(T)
requires T: Integer
{
    return RangeInclusiveWalk(T).{ at = range.start, end = range.end, done = range.start > range.end };
};
pub const RangeInclusiveWalk.next := fn(walk: *mut RangeInclusiveWalk($T)) -> Option(T)
requires T: Integer
{
    switch walk.done {
        case true: { return .none; };
        case false: {};
    }
    let value := walk.at;
    switch value == walk.end {
        case true: { walk.done = true; };
        case false: { walk.at = value + 1; };
    }
    return .some(value);
};

/// A run of characters walks by scalar value and steps over the surrogates, R-108.
pub const RangeInclusive.walk := fn(range: RangeInclusive(char)) -> RangeInclusiveWalk(char) {
    let done := range.start > range.end;
    return RangeInclusiveWalk(char).{ at = range.start, end = range.end, done };
};
pub const RangeInclusiveWalk.next := fn(walk: *mut RangeInclusiveWalk(char)) -> Option(char) {
    if walk.done {
        return .none;
    }
    let value := walk.at;
    switch value == walk.end {
        case true: { walk.done = true; };
        case false: { walk.at = character_after(value); };
    }
    return .some(value);
};
/// The next character of one that is not the last.
const character_after := fn(character: char) -> char {
    let next := character.scalar + 1;
    return char.{ scalar = if next == SURROGATE_FIRST { SURROGATE_LAST + 1 } else { next } };
};

/// A range without an end walks until its type holds no next value, an `overflow` trap.
pub const RangeFrom.walk := fn(range: RangeFrom($T)) -> RangeFrom(T)
requires T: Integer
{ return range; };
pub const RangeFrom.next := fn(range: *mut RangeFrom($T)) -> Option(T)
requires T: Integer
{
    let value := range.start;
    range.start = value + 1;
    return .some(value);
};

/// The tag of a test, R-009: `nya test` runs the function it stands before.
@lang(.test_tag)
pub const test := struct {};
