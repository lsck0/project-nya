//! Every form that is legal in an interface alone, a `.ni` file: R-086, R-227, R-304. The marks are those of
//! exposition.nl. The scope line, `@c_import` and `@c_layout` are legal in a `.nl` file too and stand there as well.
scope interface;

// Constants, which always state their type: an integer, a negative one, a float, a truth value, a C string, an enum's.
pub const FLAG_VIDEO: u32 = 32;
pub const OFFSET_LOWEST: c_int = -1;
pub const RATIO: f32 = 3.1415927;
pub const IS_SHARED: b8 = true;
pub const VERSION: *u8 = "6.2";
pub const LEVEL_DEFAULT: Level = .LEVEL_LOW;

pub const Level := enum open u32 {
    LEVEL_LOW = 0;
    LEVEL_HIGH = 1;
};

// Functions of C, declared with a type and no value.
@c_import(.{ library = "c" })
pub const getpid: fn() -> c_int;
@c_import(.{ library = "c", variadic = true })
pub const printf: fn(format: *u8) -> c_int;

// Bit fields.
// not checked yet: P8
@c_layout
pub const Flags := struct {
    low: bits(3) = 0;
    high: bits(5) = 0;
};

// A union without a tag.
// not checked yet: P8
@c_union
pub const Number := union {
    integer: s32;
    float: f32;
};

// The members of an anonymous struct or union, usable as the struct's own.
// not checked yet: P8
@c_layout
pub const Tagged := struct {
    tag: u32 = 0;
    @c_promoted anonymous_0: Number;
};
