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
@precedence(.add) @intrinsic("u8.subtract") pub const u8.(_ - _): fn(left: u8, right: u8) -> u8;
@precedence(.multiply) @intrinsic("u8.multiply") pub const u8.(_ * _): fn(left: u8, right: u8) -> u8;
@precedence(.multiply) @intrinsic("u8.divide") pub const u8.(_ / _): fn(left: u8, right: u8) -> u8;
@precedence(.multiply) @intrinsic("u8.remainder") pub const u8.(_ % _): fn(left: u8, right: u8) -> u8;
@precedence(.bit_and) @intrinsic("u8.bit_and") pub const u8.(_ & _): fn(left: u8, right: u8) -> u8;
@precedence(.bit_xor) @intrinsic("u8.bit_xor") pub const u8.(_ ^ _): fn(left: u8, right: u8) -> u8;
@precedence(.bit_or) @intrinsic("u8.bit_or") pub const u8.(_ | _): fn(left: u8, right: u8) -> u8;
@precedence(.equal) @intrinsic("u8.equal") pub const u8.(_ == _): fn(left: u8, right: u8) -> b8;
@precedence(.equal) @intrinsic("u8.not_equal") pub const u8.(_ != _): fn(left: u8, right: u8) -> b8;
@precedence(.compare) @intrinsic("u8.compare_less") pub const u8.(_ < _): fn(left: u8, right: u8) -> b8;
@precedence(.compare) @intrinsic("u8.compare_less_equal") pub const u8.(_ <= _): fn(left: u8, right: u8) -> b8;
@precedence(.compare) @intrinsic("u8.compare_greater") pub const u8.(_ > _): fn(left: u8, right: u8) -> b8;
@precedence(.compare) @intrinsic("u8.compare_greater_equal") pub const u8.(_ >= _): fn(left: u8, right: u8) -> b8;

@precedence(.add) @intrinsic("u16.add") pub const u16.(_ + _): fn(left: u16, right: u16) -> u16;
@precedence(.add) @intrinsic("u16.subtract") pub const u16.(_ - _): fn(left: u16, right: u16) -> u16;
@precedence(.multiply) @intrinsic("u16.multiply") pub const u16.(_ * _): fn(left: u16, right: u16) -> u16;
@precedence(.multiply) @intrinsic("u16.divide") pub const u16.(_ / _): fn(left: u16, right: u16) -> u16;
@precedence(.multiply) @intrinsic("u16.remainder") pub const u16.(_ % _): fn(left: u16, right: u16) -> u16;
@precedence(.bit_and) @intrinsic("u16.bit_and") pub const u16.(_ & _): fn(left: u16, right: u16) -> u16;
@precedence(.bit_xor) @intrinsic("u16.bit_xor") pub const u16.(_ ^ _): fn(left: u16, right: u16) -> u16;
@precedence(.bit_or) @intrinsic("u16.bit_or") pub const u16.(_ | _): fn(left: u16, right: u16) -> u16;
@precedence(.equal) @intrinsic("u16.equal") pub const u16.(_ == _): fn(left: u16, right: u16) -> b8;
@precedence(.equal) @intrinsic("u16.not_equal") pub const u16.(_ != _): fn(left: u16, right: u16) -> b8;
@precedence(.compare) @intrinsic("u16.compare_less") pub const u16.(_ < _): fn(left: u16, right: u16) -> b8;
@precedence(.compare) @intrinsic("u16.compare_less_equal") pub const u16.(_ <= _): fn(left: u16, right: u16) -> b8;
@precedence(.compare) @intrinsic("u16.compare_greater") pub const u16.(_ > _): fn(left: u16, right: u16) -> b8;
@precedence(.compare) @intrinsic("u16.compare_greater_equal") pub const u16.(_ >= _): fn(left: u16, right: u16) -> b8;

@precedence(.add) @intrinsic("u32.add") pub const u32.(_ + _): fn(left: u32, right: u32) -> u32;
@precedence(.add) @intrinsic("u32.subtract") pub const u32.(_ - _): fn(left: u32, right: u32) -> u32;
@precedence(.multiply) @intrinsic("u32.multiply") pub const u32.(_ * _): fn(left: u32, right: u32) -> u32;
@precedence(.multiply) @intrinsic("u32.divide") pub const u32.(_ / _): fn(left: u32, right: u32) -> u32;
@precedence(.multiply) @intrinsic("u32.remainder") pub const u32.(_ % _): fn(left: u32, right: u32) -> u32;
@precedence(.bit_and) @intrinsic("u32.bit_and") pub const u32.(_ & _): fn(left: u32, right: u32) -> u32;
@precedence(.bit_xor) @intrinsic("u32.bit_xor") pub const u32.(_ ^ _): fn(left: u32, right: u32) -> u32;
@precedence(.bit_or) @intrinsic("u32.bit_or") pub const u32.(_ | _): fn(left: u32, right: u32) -> u32;
@precedence(.equal) @intrinsic("u32.equal") pub const u32.(_ == _): fn(left: u32, right: u32) -> b8;
@precedence(.equal) @intrinsic("u32.not_equal") pub const u32.(_ != _): fn(left: u32, right: u32) -> b8;
@precedence(.compare) @intrinsic("u32.compare_less") pub const u32.(_ < _): fn(left: u32, right: u32) -> b8;
@precedence(.compare) @intrinsic("u32.compare_less_equal") pub const u32.(_ <= _): fn(left: u32, right: u32) -> b8;
@precedence(.compare) @intrinsic("u32.compare_greater") pub const u32.(_ > _): fn(left: u32, right: u32) -> b8;
@precedence(.compare) @intrinsic("u32.compare_greater_equal") pub const u32.(_ >= _): fn(left: u32, right: u32) -> b8;

@precedence(.add) @intrinsic("u64.add") pub const u64.(_ + _): fn(left: u64, right: u64) -> u64;
@precedence(.add) @intrinsic("u64.subtract") pub const u64.(_ - _): fn(left: u64, right: u64) -> u64;
@precedence(.multiply) @intrinsic("u64.multiply") pub const u64.(_ * _): fn(left: u64, right: u64) -> u64;
@precedence(.multiply) @intrinsic("u64.divide") pub const u64.(_ / _): fn(left: u64, right: u64) -> u64;
@precedence(.multiply) @intrinsic("u64.remainder") pub const u64.(_ % _): fn(left: u64, right: u64) -> u64;
@precedence(.bit_and) @intrinsic("u64.bit_and") pub const u64.(_ & _): fn(left: u64, right: u64) -> u64;
@precedence(.bit_xor) @intrinsic("u64.bit_xor") pub const u64.(_ ^ _): fn(left: u64, right: u64) -> u64;
@precedence(.bit_or) @intrinsic("u64.bit_or") pub const u64.(_ | _): fn(left: u64, right: u64) -> u64;
@precedence(.equal) @intrinsic("u64.equal") pub const u64.(_ == _): fn(left: u64, right: u64) -> b8;
@precedence(.equal) @intrinsic("u64.not_equal") pub const u64.(_ != _): fn(left: u64, right: u64) -> b8;
@precedence(.compare) @intrinsic("u64.compare_less") pub const u64.(_ < _): fn(left: u64, right: u64) -> b8;
@precedence(.compare) @intrinsic("u64.compare_less_equal") pub const u64.(_ <= _): fn(left: u64, right: u64) -> b8;
@precedence(.compare) @intrinsic("u64.compare_greater") pub const u64.(_ > _): fn(left: u64, right: u64) -> b8;
@precedence(.compare) @intrinsic("u64.compare_greater_equal") pub const u64.(_ >= _): fn(left: u64, right: u64) -> b8;

@precedence(.add) @intrinsic("u128.add") pub const u128.(_ + _): fn(left: u128, right: u128) -> u128;
@precedence(.add) @intrinsic("u128.subtract") pub const u128.(_ - _): fn(left: u128, right: u128) -> u128;
@precedence(.multiply) @intrinsic("u128.multiply") pub const u128.(_ * _): fn(left: u128, right: u128) -> u128;
@precedence(.multiply) @intrinsic("u128.divide") pub const u128.(_ / _): fn(left: u128, right: u128) -> u128;
@precedence(.multiply) @intrinsic("u128.remainder") pub const u128.(_ % _): fn(left: u128, right: u128) -> u128;
@precedence(.bit_and) @intrinsic("u128.bit_and") pub const u128.(_ & _): fn(left: u128, right: u128) -> u128;
@precedence(.bit_xor) @intrinsic("u128.bit_xor") pub const u128.(_ ^ _): fn(left: u128, right: u128) -> u128;
@precedence(.bit_or) @intrinsic("u128.bit_or") pub const u128.(_ | _): fn(left: u128, right: u128) -> u128;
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
@precedence(.equal) @intrinsic("s8.equal") pub const s8.(_ == _): fn(left: s8, right: s8) -> b8;
@precedence(.equal) @intrinsic("s8.not_equal") pub const s8.(_ != _): fn(left: s8, right: s8) -> b8;
@precedence(.compare) @intrinsic("s8.compare_less") pub const s8.(_ < _): fn(left: s8, right: s8) -> b8;
@precedence(.compare) @intrinsic("s8.compare_less_equal") pub const s8.(_ <= _): fn(left: s8, right: s8) -> b8;
@precedence(.compare) @intrinsic("s8.compare_greater") pub const s8.(_ > _): fn(left: s8, right: s8) -> b8;
@precedence(.compare) @intrinsic("s8.compare_greater_equal") pub const s8.(_ >= _): fn(left: s8, right: s8) -> b8;

@precedence(.add) @intrinsic("s16.add") pub const s16.(_ + _): fn(left: s16, right: s16) -> s16;
@precedence(.add) @intrinsic("s16.subtract") pub const s16.(_ - _): fn(left: s16, right: s16) -> s16;
@precedence(.multiply) @intrinsic("s16.multiply") pub const s16.(_ * _): fn(left: s16, right: s16) -> s16;
@precedence(.equal) @intrinsic("s16.equal") pub const s16.(_ == _): fn(left: s16, right: s16) -> b8;
@precedence(.equal) @intrinsic("s16.not_equal") pub const s16.(_ != _): fn(left: s16, right: s16) -> b8;
@precedence(.compare) @intrinsic("s16.compare_less") pub const s16.(_ < _): fn(left: s16, right: s16) -> b8;
@precedence(.compare) @intrinsic("s16.compare_less_equal") pub const s16.(_ <= _): fn(left: s16, right: s16) -> b8;
@precedence(.compare) @intrinsic("s16.compare_greater") pub const s16.(_ > _): fn(left: s16, right: s16) -> b8;
@precedence(.compare) @intrinsic("s16.compare_greater_equal") pub const s16.(_ >= _): fn(left: s16, right: s16) -> b8;

@precedence(.add) @intrinsic("s32.add") pub const s32.(_ + _): fn(left: s32, right: s32) -> s32;
@precedence(.add) @intrinsic("s32.subtract") pub const s32.(_ - _): fn(left: s32, right: s32) -> s32;
@precedence(.multiply) @intrinsic("s32.multiply") pub const s32.(_ * _): fn(left: s32, right: s32) -> s32;
@precedence(.equal) @intrinsic("s32.equal") pub const s32.(_ == _): fn(left: s32, right: s32) -> b8;
@precedence(.equal) @intrinsic("s32.not_equal") pub const s32.(_ != _): fn(left: s32, right: s32) -> b8;
@precedence(.compare) @intrinsic("s32.compare_less") pub const s32.(_ < _): fn(left: s32, right: s32) -> b8;
@precedence(.compare) @intrinsic("s32.compare_less_equal") pub const s32.(_ <= _): fn(left: s32, right: s32) -> b8;
@precedence(.compare) @intrinsic("s32.compare_greater") pub const s32.(_ > _): fn(left: s32, right: s32) -> b8;
@precedence(.compare) @intrinsic("s32.compare_greater_equal") pub const s32.(_ >= _): fn(left: s32, right: s32) -> b8;

@precedence(.add) @intrinsic("s64.add") pub const s64.(_ + _): fn(left: s64, right: s64) -> s64;
@precedence(.add) @intrinsic("s64.subtract") pub const s64.(_ - _): fn(left: s64, right: s64) -> s64;
@precedence(.multiply) @intrinsic("s64.multiply") pub const s64.(_ * _): fn(left: s64, right: s64) -> s64;
@precedence(.equal) @intrinsic("s64.equal") pub const s64.(_ == _): fn(left: s64, right: s64) -> b8;
@precedence(.equal) @intrinsic("s64.not_equal") pub const s64.(_ != _): fn(left: s64, right: s64) -> b8;
@precedence(.compare) @intrinsic("s64.compare_less") pub const s64.(_ < _): fn(left: s64, right: s64) -> b8;
@precedence(.compare) @intrinsic("s64.compare_less_equal") pub const s64.(_ <= _): fn(left: s64, right: s64) -> b8;
@precedence(.compare) @intrinsic("s64.compare_greater") pub const s64.(_ > _): fn(left: s64, right: s64) -> b8;
@precedence(.compare) @intrinsic("s64.compare_greater_equal") pub const s64.(_ >= _): fn(left: s64, right: s64) -> b8;

@precedence(.add) @intrinsic("s128.add") pub const s128.(_ + _): fn(left: s128, right: s128) -> s128;
@precedence(.add) @intrinsic("s128.subtract") pub const s128.(_ - _): fn(left: s128, right: s128) -> s128;
@precedence(.multiply) @intrinsic("s128.multiply") pub const s128.(_ * _): fn(left: s128, right: s128) -> s128;
@precedence(.equal) @intrinsic("s128.equal") pub const s128.(_ == _): fn(left: s128, right: s128) -> b8;
@precedence(.equal) @intrinsic("s128.not_equal") pub const s128.(_ != _): fn(left: s128, right: s128) -> b8;
@precedence(.compare) @intrinsic("s128.compare_less") pub const s128.(_ < _): fn(left: s128, right: s128) -> b8;
@precedence(.compare) @intrinsic("s128.compare_less_equal") pub const s128.(_ <= _): fn(left: s128, right: s128) -> b8;
@precedence(.compare) @intrinsic("s128.compare_greater") pub const s128.(_ > _): fn(left: s128, right: s128) -> b8;
@precedence(.compare) @intrinsic("s128.compare_greater_equal") pub const s128.(_ >= _): fn(
    left: s128,
    right: s128,
) -> b8;

@precedence(.equal) @intrinsic("b8.equal") pub const b8.(_ == _): fn(left: b8, right: b8) -> b8;
@precedence(.equal) @intrinsic("b8.not_equal") pub const b8.(_ != _): fn(left: b8, right: b8) -> b8;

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

// The control forms, R-275: templates over the core `switch` and `loop`, R-267, each body one `quote` a use copies,
// R-268. An operand of a plain type is evaluated once, where the quote places it; `meta.Code` is lazy, and
// `meta.LoopBody` lazy code the template's own loop owns, so a bare `break` in it leaves that loop, R-271. An `else`
// takes a block or another `if`, R-061.
pub const (if _ {_}) := fn(condition: b8, $then: meta.Code) -> meta.Code {
    return quote {
        switch $condition {
            case true { $then }
            case false {}
        }
    };
};

pub const (if _ {_} else _) := fn(condition: b8, $then: meta.Code, $otherwise: meta.Code) -> meta.Code {
    return quote {
        switch $condition {
            case true { $then }
            case false { $otherwise }
        }
    };
};

// `if let` is one arm, its let-chain the arm's guard, R-276.
pub const (if let _ := _ {_}) := fn($binding: meta.Pattern, value: $T, $then: meta.Code) -> meta.Code {
    return quote {
        switch $value {
            case $binding { $then }
            case _ {}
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
            case $binding { $then }
            case _ { $otherwise }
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
            case $binding if $guard { $then }
            case _ {}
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
            case $binding if $guard { $then }
            case _ { $otherwise }
        }
    };
};

// A condition before the first `let` is what the `switch` reads, and the entries after it are the guard, R-276.
pub const (if _ and _ {_}) := fn(condition: b8, $guard: meta.Code, $then: meta.Code) -> meta.Code {
    return quote {
        switch $condition {
            case true if $guard { $then }
            case _ {}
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
            case true if $guard { $then }
            case _ { $otherwise }
        }
    };
};

// The names the pattern binds are the statement's, so the statements after it read them.
pub const (let _ := _ else {_}) := fn($binding: meta.Pattern, value: $T, $otherwise: meta.Code) -> meta.Code {
    return quote {
        let $binding := switch $value {
            case $binding { $binding }
            case _ { $otherwise }
        };
    };
};

// A `while`'s condition is lazy, so it runs on every iteration, and one without a `limit` hands `limit none` on, R-067.
pub const (while _ {_}) := fn($condition: meta.Code, $body: meta.LoopBody) -> meta.Code {
    return quote {
        loop limit none {
            switch $condition {
                case true { $body }
                case false { break; }
            }
        }
    };
};

pub const (while _ limit _ {_}) := fn(
    $condition: meta.Code,
    $bound: meta.Limit,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop limit $bound {
            switch $condition {
                case true { $body }
                case false { break; }
            }
        }
    };
};

pub const (while:_ _ {_}) := fn($label: meta.Code, $condition: meta.Code, $body: meta.LoopBody) -> meta.Code {
    return quote {
        loop:$label limit none {
            switch $condition {
                case true { $body }
                case false { break; }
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
                case true { $body }
                case false { break; }
            }
        }
    };
};

pub const (while let _ := _ {_}) := fn(
    $binding: meta.Pattern,
    $value: meta.Code,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop limit none {
            switch $value {
                case $binding { $body }
                case _ { break; }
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
                case $binding { $body }
                case _ { break; }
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
                case $binding if $guard { $body }
                case _ { break; }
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
                case $binding if $guard { $body }
                case _ { break; }
            }
        }
    };
};

pub const (while _ and _ {_}) := fn(
    $condition: meta.Code,
    $guard: meta.Code,
    $body: meta.LoopBody,
) -> meta.Code {
    return quote {
        loop limit none {
            switch $condition {
                case true if $guard { $body }
                case _ { break; }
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
                case true if $guard { $body }
                case _ { break; }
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
                case true if $guard { $body }
                case _ { break; }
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
                case true if $guard { $body }
                case _ { break; }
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
                case $binding { $body }
                case _ { break; }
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
                case $binding { $body }
                case _ { break; }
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
                case $binding if $guard { $body }
                case _ { break; }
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
                case $binding if $guard { $body }
                case _ { break; }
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
                case .some($binding) { $body }
                case .none { break; }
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
                case .some($binding) { $body }
                case .none { break; }
            }
        }
    };
};

// The boolean operators, R-101: the left of `and` and `or` runs once and the right only when it decides.
@precedence(.and)
pub const (_ and _) := fn(left: b8, $right: meta.Code) -> meta.Code {
    return quote {
        switch $left {
            case true { $right }
            case false { false }
        }
    };
};

@precedence(.or)
pub const (_ or _) := fn(left: b8, $right: meta.Code) -> meta.Code {
    return quote {
        switch $left {
            case true { true }
            case false { $right }
        }
    };
};

@precedence(.not)
pub const (not _) := fn(value: b8) -> meta.Code {
    return quote {
        switch $value {
            case true { false }
            case false { true }
        }
    };
};
