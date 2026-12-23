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
    count: u64;
};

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

// The integer operators, both operands of one type, R-116: `+ - *` and the comparisons on every integer scalar, and
// `/ % & ^ |` on the unsigned ones; `==` and `!=` on `b8`, R-030.
@precedence(.add) @intrinsic("u8.add") pub const u8.(_ + _): fn(left: u8, right: u8) -> u8;
@precedence(.add) @intrinsic("u8.sub") pub const u8.(_ - _): fn(left: u8, right: u8) -> u8;
@precedence(.multiply) @intrinsic("u8.mul") pub const u8.(_ * _): fn(left: u8, right: u8) -> u8;
@precedence(.multiply) @intrinsic("u8.div") pub const u8.(_ / _): fn(left: u8, right: u8) -> u8;
@precedence(.multiply) @intrinsic("u8.rem") pub const u8.(_ % _): fn(left: u8, right: u8) -> u8;
@precedence(.bit_and) @intrinsic("u8.and") pub const u8.(_ & _): fn(left: u8, right: u8) -> u8;
@precedence(.bit_xor) @intrinsic("u8.xor") pub const u8.(_ ^ _): fn(left: u8, right: u8) -> u8;
@precedence(.bit_or) @intrinsic("u8.or") pub const u8.(_ | _): fn(left: u8, right: u8) -> u8;
@precedence(.equal) @intrinsic("u8.compare_eq") pub const u8.(_ == _): fn(left: u8, right: u8) -> b8;
@precedence(.equal) @intrinsic("u8.compare_ne") pub const u8.(_ != _): fn(left: u8, right: u8) -> b8;
@precedence(.compare) @intrinsic("u8.compare_lt") pub const u8.(_ < _): fn(left: u8, right: u8) -> b8;
@precedence(.compare) @intrinsic("u8.compare_le") pub const u8.(_ <= _): fn(left: u8, right: u8) -> b8;
@precedence(.compare) @intrinsic("u8.compare_gt") pub const u8.(_ > _): fn(left: u8, right: u8) -> b8;
@precedence(.compare) @intrinsic("u8.compare_ge") pub const u8.(_ >= _): fn(left: u8, right: u8) -> b8;

@precedence(.add) @intrinsic("u16.add") pub const u16.(_ + _): fn(left: u16, right: u16) -> u16;
@precedence(.add) @intrinsic("u16.sub") pub const u16.(_ - _): fn(left: u16, right: u16) -> u16;
@precedence(.multiply) @intrinsic("u16.mul") pub const u16.(_ * _): fn(left: u16, right: u16) -> u16;
@precedence(.multiply) @intrinsic("u16.div") pub const u16.(_ / _): fn(left: u16, right: u16) -> u16;
@precedence(.multiply) @intrinsic("u16.rem") pub const u16.(_ % _): fn(left: u16, right: u16) -> u16;
@precedence(.bit_and) @intrinsic("u16.and") pub const u16.(_ & _): fn(left: u16, right: u16) -> u16;
@precedence(.bit_xor) @intrinsic("u16.xor") pub const u16.(_ ^ _): fn(left: u16, right: u16) -> u16;
@precedence(.bit_or) @intrinsic("u16.or") pub const u16.(_ | _): fn(left: u16, right: u16) -> u16;
@precedence(.equal) @intrinsic("u16.compare_eq") pub const u16.(_ == _): fn(left: u16, right: u16) -> b8;
@precedence(.equal) @intrinsic("u16.compare_ne") pub const u16.(_ != _): fn(left: u16, right: u16) -> b8;
@precedence(.compare) @intrinsic("u16.compare_lt") pub const u16.(_ < _): fn(left: u16, right: u16) -> b8;
@precedence(.compare) @intrinsic("u16.compare_le") pub const u16.(_ <= _): fn(left: u16, right: u16) -> b8;
@precedence(.compare) @intrinsic("u16.compare_gt") pub const u16.(_ > _): fn(left: u16, right: u16) -> b8;
@precedence(.compare) @intrinsic("u16.compare_ge") pub const u16.(_ >= _): fn(left: u16, right: u16) -> b8;

@precedence(.add) @intrinsic("u32.add") pub const u32.(_ + _): fn(left: u32, right: u32) -> u32;
@precedence(.add) @intrinsic("u32.sub") pub const u32.(_ - _): fn(left: u32, right: u32) -> u32;
@precedence(.multiply) @intrinsic("u32.mul") pub const u32.(_ * _): fn(left: u32, right: u32) -> u32;
@precedence(.multiply) @intrinsic("u32.div") pub const u32.(_ / _): fn(left: u32, right: u32) -> u32;
@precedence(.multiply) @intrinsic("u32.rem") pub const u32.(_ % _): fn(left: u32, right: u32) -> u32;
@precedence(.bit_and) @intrinsic("u32.and") pub const u32.(_ & _): fn(left: u32, right: u32) -> u32;
@precedence(.bit_xor) @intrinsic("u32.xor") pub const u32.(_ ^ _): fn(left: u32, right: u32) -> u32;
@precedence(.bit_or) @intrinsic("u32.or") pub const u32.(_ | _): fn(left: u32, right: u32) -> u32;
@precedence(.equal) @intrinsic("u32.compare_eq") pub const u32.(_ == _): fn(left: u32, right: u32) -> b8;
@precedence(.equal) @intrinsic("u32.compare_ne") pub const u32.(_ != _): fn(left: u32, right: u32) -> b8;
@precedence(.compare) @intrinsic("u32.compare_lt") pub const u32.(_ < _): fn(left: u32, right: u32) -> b8;
@precedence(.compare) @intrinsic("u32.compare_le") pub const u32.(_ <= _): fn(left: u32, right: u32) -> b8;
@precedence(.compare) @intrinsic("u32.compare_gt") pub const u32.(_ > _): fn(left: u32, right: u32) -> b8;
@precedence(.compare) @intrinsic("u32.compare_ge") pub const u32.(_ >= _): fn(left: u32, right: u32) -> b8;

@precedence(.add) @intrinsic("u64.add") pub const u64.(_ + _): fn(left: u64, right: u64) -> u64;
@precedence(.add) @intrinsic("u64.sub") pub const u64.(_ - _): fn(left: u64, right: u64) -> u64;
@precedence(.multiply) @intrinsic("u64.mul") pub const u64.(_ * _): fn(left: u64, right: u64) -> u64;
@precedence(.multiply) @intrinsic("u64.div") pub const u64.(_ / _): fn(left: u64, right: u64) -> u64;
@precedence(.multiply) @intrinsic("u64.rem") pub const u64.(_ % _): fn(left: u64, right: u64) -> u64;
@precedence(.bit_and) @intrinsic("u64.and") pub const u64.(_ & _): fn(left: u64, right: u64) -> u64;
@precedence(.bit_xor) @intrinsic("u64.xor") pub const u64.(_ ^ _): fn(left: u64, right: u64) -> u64;
@precedence(.bit_or) @intrinsic("u64.or") pub const u64.(_ | _): fn(left: u64, right: u64) -> u64;
@precedence(.equal) @intrinsic("u64.compare_eq") pub const u64.(_ == _): fn(left: u64, right: u64) -> b8;
@precedence(.equal) @intrinsic("u64.compare_ne") pub const u64.(_ != _): fn(left: u64, right: u64) -> b8;
@precedence(.compare) @intrinsic("u64.compare_lt") pub const u64.(_ < _): fn(left: u64, right: u64) -> b8;
@precedence(.compare) @intrinsic("u64.compare_le") pub const u64.(_ <= _): fn(left: u64, right: u64) -> b8;
@precedence(.compare) @intrinsic("u64.compare_gt") pub const u64.(_ > _): fn(left: u64, right: u64) -> b8;
@precedence(.compare) @intrinsic("u64.compare_ge") pub const u64.(_ >= _): fn(left: u64, right: u64) -> b8;

@precedence(.add) @intrinsic("u128.add") pub const u128.(_ + _): fn(left: u128, right: u128) -> u128;
@precedence(.add) @intrinsic("u128.sub") pub const u128.(_ - _): fn(left: u128, right: u128) -> u128;
@precedence(.multiply) @intrinsic("u128.mul") pub const u128.(_ * _): fn(left: u128, right: u128) -> u128;
@precedence(.multiply) @intrinsic("u128.div") pub const u128.(_ / _): fn(left: u128, right: u128) -> u128;
@precedence(.multiply) @intrinsic("u128.rem") pub const u128.(_ % _): fn(left: u128, right: u128) -> u128;
@precedence(.bit_and) @intrinsic("u128.and") pub const u128.(_ & _): fn(left: u128, right: u128) -> u128;
@precedence(.bit_xor) @intrinsic("u128.xor") pub const u128.(_ ^ _): fn(left: u128, right: u128) -> u128;
@precedence(.bit_or) @intrinsic("u128.or") pub const u128.(_ | _): fn(left: u128, right: u128) -> u128;
@precedence(.equal) @intrinsic("u128.compare_eq") pub const u128.(_ == _): fn(left: u128, right: u128) -> b8;
@precedence(.equal) @intrinsic("u128.compare_ne") pub const u128.(_ != _): fn(left: u128, right: u128) -> b8;
@precedence(.compare) @intrinsic("u128.compare_lt") pub const u128.(_ < _): fn(left: u128, right: u128) -> b8;
@precedence(.compare) @intrinsic("u128.compare_le") pub const u128.(_ <= _): fn(left: u128, right: u128) -> b8;
@precedence(.compare) @intrinsic("u128.compare_gt") pub const u128.(_ > _): fn(left: u128, right: u128) -> b8;
@precedence(.compare) @intrinsic("u128.compare_ge") pub const u128.(_ >= _): fn(left: u128, right: u128) -> b8;

@precedence(.add) @intrinsic("s8.add") pub const s8.(_ + _): fn(left: s8, right: s8) -> s8;
@precedence(.add) @intrinsic("s8.sub") pub const s8.(_ - _): fn(left: s8, right: s8) -> s8;
@precedence(.multiply) @intrinsic("s8.mul") pub const s8.(_ * _): fn(left: s8, right: s8) -> s8;
@precedence(.equal) @intrinsic("s8.compare_eq") pub const s8.(_ == _): fn(left: s8, right: s8) -> b8;
@precedence(.equal) @intrinsic("s8.compare_ne") pub const s8.(_ != _): fn(left: s8, right: s8) -> b8;
@precedence(.compare) @intrinsic("s8.compare_lt") pub const s8.(_ < _): fn(left: s8, right: s8) -> b8;
@precedence(.compare) @intrinsic("s8.compare_le") pub const s8.(_ <= _): fn(left: s8, right: s8) -> b8;
@precedence(.compare) @intrinsic("s8.compare_gt") pub const s8.(_ > _): fn(left: s8, right: s8) -> b8;
@precedence(.compare) @intrinsic("s8.compare_ge") pub const s8.(_ >= _): fn(left: s8, right: s8) -> b8;

@precedence(.add) @intrinsic("s16.add") pub const s16.(_ + _): fn(left: s16, right: s16) -> s16;
@precedence(.add) @intrinsic("s16.sub") pub const s16.(_ - _): fn(left: s16, right: s16) -> s16;
@precedence(.multiply) @intrinsic("s16.mul") pub const s16.(_ * _): fn(left: s16, right: s16) -> s16;
@precedence(.equal) @intrinsic("s16.compare_eq") pub const s16.(_ == _): fn(left: s16, right: s16) -> b8;
@precedence(.equal) @intrinsic("s16.compare_ne") pub const s16.(_ != _): fn(left: s16, right: s16) -> b8;
@precedence(.compare) @intrinsic("s16.compare_lt") pub const s16.(_ < _): fn(left: s16, right: s16) -> b8;
@precedence(.compare) @intrinsic("s16.compare_le") pub const s16.(_ <= _): fn(left: s16, right: s16) -> b8;
@precedence(.compare) @intrinsic("s16.compare_gt") pub const s16.(_ > _): fn(left: s16, right: s16) -> b8;
@precedence(.compare) @intrinsic("s16.compare_ge") pub const s16.(_ >= _): fn(left: s16, right: s16) -> b8;

@precedence(.add) @intrinsic("s32.add") pub const s32.(_ + _): fn(left: s32, right: s32) -> s32;
@precedence(.add) @intrinsic("s32.sub") pub const s32.(_ - _): fn(left: s32, right: s32) -> s32;
@precedence(.multiply) @intrinsic("s32.mul") pub const s32.(_ * _): fn(left: s32, right: s32) -> s32;
@precedence(.equal) @intrinsic("s32.compare_eq") pub const s32.(_ == _): fn(left: s32, right: s32) -> b8;
@precedence(.equal) @intrinsic("s32.compare_ne") pub const s32.(_ != _): fn(left: s32, right: s32) -> b8;
@precedence(.compare) @intrinsic("s32.compare_lt") pub const s32.(_ < _): fn(left: s32, right: s32) -> b8;
@precedence(.compare) @intrinsic("s32.compare_le") pub const s32.(_ <= _): fn(left: s32, right: s32) -> b8;
@precedence(.compare) @intrinsic("s32.compare_gt") pub const s32.(_ > _): fn(left: s32, right: s32) -> b8;
@precedence(.compare) @intrinsic("s32.compare_ge") pub const s32.(_ >= _): fn(left: s32, right: s32) -> b8;

@precedence(.add) @intrinsic("s64.add") pub const s64.(_ + _): fn(left: s64, right: s64) -> s64;
@precedence(.add) @intrinsic("s64.sub") pub const s64.(_ - _): fn(left: s64, right: s64) -> s64;
@precedence(.multiply) @intrinsic("s64.mul") pub const s64.(_ * _): fn(left: s64, right: s64) -> s64;
@precedence(.equal) @intrinsic("s64.compare_eq") pub const s64.(_ == _): fn(left: s64, right: s64) -> b8;
@precedence(.equal) @intrinsic("s64.compare_ne") pub const s64.(_ != _): fn(left: s64, right: s64) -> b8;
@precedence(.compare) @intrinsic("s64.compare_lt") pub const s64.(_ < _): fn(left: s64, right: s64) -> b8;
@precedence(.compare) @intrinsic("s64.compare_le") pub const s64.(_ <= _): fn(left: s64, right: s64) -> b8;
@precedence(.compare) @intrinsic("s64.compare_gt") pub const s64.(_ > _): fn(left: s64, right: s64) -> b8;
@precedence(.compare) @intrinsic("s64.compare_ge") pub const s64.(_ >= _): fn(left: s64, right: s64) -> b8;

@precedence(.add) @intrinsic("s128.add") pub const s128.(_ + _): fn(left: s128, right: s128) -> s128;
@precedence(.add) @intrinsic("s128.sub") pub const s128.(_ - _): fn(left: s128, right: s128) -> s128;
@precedence(.multiply) @intrinsic("s128.mul") pub const s128.(_ * _): fn(left: s128, right: s128) -> s128;
@precedence(.equal) @intrinsic("s128.compare_eq") pub const s128.(_ == _): fn(left: s128, right: s128) -> b8;
@precedence(.equal) @intrinsic("s128.compare_ne") pub const s128.(_ != _): fn(left: s128, right: s128) -> b8;
@precedence(.compare) @intrinsic("s128.compare_lt") pub const s128.(_ < _): fn(left: s128, right: s128) -> b8;
@precedence(.compare) @intrinsic("s128.compare_le") pub const s128.(_ <= _): fn(left: s128, right: s128) -> b8;
@precedence(.compare) @intrinsic("s128.compare_gt") pub const s128.(_ > _): fn(left: s128, right: s128) -> b8;
@precedence(.compare) @intrinsic("s128.compare_ge") pub const s128.(_ >= _): fn(left: s128, right: s128) -> b8;

@precedence(.equal) @intrinsic("b8.compare_eq") pub const b8.(_ == _): fn(left: b8, right: b8) -> b8;
@precedence(.equal) @intrinsic("b8.compare_ne") pub const b8.(_ != _): fn(left: b8, right: b8) -> b8;

// `T.(x)` over each integer type that widens into `T`, R-031, R-044: to a wider type of the same signedness, or from an
// unsigned type to a wider signed one. Every other integer conversion is a `std/convert` call.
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
