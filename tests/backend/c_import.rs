//! `crates/backend/src/c_import.rs`: `@c_import` calls into the platform's C library under the C calling convention.

use std::fmt::Write;
use std::path::Path;
use std::sync::Arc;

use backend::c_import::{CSignatureTable, CSignatureView, ModuleSignatures};
use backend::codegen_llvm::{CodegenError, CodegenOptions, modules_generate};
use backend::ir::{Class, Field, FunctionBuilder, Module, SymbolKind, Symbols, Type};
use frontend::loader::LIBRARY_VARIABLE;
use fuzz::checkout::std_write;
use fuzz::differential::{Run, clang_link, object_build, process_run};
use harness::jobs::ThreadExecutor;
use harness::sim::{Platform, Random, Seed, SimulatedEnvironment};
use nya_native::NativeError;
use nya_native::c_abi::Passing;

use crate::program_run;

const C_CALLS_SEED: Seed = Seed(0x6361_6c6c_735f_6331);
const C_CALL_COUNT: u64 = 64;
const S32_MAGNITUDE_MAX: u64 = (1 << 31) - 1;
const S64_MAGNITUDE_MAX: u64 = (1 << 63) - 1;
const ASCII_COUNT: u64 = 128;
const TEXT_LENGTH_MAX: u64 = 24;

/// One call of a scalar C function the seed picks, written as a nya `b8` expression comparing the C result with the
/// value computed here.
fn c_call_check(random: &mut Random) -> String {
    match random.below(4) {
        0 => {
            let magnitude = random.below(S32_MAGNITUDE_MAX + 1);
            let operand = if random.below(2) == 0 { format!("zero_s32 - {magnitude}") } else { magnitude.to_string() };
            format!("abs({operand}) == {magnitude}")
        }
        1 => {
            let magnitude = random.below(S64_MAGNITUDE_MAX + 1);
            let operand = if random.below(2) == 0 { format!("zero_s64 - {magnitude}") } else { magnitude.to_string() };
            format!("absolute_long({operand}) == {magnitude}")
        }
        2 => {
            let character = u8::try_from(random.below(ASCII_COUNT)).expect("an ASCII code fits a byte");
            format!("toupper({character}) == {}", character.to_ascii_uppercase())
        }
        _ => {
            let length = random.below(TEXT_LENGTH_MAX + 1);
            let text: String = (0..length)
                .map(|_| char::from(b'a' + u8::try_from(random.below(26)).expect("a letter index fits a byte")))
                .collect();
            format!("strlen(\"{text}\") == {length}")
        }
    }
}

#[test]
fn r057_c_import_symbol_names_another_and_scalar_calls_match_c() {
    let mut random = Random::from_seed(C_CALLS_SEED);
    let mut checks = String::new();
    for _ in 0..C_CALL_COUNT {
        writeln!(checks, "    flag_put({});", c_call_check(&mut random)).expect("a String takes the text");
    }
    let source = format!(
        "scope main;

@c_import(.{{ library = \"c\", symbol = \"labs\" }})
const absolute_long: fn(value: s64) -> s64;
@c_import(.{{ library = \"c\" }}) const abs: fn(value: s32) -> s32;
@c_import const toupper: fn(character: s32) -> s32;
@c_import(.{{ library = \"c\" }}) const strlen: fn(bytes: *u8) -> u64;

const flag_put := fn(passed: b8) {{
    switch passed {{
        case true: {{ byte_put(49); }};
        case false: {{ byte_put(48); }};
    }}
}};

const main := fn() {{
    let zero_s32: s32 = 0;
    let zero_s64: s64 = 0;
{checks}    byte_put(10);
}};
"
    );
    let (code, output) = program_run("r057_c_calls", &source);
    assert_eq!(code, 0, "the program builds and runs, seed {C_CALLS_SEED:?}: {output:?}");
    let expected = format!("{}\n", "1".repeat(C_CALL_COUNT as usize));
    assert_eq!(output, expected, "every C result equals the one computed here, seed {C_CALLS_SEED:?}");
}

/// The nya program `source` and the C file `callee`, which clang builds, linked in a directory called `name`.
struct ProgramWithC<'a> {
    name: &'a str,
    source: &'a [u8],
    callee: &'a [u8],
}

/// What a program prints.
fn program_with_c_run(program: &ProgramWithC<'_>) -> String {
    printed_by(program.name, &platform_with_c_run(&Platform::real(), program))
}

/// What `program_with_c_run` gives, of a program that imports the scope `callee`, a binding of the text `binding` in a
/// toolchain's library of the test's own.
fn program_with_binding_run(program: &ProgramWithC<'_>, binding: &[u8]) -> String {
    printed_by(program.name, &program_with_binding_output(program, binding))
}

/// How the program of `program_with_binding_run` ends, whatever its exit code.
fn program_with_binding_output(program: &ProgramWithC<'_>, binding: &[u8]) -> Run {
    let platform = Platform::real();
    let library = Path::new(env!("CARGO_TARGET_TMPDIR")).join("c_import").join(program.name).join("lib");
    std_write(platform.files.as_ref(), &library.join("std"));
    platform.files.write(&library.join("bindings/callee.ni"), binding).expect("the binding writes");
    let named = (LIBRARY_VARIABLE.to_owned(), library.to_string_lossy().into_owned());
    let environment = SimulatedEnvironment::new(Vec::new(), vec![named], 1);
    platform_with_c_run(&Platform { environment: Arc::new(environment), ..platform }, program)
}

fn platform_with_c_run(platform: &Platform, program: &ProgramWithC<'_>) -> Run {
    let &ProgramWithC { name, source, callee } = program;
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("c_import").join(name);
    let path = |name: &str| directory.join(name);
    platform.files.write(&path("main.nl"), source).expect("the source writes");
    platform.files.write(&path("callee.c"), callee).expect("the callee writes");
    object_build(platform, &path("main.nl"), None, &path("main.o")).expect("the program builds to an object");
    clang_link(platform, &[&path("callee.c"), &path("main.o")], &path("caller"), &directory).expect("the objects link");
    process_run(platform, &path("caller"), &[], &directory).expect("the caller runs")
}

fn printed_by(name: &str, output: &Run) -> String {
    assert_eq!(output.exit_code, Some(0), "{name}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Narrow scalars either side of zero reach clang-built C as they are, the last of twelve on the stack, and
/// each result comes back at its width and passes on into C, R-057, R-315.
#[test]
fn scalars_reach_clang_built_c_and_its_results_come_back() {
    let source = b"scope main;

@c_import const mixed: fn(a: s8, b: u8, c: s16, d: u16, e: s32, f: u32, g: s64, h: u64, i: s8, j: u8, k: s16, l: b8) -> s8;
@c_import const low: fn() -> s8;
@c_import const wide: fn() -> u16;
@c_import const flag: fn(value: s8) -> b8;
@c_import const show: fn(a: s8, b: u16, c: b8) -> void;

const main := fn() {
    let small := low();
    let returned := mixed(small, 255, 32767, 65535, 2147483647, 4294967295, 5, 6, small, 254, 7, small == low());
    show(returned, wide(), flag(small));
};
";
    let callee = b"#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
int8_t low(void) { return -128; }
uint16_t wide(void) { return 65535; }
bool flag(int8_t value) { return value < 0; }
int8_t mixed(int8_t a, uint8_t b, int16_t c, uint16_t d, int32_t e, uint32_t f, int64_t g, uint64_t h, int8_t i,
             uint8_t j, int16_t k, bool l) {
    printf(\"%d %d %d %d %d %u %lld %llu %d %d %d %d\\n\", a, b, c, d, e, f, (long long)g, (unsigned long long)h, i, j, k, l);
    return -3;
}
void show(int8_t a, uint16_t b, bool c) { printf(\"%d %d %d\\n\", a, b, c); }
";
    let printed = program_with_c_run(&ProgramWithC { name: "scalars", source, callee });
    let expected = "-128 255 32767 65535 2147483647 4294967295 5 6 -128 254 7 1\n-3 65535 1\n";
    assert_eq!(printed, expected);
}

/// Values of C's types cross both ways as clang-built C passes them, R-303: structs in registers and in memory, with an
/// array, a struct and a callback in them, a `u128`, a vector, the number types whose width is the target's, R-304,
/// and what a variadic function's own parameters leave open, promoted, R-057. A `c_fn` C gave is called, R-201.
#[test]
fn structs_unions_and_callbacks_cross_to_clang_built_c_and_back() {
    let source = b"scope main;

const meta := scope \"std/meta\";

@c_layout const Point := struct { column: f32 = 0; row: f32 = 0; };
@c_layout const Span := struct { start: c_int = 0; is_open: b8 = false; end: f64 = 0; };
@c_layout const Identifier := struct { bytes: u8[16] = u8[16].{}; };
@c_layout const Box := struct { least: Point = .{}; most: Point = .{}; tag: s8 = 0; count: c_long = 0; };
const Change := ?c_fn(fn(point: Point, by: c_int) -> Point);
@c_layout const Brush := struct { change: Change = .none; width: u16 = 0; };

@c_import const point_swap: fn(point: Point) -> Point;
@c_import const span_grow: fn(before: c_int, span: Span, by: f64) -> Span;
@c_import const identifier_make: fn(start: u8) -> Identifier;
@c_import const identifier_sum: fn(identifier: Identifier) -> u32;
@c_import const box_grow: fn(box: Box, by: Point) -> Box;
@c_import const change_find: fn(is_found: b8) -> Change;
@c_import const brush_use: fn(brush: Brush) -> Point;
@c_import const wide_add: fn(before: u8, left: u128, right: u128) -> u128;
@c_import const lanes_scale: fn(lanes: f32x4, by: f32) -> f32x4;
@c_import(.{ variadic = true }) const line_print: fn(format: *u8) -> c_int;

const main := fn() {
    let point := point_swap(.{ column = 1.5, row = 2.5 });
    line_print(\"%g %g\", point.column, point.row);
    let span := span_grow(3, .{ start = -4, is_open = true, end = 0.5 }, 0.25);
    line_print(\"%d %d %g\", span.start, span.is_open, span.end);
    let identifier := identifier_make(10);
    line_print(\"%d %u\", identifier.bytes[15], identifier_sum(identifier));
    let box := box_grow(.{ least = .{ column = 1, row = 2 }, tag = -7, count = -5000000000 }, .{ column = 8, row = 9 });
    line_print(\"%g %g %d %ld\", box.least.row, box.most.column, box.tag, box.count);
    let change := change_find(true);
    if let .some(called) := change {
        let changed := called(point, 3);
        line_print(\"%g %g\", changed.column, changed.row);
    }
    if let .some(called) := change_find(false) {
        line_print(\"found\");
    }
    let used := brush_use(.{ change = change, width = 7 });
    line_print(\"%g %g\", used.column, used.row);
    if wide_add(1, 340282366920938463463374607431768211450, 5) == 0 { line_print(\"wide\"); }
    let lanes := lanes_scale(f32x4.{1, 2, 3, 4}, 0.5);
    line_print(\"%g %g\", lanes[0], lanes[3]);
    let small: s8 = -9;
    let narrow: u16 = 65535;
    let long: c_long = -6000000000;
    let text: *u8 = \"text\";
    line_print(\"%d %d %ld %s\", small, narrow, long, text);
};
";
    let callee = b"#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
typedef struct { float column, row; } Point;
typedef struct { int start; bool is_open; double end; } Span;
typedef struct { uint8_t bytes[16]; } Identifier;
typedef struct { Point least, most; signed char tag; long count; } Box;
typedef Point (*Change)(Point point, int by);
typedef struct { Change change; uint16_t width; } Brush;
Point point_swap(Point point) { return (Point){ point.row, point.column }; }
Span span_grow(int before, Span span, double by) {
    return (Span){ span.start - before, !span.is_open, span.end + by };
}
Identifier identifier_make(uint8_t start) {
    Identifier made;
    for (int index = 0; index < 16; index++) made.bytes[index] = (uint8_t)(start + index);
    return made;
}
uint32_t identifier_sum(Identifier identifier) {
    uint32_t sum = 0;
    for (int index = 0; index < 16; index++) sum += identifier.bytes[index];
    return sum;
}
Box box_grow(Box box, Point by) {
    box.most = by;
    box.least.row += by.row;
    box.count -= box.tag;
    return box;
}
static Point point_scale(Point point, int by) { return (Point){ point.column * by, point.row * by }; }
Change change_find(bool is_found) { return is_found ? point_scale : NULL; }
Point brush_use(Brush brush) { return brush.change((Point){ 1, 2 }, brush.width); }
unsigned __int128 wide_add(uint8_t before, unsigned __int128 left, unsigned __int128 right) {
    return before + left + right;
}
typedef float Lanes __attribute__((vector_size(16)));
Lanes lanes_scale(Lanes lanes, float by) { return lanes * by; }
int line_print(const char *format, ...) {
    va_list arguments;
    va_start(arguments, format);
    int printed = vprintf(format, arguments);
    va_end(arguments);
    putchar('\\n');
    return printed;
}
";
    let printed = program_with_c_run(&ProgramWithC { name: "aggregates", source, callee });
    let expected =
        "2.5 1.5\n-7 0 0.75\n25 280\n11 8 -7 -4999999993\n7.5 4.5\n7 14\nwide\n0.5 2\n-9 65535 -6000000000 text\n";
    assert_eq!(printed, expected);
}

/// C's `long double`, R-304: by value alone, in a struct and in an array of one, and behind the parameters of a variadic
/// function.
#[test]
fn a_long_double_crosses_to_clang_built_c_and_back() {
    let source = b"scope main;

const meta := scope \"std/meta\";

@c_layout const Alone := struct { value: c_longdouble; };
@c_layout const Wide := struct { tag: c_char = 0; value: c_longdouble; others: c_longdouble[2]; };

@c_import const long_make: fn(from: c_double) -> c_longdouble;
@c_import const long_add: fn(left: c_longdouble, by: c_short, right: c_longdouble) -> c_longdouble;
@c_import const alone_turn: fn(alone: Alone) -> Alone;
@c_import const wide_turn: fn(wide: Wide) -> Wide;
@c_import const long_read: fn(value: *c_longdouble) -> c_double;
@c_import(.{ variadic = true }) const line_print: fn(format: *u8) -> c_int;

const main := fn() {
    let half := long_make(0.5);
    let sum := long_add(half, 3, long_make(-8.25));
    line_print(\"%Lg %d %Lg\", sum, 7, half);
    let alone := alone_turn(.{ value = sum });
    line_print(\"%g\", long_read(&alone.value));
    let mut wide := meta.zero(Wide);
    wide.tag = 5;
    wide.value = sum;
    wide.others[1] = half;
    let turned := wide_turn(wide);
    line_print(\"%d %Lg %Lg %Lg\", turned.tag, turned.value, turned.others[0], turned.others[1]);
};
";
    let callee = b"#include <stdarg.h>
#include <stdio.h>
typedef struct { long double value; } Alone;
typedef struct { char tag; long double value; long double others[2]; } Wide;
long double long_make(double from) { return from; }
long double long_add(long double left, short by, long double right) { return left + by + right; }
Alone alone_turn(Alone alone) { return (Alone){ -alone.value }; }
Wide wide_turn(Wide wide) { return (Wide){ wide.tag + 1, wide.others[1], { wide.value, wide.others[0] } }; }
double long_read(const long double *value) { return *value; }
int line_print(const char *format, ...) {
    va_list arguments;
    va_start(arguments, format);
    int printed = vprintf(format, arguments);
    va_end(arguments);
    putchar('\\n');
    return printed;
}
";
    let printed = program_with_c_run(&ProgramWithC { name: "long_double", source, callee });
    assert_eq!(printed, "-4.75 7 0.5\n4.75\n6 0.5 -4.75 0\n");
}

/// An enum crosses as its integer, R-037: alone, in a struct, from C where it is open, and promoted behind the
/// parameters of a variadic function.
#[test]
fn enums_cross_to_clang_built_c_and_back() {
    let binding = b"scope callee;

pub const Side := enum open u32 { left = 0; right = 7; };
pub const Step := enum open s8 { back = -2; ahead = 3; };
@c_layout pub const Move := struct { step: Step; side: Side; };
@c_import pub const side_other: fn(side: Side) -> Side;
@c_import pub const move_turn: fn(move: Move) -> Move;
@c_import(.{ variadic = true }) pub const line_print: fn(format: *u8) -> c_int;
";
    let source = b"scope main;

const c := scope \"callee\";
const meta := scope \"std/meta\";

const Closed := enum u16 { most = 65535; };

const main := fn() {
    let side := c.side_other(.left);
    if side == .right { c.line_print(\"right %u\", side); }
    let turned := c.move_turn(.{ step = .back, side = side });
    if turned.step == .ahead { c.line_print(\"%d %u %d\", turned.step, meta.enum_value(turned.side), Closed.most); }
    c.line_print(\"%d\", c.move_turn(turned).step);
};
";
    let callee = b"#include <stdarg.h>
#include <stdio.h>
typedef enum { LEFT = 0, RIGHT = 7 } Side;
typedef struct { signed char step; Side side; } Move;
Side side_other(Side side) { return side == LEFT ? RIGHT : LEFT; }
Move move_turn(Move move) { return (Move){ move.step == -2 ? 3 : -100, side_other(move.side) }; }
int line_print(const char *format, ...) {
    va_list arguments;
    va_start(arguments, format);
    int printed = vprintf(format, arguments);
    va_end(arguments);
    putchar('\\n');
    return printed;
}
";
    let printed = program_with_binding_run(&ProgramWithC { name: "enums", source, callee }, binding);
    assert_eq!(printed, "right 7\n3 0 65535\n-100\n");
}

/// A `@c_union` crosses by value and behind a pointer as the bytes C reads and wrote, whatever its members are, R-227.
#[test]
fn c_unions_cross_to_clang_built_c_and_back() {
    let binding = b"scope callee;

@c_union pub const Number := union { whole: u32; real: f32; };
@c_layout pub const Press := struct { kind: u32; column: f32; row: f32; };
@c_union pub const Event := union { kind: u32; press: Press; padding: u8[64]; };
@c_union pub const Mixed := union { whole: s64; pair: f64x2; };
@c_layout pub const Held := struct { number: Number; label: u16; };
@c_import pub const number_real: fn(value: f32) -> Number;
@c_import pub const number_print: fn(number: Number, held: Held) -> void;
@c_import pub const event_press: fn(column: f32) -> Event;
@c_import pub const event_print: fn(event: Event) -> void;
@c_import pub const event_fill: fn(event: *mut Event) -> b8;
@c_import pub const mixed_double: fn(mixed: Mixed) -> Mixed;
";
    let source = b"scope main;

const c := scope \"callee\";
const meta := scope \"std/meta\";

const main := fn() {
    let number := c.number_real(1.5);
    let bits: u32 = meta.c_union_read(u32, number);
    c.number_print(number, .{ number = number, label = 7 });
    let real: f32 = meta.c_union_read(f32, number);
    if bits == 1069547520 and real == 1.5 {
        c.number_print(number, .{ number = c.number_real(2.5), label = 65535 });
    }
    let mut event := c.event_press(3.25);
    c.event_print(event);
    if c.event_fill(&mut event) {
        let press := meta.c_union_read(c.Press, event);
        c.number_print(c.number_real(press.row), .{ number = number, label = 1 });
        c.event_print(event);
    }
    let mixed := c.mixed_double(meta.zero(c.Mixed));
    let whole: s64 = meta.c_union_read(s64, c.mixed_double(mixed));
    if whole == 4613937818241073152 { c.event_print(event); }
};
";
    let callee = b"#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
typedef union { uint32_t whole; float real; } Number;
typedef struct { uint32_t kind; float column, row; } Press;
typedef union { uint32_t kind; Press press; uint8_t padding[64]; } Event;
typedef double Pair __attribute__((vector_size(16)));
typedef union { int64_t whole; Pair pair; } Mixed;
typedef struct { Number number; uint16_t label; } Held;
Number number_real(float value) { return (Number){ .real = value }; }
void number_print(Number number, Held held) { printf(\"%g %g %d\\n\", number.real, held.number.real, held.label); }
Event event_press(float column) { return (Event){ .press = { 9, column, 0.5f } }; }
void event_print(Event event) { printf(\"%u %g %g\\n\", event.kind, event.press.column, event.press.row); }
bool event_fill(Event *event) { event->press.row = 6; event->kind++; return true; }
Mixed mixed_double(Mixed mixed) {
    mixed.pair[0] = mixed.pair[0] * 2 + 1;
    mixed.pair[1] = -1;
    return mixed;
}
";
    let printed = program_with_binding_run(&ProgramWithC { name: "unions", source, callee }, binding);
    assert_eq!(printed, "1.5 1.5 7\n1.5 2.5 65535\n9 3.25 0.5\n6 1.5 1\n10 3.25 6\n10 3.25 6\n");
}

/// A `b8` that C wrote as neither 0 nor 1 ends the program with the trap `tag` where nya first has it, R-329: as the
/// result of a call or in a struct C gives, by its name, through a `c_fn` or as a function value, and in a member of a
/// C union. One of 0 or 1 passes on. A function value names no call, so its trap names the import.
#[test]
fn a_byte_of_c_that_is_no_b8_traps_where_nya_takes_it() {
    const PROGRAM_LINE: &str = "main.nl:9:";
    const FLAG_MAKE_LINE: &str = "callee.ni:13:";
    const PAIR_MAKE_LINE: &str = "callee.ni:7:";
    let binding = b"scope callee;

@c_layout pub const Pair := struct { count: u32; flag: b8; };
@c_layout pub const Nested := struct { pair: Pair; other: Pair; size: u64; };
@c_union pub const Event := union { kind: u32; pair: Pair; flag: b8; padding: u8[32]; };
@c_layout pub const Held := struct { event: Event; };
@c_import pub const pair_make: fn(byte: u8) -> Pair;
@c_import pub const nested_make: fn(byte: u8) -> Nested;
@c_import pub const nested_find: fn() -> ?c_fn(fn(byte: u8) -> Nested);
@c_import pub const event_fill: fn(event: *mut Event, byte: u8) -> b8;
@c_import pub const held_make: fn(byte: u8) -> Held;
@c_import pub const flag_print: fn(flag: b8);
@c_import pub const flag_make: fn(byte: u8) -> b8;
@c_import pub const flag_find: fn() -> ?c_fn(fn(byte: u8) -> b8);
";
    let callee = b"#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
typedef struct { uint32_t count; uint8_t flag; } Pair;
typedef struct { Pair pair, other; uint64_t size; } Nested;
typedef union { uint32_t kind; Pair pair; uint8_t flag; uint8_t padding[32]; } Event;
typedef struct { Event event; } Held;
Pair pair_make(uint8_t byte) { return (Pair){ 7, byte }; }
Nested nested_make(uint8_t byte) { return (Nested){ { 1, 1 }, { 2, byte }, 3 }; }
Nested (*nested_find(void))(uint8_t) { return nested_make; }
bool event_fill(Event *event, uint8_t byte) { memset(event, byte, sizeof *event); return true; }
Held held_make(uint8_t byte) { Held held; event_fill(&held.event, byte); return held; }
uint8_t flag_make(uint8_t byte) { return byte; }
uint8_t (*flag_find(void))(uint8_t) { return flag_make; }
void flag_print(bool flag) { puts(flag ? \"true\" : \"false\"); fflush(stdout); }
";
    for (name, taken, line) in [
        ("result", "c.flag_print(c.flag_make(BYTE));", PROGRAM_LINE),
        ("result_unread", "c.flag_make(BYTE); c.flag_print(BYTE == 1);", PROGRAM_LINE),
        (
            "result_condition",
            "if c.flag_make(BYTE) { c.flag_print(true); } else { c.flag_print(false); }",
            PROGRAM_LINE,
        ),
        ("result_c_fn", "if let .some(make) := c.flag_find() { c.flag_print(make(BYTE)); }", PROGRAM_LINE),
        ("result_value", "let make: fn(byte: u8) -> b8 = c.flag_make; c.flag_print(make(BYTE));", FLAG_MAKE_LINE),
        (
            "struct_value",
            "let make: fn(byte: u8) -> c.Pair = c.pair_make; c.flag_print(make(BYTE).flag);",
            PAIR_MAKE_LINE,
        ),
        ("struct", "c.flag_print(c.pair_make(BYTE).flag);", PROGRAM_LINE),
        ("struct_unread", "let count := c.pair_make(BYTE).count; c.flag_print(count == 0 or BYTE == 1);", PROGRAM_LINE),
        ("struct_nested", "c.flag_print(c.nested_make(BYTE).other.flag);", PROGRAM_LINE),
        ("c_fn", "if let .some(make) := c.nested_find() { c.flag_print(make(BYTE).other.flag); }", PROGRAM_LINE),
        (
            "union_struct",
            "c.event_fill(&mut event, BYTE); c.flag_print(meta.c_union_read(c.Pair, event).flag);",
            PROGRAM_LINE,
        ),
        ("union_flag", "c.event_fill(&mut event, BYTE); c.flag_print(meta.c_union_read(b8, event));", PROGRAM_LINE),
        ("union_held", "event = c.held_make(BYTE).event; c.flag_print(meta.c_union_read(b8, event));", PROGRAM_LINE),
    ] {
        for (byte, expected) in [(0, "false\n"), (1, "true\n"), (2, ""), (255, "")] {
            let source = format!(
                "scope main;\n\nconst c := scope \"callee\";\nconst meta := scope \"std/meta\";\n\nconst main := fn() {{\n    \
                 let mut event := meta.zero(c.Event);\n    event = meta.zero(c.Event);\n    {}\n}};\n",
                taken.replace("BYTE", &byte.to_string())
            );
            let program = ProgramWithC { name: &format!("b8_{name}_{byte}"), source: source.as_bytes(), callee };
            let output = program_with_binding_output(&program, binding);
            let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
            if byte <= 1 {
                assert_eq!((output.exit_code, stdout.as_ref()), (Some(0), expected), "{name} of {byte}: {stderr}");
                continue;
            }
            assert_eq!((output.exit_code, stdout.as_ref()), (Some(101), ""), "{name} of {byte}: {stderr}");
            let first = stderr.lines().next().unwrap_or_default();
            assert!(first.starts_with("trap: tag at "), "{name} of {byte}: {first}");
            assert!(first.contains(line), "{name} of {byte} names the line: {first}");
        }
    }
}

/// A function calling a C function with the value at an address, of the type `argument` adds, `fixed` parameters of a
/// variadic one before it.
fn call_module(argument: impl FnOnce(&mut FunctionBuilder) -> Type, fixed: Option<u32>) -> Module {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.call");
    let pointer = Type::class(Class::Pointer);
    let mut builder = FunctionBuilder::new(symbol, &[pointer], Type::VOID);
    let argument = argument(&mut builder);
    let address = builder.address(symbols.add(SymbolKind::CFunction, b"c_function"));
    let value = builder.load(argument, builder.parameter(0));
    match fixed {
        Some(fixed) => builder.call_c_variadic(address, Type::VOID, fixed, &[builder.parameter(0), value]),
        None => builder.call_c(address, Type::VOID, &[value]),
    };
    builder.return_value(None);
    Module { name: "unit".to_owned(), symbols, functions: vec![builder.finish()], entry: None }
}

/// A function that C calls, which hands its one value of the type `exchanged` adds to a C function and returns what
/// that gives back.
fn exchange_module(exchanged: impl FnOnce(&mut FunctionBuilder) -> Type) -> Module {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.exchange");
    let aggregate = Type::layout(0);
    let mut builder = FunctionBuilder::new(symbol, &[aggregate], aggregate);
    assert_eq!(exchanged(&mut builder), aggregate);
    builder.c_symbol_set(symbols.add(SymbolKind::CFunction, b"exchange"));
    let address = builder.address(symbols.add(SymbolKind::CFunction, b"c_function"));
    let returned = builder.call_c(address, aggregate, &[builder.parameter(0)]);
    builder.return_value(Some(returned));
    Module { name: "unit".to_owned(), symbols, functions: vec![builder.finish()], entry: None }
}

fn pair_add(builder: &mut FunctionBuilder) -> Type {
    builder.layout_add(16, 8, &[(0, Type::class(Class::U64)), (8, Type::class(Class::F64))])
}

fn vector_and_word_add(builder: &mut FunctionBuilder) -> Type {
    builder.layout_add(32, 16, &[(0, Type::vector(Class::F32, 4)), (16, Type::class(Class::U64))])
}

/// A record aligned so far that no C call takes it by value.
fn wide_add(builder: &mut FunctionBuilder) -> Type {
    builder.layout_add(32, 32, &[(0, Type::class(Class::U64))])
}

fn classify(module: &Module, triple: &str) -> Result<CSignatureTable, NativeError> {
    CSignatureTable::classify_module(ModuleSignatures::describe(module)?, triple)
}

fn refusal(module: &Module, triple: &str) -> String {
    match classify(module, triple) {
        Ok(_) => panic!("the call is refused on {triple}"),
        Err(error) => error.to_string(),
    }
}

/// What C cannot declare, and what clang or LLVM does not lower, is an error and never another call, R-303.
#[test]
fn a_c_call_no_c_declaration_matches_is_refused() {
    let linux = "x86_64-unknown-linux-gnu";
    let word = Type::class(Class::U64);
    let refused = |argument: &dyn Fn(&mut FunctionBuilder) -> Type| refusal(&call_module(argument, None), linux);
    let wide = refused(&|builder| builder.layout_add(32, 32, &[(0, word), (8, word)]));
    assert!(wide.contains("aligned over 16 bytes"), "{wide}");
    let bytes_alone = refused(&|builder| builder.layout_add(16, 8, &[]));
    assert!(bytes_alone.contains("another size"), "{bytes_alone}");
    let overlapping = refused(&|builder| builder.layout_add(8, 8, &[(0, word), (0, word)]));
    assert!(overlapping.contains("another size") || overlapping.contains("elsewhere"), "{overlapping}");
    let union = |builder: &mut FunctionBuilder| {
        let field = Field { offset: 0, field_type: word, align: 0 };
        builder.layout_add_c(8, 8, true, &[field, field])
    };
    assert!(classify(&call_module(union, None), linux).is_ok(), "the same bytes as a union");

    let half = |_: &mut FunctionBuilder| Type::class(Class::F16);
    let missing = refusal(&call_module(half, None), "wasm64-unknown-unknown");
    assert!(missing.contains("no C type"), "{missing}");
    let variadic = refusal(&call_module(half, Some(1)), "aarch64-pc-windows-gnu");
    assert!(variadic.contains("variadic"), "{variadic}");
    for (fixed, triple) in [(None, "aarch64-pc-windows-gnu"), (Some(1), "aarch64-unknown-linux-gnu")] {
        assert!(classify(&call_module(half, fixed), triple).is_ok(), "{fixed:?} on {triple}");
    }
}

/// Equal signatures of one module are one row of clang's tables, whichever layouts of which functions state them, and
/// a module without C asks clang nothing.
#[test]
fn equal_signatures_share_one_classification() {
    let pair = |builder: &mut FunctionBuilder| {
        builder.layout_add(4, 4, &[(0, Type::class(Class::U32))]);
        builder.layout_add(16, 8, &[(0, Type::class(Class::U64)), (8, Type::class(Class::F64))])
    };
    let mut module = call_module(pair, None);
    let mut second = module.functions[0].clone();
    second.symbol = module.symbols.add(SymbolKind::Function, b"unit.second");
    module.functions.push(second);
    let instruction = module.functions[0].instructions.iter().position(|found| found.opcode.name() == "call_c");
    let instruction = instruction.expect("the call") as u32;
    let table = classify(&module, "x86_64-unknown-linux-gnu").expect("a classification");
    let [first, second] = [0, 1].map(|function| table.call(function, instruction).expect("a signature"));
    assert!(std::ptr::eq(first.prototype, second.prototype));
    assert_eq!(first.prototype.parameters.len(), 2, "an integer and a float register");
    assert!(table.wrapper(0).is_none() && table.call(0, 0).is_none());

    module.functions.clear();
    assert!(classify(&module, "no target").is_ok(), "clang is not asked");
}

/// Asserts that two views state one classification: the prototype, the result's passing and each parameter's.
fn assert_same_passing(shared: &CSignatureView<'_>, alone: &CSignatureView<'_>) {
    assert_eq!(shared.prototype, alone.prototype);
    let assert_same = |left: Passing, right: Passing| {
        assert_eq!(left.kind, right.kind);
        assert_eq!(shared.parts(left), alone.parts(right));
    };
    assert_same(shared.result, alone.result);
    assert_eq!(shared.parameters.len(), alone.parameters.len());
    for (left, right) in shared.parameters.iter().zip(alone.parameters) {
        assert_same(*left, *right);
    }
}

/// A build asks clang once: the modules share what they have in common, each keeps its own answers, those of its calls,
/// their results and its wrappers, and a module whose signature is refused is the only one with an error.
#[test]
fn a_builds_modules_share_one_classification() {
    let triple = "x86_64-unknown-linux-gnu";
    let word = |_: &mut FunctionBuilder| Type::class(Class::U32);
    let modules = [
        call_module(word, None),
        Module { name: "empty".to_owned(), symbols: Symbols::default(), functions: Vec::new(), entry: None },
        call_module(pair_add, None),
        exchange_module(vector_and_word_add),
        call_module(vector_and_word_add, None),
        exchange_module(pair_add),
        call_module(pair_add, None),
        call_module(word, Some(1)),
    ];
    let call_of = |module: &Module| {
        let mut instructions = module.functions.first()?.instructions.iter();
        instructions.position(|found| found.opcode.name().starts_with("call_c")).map(|index| index as u32)
    };
    let build_classify = |modules: &[Module]| {
        let described = modules.iter().map(|module| ModuleSignatures::describe(module).expect("described")).collect();
        CSignatureTable::classify_build(described, triple)
    };
    let tables: Vec<CSignatureTable> =
        build_classify(&modules).into_iter().map(|table| table.expect("a classification")).collect();
    assert_eq!(tables.len(), modules.len());
    let mut wrapper_count = 0;
    for (table, module) in tables.iter().zip(&modules) {
        let alone = classify(module, triple).expect("a classification");
        let Some(call) = call_of(module) else {
            assert!(table.is_without_calls());
            continue;
        };
        assert_same_passing(&table.call(0, call).expect("a call"), &alone.call(0, call).expect("a call"));
        assert_eq!(table.wrapper(0).is_some(), alone.wrapper(0).is_some());
        if let (Some(shared), Some(alone)) = (table.wrapper(0), alone.wrapper(0)) {
            assert_same_passing(&shared, &alone);
            wrapper_count += 1;
        }
    }
    assert_eq!(wrapper_count, 2);
    let prototype = |index: usize| {
        let call = call_of(&modules[index]).expect("a call");
        std::ptr::from_ref(tables[index].call(0, call).expect("a call").prototype)
    };
    assert_eq!(prototype(2), prototype(6), "one row for equal signatures of two modules");

    let results = build_classify(&[call_module(word, None), call_module(wide_add, None), call_module(pair_add, None)]);
    let refused: Vec<bool> = results.iter().map(Result::is_err).collect();
    assert_eq!(refused, [false, true, false]);
}

/// A module that the verifier or clang refuses takes no other module's signatures: the ones around it, which pass
/// different values to C, generate what each generates by itself.
#[test]
fn a_refused_module_leaves_the_others_their_signatures() {
    let generate = |modules: Vec<Module>| {
        let modules = modules.into_iter().map(Arc::new).collect();
        modules_generate(&ThreadExecutor::new(2), modules, &CodegenOptions::host())
    };
    let alone = |module: Module| {
        let object = generate(vec![module]).pop().expect("a result").expect("the module generates");
        object.bytes
    };
    let mut unterminated = exchange_module(pair_add);
    unterminated.functions[0].instructions.pop();
    unterminated.functions[0].blocks[0].instruction_count -= 1;
    let before = alone(exchange_module(pair_add));
    let after = alone(exchange_module(vector_and_word_add));
    assert_ne!(before, after);
    for (refused, is_invalid) in [(unterminated, true), (exchange_module(wide_add), false)] {
        let results = generate(vec![exchange_module(pair_add), refused, exchange_module(vector_and_word_add)]);
        let [first, middle, last] = results.try_into().expect("one result per module");
        assert!(first.expect("the first generates").bytes == before, "the module before the refused one");
        assert!(last.expect("the last generates").bytes == after, "the module after the refused one");
        let error = middle.expect_err("the module is refused");
        assert_eq!(matches!(error, CodegenError::Invalid(_)), is_invalid, "{error}");
    }
}
