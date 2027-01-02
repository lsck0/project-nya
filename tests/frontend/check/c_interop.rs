//! What a binding declares of C: the marks `@c_layout`, R-058, `@c_union`, R-227, and `@opaque`, R-133, and the C
//! number types of `language/core`, R-304, distinct types over scalars, R-033. `tests/backend/triangle.rs` compares the
//! layouts with clang's, and `tests/shipped/` runs programs over SDL's binding.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};
use harness::target::TARGETS;

use super::super::check::{
    LIBRARY_PATH, SOURCE_PATH, algebraic_checks_clean, algebraic_one_error, check_error_text, check_run,
    check_run_with, checker_codes, codes_and_lines, diagnostic_positions, needle_line, platform_with_std,
    source_checks_clean, source_one_error_at,
};

const BINDING: &str = "\
scope drawing;

pub const BUTTON_LEFT: c_int = -1;
pub const SIZE_MAX: c_ulong = 18446744073709551615;

@c_layout
pub const Corner := struct {
    column: c_int = 0;
    row: u16 = 0;
};

@c_union
pub const Event := union {
    kind: u32;
    corner: Corner;
};

@opaque
pub const Canvas := struct {
    handle: u32 = 0;
};

pub const Painter := ?c_fn(fn(canvas: ?*mut Canvas, corner: Corner) -> c_int);

@c_layout
pub const Tool := struct {
    paint: Painter = .none;
    size: u32 = 0;
};

@c_import
pub const painter_find: fn(name: ?*u8) -> Painter;
@c_import
pub const tool_use: fn(tool: ?*Tool, paint: Painter);
@c_import
pub const corner_turn: fn(corner: Corner, event: Event) -> Corner;
@c_import(.{ variadic = true })
pub const line_print: fn(format: *u8) -> c_int;
@c_import
pub const event_next: fn(event: *mut Event) -> b8;
@c_import
pub const canvas_size: fn(canvas: ?*mut Canvas, count: c_long, letter: c_char) -> c_ulong;
";

fn platform_with_binding(binding: &str) -> Platform {
    let platform = platform_with_std(Seed(0));
    let path = Path::new(LIBRARY_PATH).join("bindings/drawing.ni");
    platform.files.write(&path, binding.as_bytes()).expect("the simulated file system writes");
    platform
}

/// The program whose `main` holds `statements`, over `BINDING`: its codes and lines, the statements from line 7.
fn main_check(statements: &str) -> Vec<(String, u64)> {
    let source = format!(
        "scope main;\n\nconst drawing := scope \"drawing\";\nconst meta := scope \"std/meta\";\n\nconst main := fn() {{\n\
         {statements}\n}};\n"
    );
    program_check(&platform_with_binding(BINDING), &source)
}

/// The codes and lines of `declarations` alone, from line 3.
fn declarations_check(declarations: &str) -> Vec<(String, u64)> {
    let source = format!("scope main;\n\n{declarations}\nconst main := fn() {{ }};\n");
    program_check(&platform_with_std(Seed(0)), &source)
}

/// The codes and lines of `source`. A program without them checks whole: nothing of it waits for a later phase.
fn program_check(platform: &Platform, source: &str) -> Vec<(String, u64)> {
    let (_, exit_code, diagnostics) = check_run(platform, source.as_bytes());
    let found = codes_and_lines(&diagnostics);
    assert_eq!(exit_code == 0, found.is_empty(), "exit code {exit_code} for {source}");
    found
}

fn found(code: &str, line: u64) -> Vec<(String, u64)> {
    vec![(code.to_owned(), line)]
}

#[test]
fn a_program_uses_the_types_of_a_binding() {
    let statements = "\
let mut event := meta.zero(drawing.Event);
if drawing.event_next(&mut event) {
    let corner := meta.c_union_read(drawing.Corner, event);
    let kind: u32 = meta.c_union_read(u32, event);
    let mut column: c_int = corner.column + 2;
    column *= 3;
    let is_left: b8 = column < 10;
    let base: s32 = s32.(column);
    let count: c_ulong = drawing.canvas_size(.none, 5000000000, 65);
    let built := drawing.Corner.{ column = -1 };
    let is_most: b8 = count == drawing.SIZE_MAX and column == drawing.BUTTON_LEFT;
}";
    assert_eq!(main_check(statements), Vec::new());
}

#[test]
fn a_c_number_type_is_neither_its_base_nor_another_one() {
    for (statement, code) in [
        ("let count: c_int = 1; let base: s32 = count;", "N0009"),
        ("let base: s32 = 1; let count: c_int = base;", "N0009"),
        ("let base: u32 = 1; let count := c_int.(base);", "N0011"),
        ("let count: c_int = 1; let long: c_long = count;", "N0009"),
        ("let count: c_int = 1; let long: c_long = 1; let sum := count + long;", "N0015"),
        ("let count: c_int = 3000000000;", "N0010"),
        ("let letter: c_char = 200;", "N0010"),
        ("let count: s32 = drawing.BUTTON_LEFT;", "N0009"),
    ] {
        assert_eq!(main_check(statement), found(code, 7), "{statement}");
    }
}

/// Each of C's number types besides the first four, a literal it takes, one it does not, and its base.
const NUMBERS: &[(&str, &str, &str, &str)] = &[
    ("c_schar", "-128", "128", "s8"),
    ("c_uchar", "255", "-1", "u8"),
    ("c_short", "-32768", "32768", "s16"),
    ("c_ushort", "65535", "-1", "u16"),
    ("c_uint", "4294967295", "-1", "u32"),
    ("c_longlong", "-9223372036854775808", "9223372036854775808", "s64"),
    ("c_ulonglong", "18446744073709551615", "-1", "u64"),
    ("c_float", "0.5", "true", "f32"),
    ("c_double", "0.5", "true", "f64"),
];

#[test]
fn every_c_number_type_takes_literals_and_converts_by_name_alone() {
    for (name, literal, refused, base) in NUMBERS {
        let statements = format!(
            "let held: {name} = {literal}; let base: {base} = {base}.(held); let back := {name}.(base);\n\
             let sum: {name} = held + back * 2; let is_less: b8 = sum < held;"
        );
        assert_eq!(main_check(&statements), Vec::new(), "{name}");
        let code = if base.starts_with('f') { "N0009" } else { "N0010" };
        assert_eq!(main_check(&format!("let held: {name} = {refused};")), found(code, 7), "{name}");
        for refused in [
            format!("let held: {name} = 1; let base: {base} = held;"),
            format!("let base: {base} = 1; let held: {name} = base;"),
        ] {
            assert_eq!(main_check(&refused), found("N0009", 7), "{refused}");
        }
        let import = format!("@c_import const turn: fn(value: {name}, behind: ?*{name}) -> {name};");
        assert_eq!(declarations_check(&import), Vec::new(), "{name}");
    }
}

/// `nya check -target` reads C's number types as each target it checks for has them: `long` has 32 bits on Windows and
/// where a pointer has, and 64 elsewhere, and `char` is unsigned on Arm and RISC-V but for Windows.
#[test]
fn r304_a_c_number_type_is_the_targets() {
    let checked = TARGETS.iter().filter(|target| target.checked_from.is_none());
    let checked: Vec<&str> = checked.map(|target| target.name).collect();
    assert!(checked.contains(&"x86_64-windows"), "{checked:?}");
    assert!(checked.contains(&"aarch64-linux"), "{checked:?}");
    assert!(checked.contains(&"riscv32-none"), "{checked:?}");
    for pair in checked {
        let is_windows = pair.ends_with("windows");
        let is_long_narrow = is_windows || pair.starts_with("riscv32");
        let is_char_signed = is_windows || pair.starts_with("x86_64") || pair.starts_with("wasm64");
        for (declaration, is_held) in [
            ("const HELD: c_long = 3000000000;", !is_long_narrow),
            ("const HELD: c_ulong = 5000000000;", !is_long_narrow),
            ("const HELD: c_char = 200;", !is_char_signed),
            ("const HELD: c_char = -1;", is_char_signed),
        ] {
            let source = format!("scope main;\n{declaration}\nconst main := fn() {{ }};\n");
            let platform = platform_with_std(Seed(0));
            let (_, code, diagnostics) = check_run_with(&platform, source.as_bytes(), &["-target", pair]);
            let expected = if is_held { Vec::new() } else { found("N0010", 2) };
            assert_eq!(codes_and_lines(&diagnostics), expected, "{pair}: {declaration}");
            assert_eq!(code == 0, is_held, "{pair}: {declaration}");
        }
    }
}

/// C's `long double` goes to C and comes back, lies in a struct and an array, and is no number to nya.
#[test]
fn r304_a_c_longdouble_crosses_and_is_no_number() {
    let binding = "\
scope drawing;

@c_layout
pub const Wide := struct {
    tag: c_char = 0;
    value: c_longdouble;
    others: c_longdouble[2];
};
@c_import
pub const wide_turn: fn(value: c_longdouble, wide: Wide) -> c_longdouble;
@c_import(.{ variadic = true })
pub const line_print: fn(format: *u8) -> c_int;
";
    let check = |statements: &str| {
        let source = format!(
            "scope main;\n\nconst drawing := scope \"drawing\";\nconst meta := scope \"std/meta\";\n\nconst main := \
             fn() {{\n{statements}\n}};\n"
        );
        program_check(&platform_with_binding(binding), &source)
    };
    let used = "\
let zero := meta.zero(c_longdouble); let wide := meta.zero(drawing.Wide);
let turned: c_longdouble = drawing.wide_turn(zero, wide);
let held := drawing.Wide.{ value = turned, others = wide.others };
drawing.line_print(\"%Lf\", held.value);";
    assert_eq!(check(used), Vec::new());
    for (statement, code) in [
        ("let value: c_longdouble = 1.5;", "N0009"),
        ("let zero := meta.zero(c_longdouble); let sum := zero + zero;", "N0015"),
        ("let value := c_longdouble.(1.5);", "N0009"),
        ("let zero := meta.zero(c_longdouble); let number := f64.(zero);", "N0011"),
        ("let zero := meta.zero(c_longdouble); let held := zero.bytes;", "N0020"),
        ("let made := c_longdouble.{};", "N0020"),
    ] {
        assert_eq!(check(statement), found(code, 7), "{statement}");
    }
}

/// The error of an operator over a `c_longdouble` says once that C has to convert it.
#[test]
fn an_operator_on_a_c_longdouble_says_that_c_converts_it() {
    for operation in ["zero + zero", "zero * 2.0", "-zero", "zero == zero", "zero < zero"] {
        let source = format!(
            "scope main;\n\nconst meta := scope \"std/meta\";\n\nconst main := fn() {{\n    let zero := \
             meta.zero(c_longdouble);\n    let result := {operation};\n}};\n"
        );
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(codes_and_lines(&diagnostics), found("N0015", 7), "{operation}");
        let told = format!("{diagnostics:?}").matches("a C function has to convert it").count();
        assert_eq!(told, 1, "{operation}: {diagnostics:?}");
    }
}

#[test]
fn a_c_union_is_read_by_a_members_type_alone() {
    for (statement, code) in [
        ("let event := meta.zero(drawing.Event); let kind := event.kind;", "N0020"),
        ("let event := meta.zero(drawing.Event); let kind := meta.c_union_read(u64, event);", "N0009"),
        ("let kind := meta.c_union_read(u32, drawing.Corner.{});", "N0009"),
        ("let event: drawing.Event = .{ kind = 1 };", "N0009"),
        ("let event := meta.zero(drawing.Event); let bytes := meta.bytes(&event);", "N0009"),
    ] {
        assert_eq!(main_check(statement), found(code, 7), "{statement}");
    }
}

#[test]
fn r133_an_opaque_struct_hides_its_fields_outside_its_scope() {
    for (statement, code) in [
        ("let canvas := drawing.Canvas.{ handle = 1 };", "N0020"),
        ("let canvas := meta.zero(drawing.Canvas); let handle := canvas.handle;", "N0020"),
        ("let canvas := meta.zero(drawing.Canvas); let handle := (&canvas).handle;", "N0020"),
    ] {
        assert_eq!(main_check(statement), found(code, 7), "{statement}");
    }
    assert_eq!(main_check("let canvas := meta.zero(drawing.Canvas); let copy := canvas;"), Vec::new(), "it is held");
    let own = "@opaque\nconst Canvas := struct { handle: u32 = 0; };\n\
               const handle_of := fn(canvas: Canvas) -> u32 { return canvas.handle + Canvas.{}.handle; };";
    assert_eq!(declarations_check(own), Vec::new(), "its own scope sees them");
}

#[test]
fn a_mark_of_a_type_stands_on_what_it_marks() {
    for (declarations, line) in [
        ("@c_layout\nconst Empty := struct {};", 3),
        ("@c_layout\nconst Bits := struct { held: b1 = false; };", 3),
        ("@c_layout\nconst Holder := struct { nothing: void = .{}; count: u32 = 0; };", 4),
        ("@c_layout\nconst Tagged := union { kind: u32; };", 3),
        ("@opaque\nconst Tagged := union { kind: u32; };", 3),
        ("@c_layout\nconst count := fn() -> u32 { return 1; };", 3),
        ("@c_layout(1)\nconst Corner := struct { row: u32 = 0; };", 3),
        ("@c_union\nconst Overlaid := union { kind: u32; };", 3),
        ("@c_union\nconst Corner := struct { row: u32 = 0; };", 3),
    ] {
        assert_eq!(declarations_check(declarations), found("N0013", line), "{declarations}");
    }
}

/// A constant that C defines, which `nya bind` writes of an `extern const`, waits for P8, R-057, whatever library its
/// import names.
#[test]
fn a_constant_that_c_defines_waits_for_its_phase() {
    for mark in ["@c_import", "@c_import(.{ library = \"gone\" })"] {
        let source = format!("scope main;\n\n{mark} const answer: s32;\n\nconst main := fn() {{ }};\n");
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let said = "a constant that C defines is not supported yet: P8, `@c_import` declares a function until then";
        assert!(diagnostics.iter().any(|diagnostic| diagnostic["message"] == said), "{mark}: {diagnostics:?}");
    }
}

#[test]
fn r201_a_c_function_pointer_is_held_and_called_and_no_nya_function() {
    let statements = "\
let tool := drawing.Tool.{ size = 3 };
drawing.tool_use(&tool, .none);
drawing.tool_use(.none, drawing.painter_find(\"brush\"));
if let .some(paint) := drawing.painter_find(\"pen\") {
    let painted: c_int = paint(.none, .{ column = 4 });
}
let none := meta.zero(?c_fn(fn(value: c_int) -> c_int));
let size: u64 = meta.size_of(drawing.Tool);";
    assert_eq!(main_check(statements), Vec::new());
    for (statement, code) in [
        ("if let .some(paint) := drawing.painter_find(\"pen\") { let one := paint(.none); }", "N0012"),
        ("if let .some(paint) := drawing.painter_find(\"pen\") { let one := paint(.none, 5); }", "N0009"),
        ("let painter := meta.zero(c_fn(fn()));", "N0009"),
        ("let painter: c_fn(u32) = 1;", "N0017"),
        ("if let .some(say) := meta.zero(?c_fn(fn(text: String))) { say(\"hello\"); }", "N0013"),
        ("if let .some(say) := meta.zero(?c_fn(fn() -> String)) { say(); }", "N0013"),
    ] {
        assert_eq!(main_check(statement), found(code, 7), "{statement}");
    }
}

/// R-044: the C number types are `pub distinct`, so any module makes one of a run time value of its base; another
/// module's `distinct` stays the module's own.
#[test]
fn r044_a_run_time_value_becomes_a_c_number_in_any_module() {
    let statements = "\
let width: s32 = 640; let size: u64 = 9; let step: s64 = -1; let letter: s8 = 65;
let columns: c_int = c_int.(width * 2);
let length: c_ulong = drawing.canvas_size(.none, c_long.(step), c_char.(letter)) + c_ulong.(size);";
    assert_eq!(main_check(statements), Vec::new());
    let binding = "scope drawing;\n\npub const Handle := distinct u32;\npub const Open := pub distinct u32;\n";
    for (name, expected) in [("Handle", found("N0011", 7)), ("Open", Vec::new())] {
        let source = format!(
            "scope main;\n\nconst drawing := scope \"drawing\";\n\nconst main := fn() {{\n    let number: u32 = 3;\n    \
             let held := drawing.{name}.(number);\n}};\n"
        );
        assert_eq!(program_check(&platform_with_binding(binding), &source), expected, "{name}");
    }
}

/// What `nya check` says of the program whose `main` holds `statements` over the binding, which waits for a later phase.
fn phase_awaited(binding: &str, statements: &str) -> String {
    let source = format!(
        "scope main;\n\nconst drawing := scope \"drawing\";\nconst meta := scope \"std/meta\";\n\nconst main := fn() {{\n\
         {statements}\n}};\n"
    );
    let (code, errors) = check_error_text(&platform_with_binding(binding), source.as_bytes());
    assert_eq!(code, 2, "{statements}: {errors}");
    errors
}

/// R-329: C may leave in a union an integer that a closed enum does not name, or many bytes that are no `b8`, and what
/// checks them on the way out is P3's.
#[test]
fn a_value_of_a_c_union_that_c_may_leave_invalid_waits() {
    let binding = "scope drawing;\n\npub const Side := enum u8 { left; right; };\npub const Level := enum open u8 { low; };\n\
                   @c_layout pub const Held := struct { count: u16; side: Side; };\n\
                   @c_layout pub const Flags := struct { flags: b8[4]; };\n\
                   @c_layout pub const Kept := struct { level: Level; flag: b8; };\n\
                   @c_union pub const Event := union { side: Side; held: Held; flags: Flags; kept: Kept; level: Level; \
                   flag: b8; };\n\
                   @c_import pub const event_find: fn() -> Event;\n@c_import pub const flags_find: fn() -> Flags;\n\
                   @c_import pub const flags_use: fn(flags: Flags);\n";
    for read in ["drawing.Side", "drawing.Held", "drawing.Flags"] {
        let statement = format!("let read := meta.c_union_read({read}, drawing.event_find());");
        assert_eq!(phase_awaited(binding, &statement), "nya check: not supported yet: P3\n", "{read}");
    }
    assert_eq!(phase_awaited(binding, "let flags := drawing.flags_find();"), "nya check: not supported yet: P3\n");
    let read = "\
let event := drawing.event_find();
let kept := meta.c_union_read(drawing.Kept, event);
let level := meta.c_union_read(drawing.Level, event);
let flag: b8 = meta.c_union_read(b8, event) or kept.flag;
drawing.flags_use(.{ flags = .{ flag, true, false, flag } });";
    let source = format!(
        "scope main;\n\nconst drawing := scope \"drawing\";\nconst meta := scope \"std/meta\";\n\nconst main := fn() {{\n\
         {read}\n}};\n"
    );
    assert_eq!(program_check(&platform_with_binding(binding), &source), Vec::new());
}

/// What a later phase brings to a binding is named with it, and never called something the program did wrong.
#[test]
fn a_range_over_a_c_number_walks_and_a_bit_field_waits_for_its_phase() {
    let source = "scope main;\n\nconst drawing := scope \"drawing\";\n\nconst main := fn() {\n\
                  let count: c_ulong = drawing.canvas_size(.none, 1, 65);\nfor index in 0..count { }\n};\n";
    assert_eq!(program_check(&platform_with_binding(BINDING), source), Vec::new());
    let bits = "scope drawing;\n\n@c_layout pub const Packed := struct { low: bits(3) = 0; high: bits(5) = 0; };\n";
    let held = "let packed := meta.zero(drawing.Packed);";
    assert_eq!(phase_awaited(bits, held), "nya check: not supported yet: P8\n");
}

/// C has no empty union and no member without a size, as it has no such struct, R-058.
#[test]
fn a_c_union_has_members_of_whole_bytes() {
    for members in ["", "nothing: void; count: u32;", "bit: b1; count: u32;"] {
        let binding = format!("scope drawing;\n\n@c_union\npub const Empty := union {{ {members} }};\n");
        let source = "scope main;\n\nconst drawing := scope \"drawing\";\n\nconst use := fn(empty: *drawing.Empty) { };\n\
                      const main := fn() { };\n";
        let (_, exit_code, diagnostics) = check_run(&platform_with_binding(&binding), source.as_bytes());
        let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        assert_eq!((exit_code, codes.as_slice()), (1, &["N0013".to_owned()][..]), "{members}");
    }
}

/// R-303: a value crosses by value where C has its type, and any type stands behind a pointer.
#[test]
fn r303_a_type_c_does_not_have_crosses_behind_a_pointer_alone() {
    let struct_of_c = "@c_layout\nconst Pair := struct { left: u32; right: f32x4; };\n";
    for crossing in [
        "value: Pair",
        "value: u128",
        "value: f32x4",
        "value: *String",
        "value: ?*mut Plain",
        "value: Pair) -> (Pair",
        "value: c_fn(fn(value: Pair))",
    ] {
        let crossing = crossing.replace(") -> (Pair", ") -> Pair");
        let closing = if crossing.contains("-> ") { "" } else { ")" };
        let source = format!(
            "{struct_of_c}const Plain := struct {{ left: u32; }};\n@c_import const take: fn({crossing}{closing};\n\
             const use := fn(plain: Plain) -> u32 {{ return plain.left; }};"
        );
        assert_eq!(declarations_check(&source), Vec::new(), "{crossing}");
    }
    for refused in ["String", "Plain", "(u32, u32)", "?u32", "fn(value: u32)", "b1", "Slice(*u8)", "u32[2]", "f32x4x4"]
    {
        let source = format!(
            "{struct_of_c}const Plain := struct {{ left: u32; }};\n@c_import const take: fn(value: {refused});"
        );
        assert_eq!(declarations_check(&source), found("N0013", 6), "{refused} given");
        let source =
            format!("{struct_of_c}const Plain := struct {{ left: u32; }};\n@c_import const take: fn() -> {refused};");
        assert_eq!(declarations_check(&source), found("N0013", 6), "{refused} returned");
    }
    let held = "@c_layout\nconst Holder := struct { text: String; };\n@c_import const take: fn(value: Holder);";
    assert_eq!(declarations_check(held), found("N0013", 5), "what a struct holds crosses with it");
}

/// R-037: an enum crosses as its integer. C may give a closed one an integer it does not name, whose check, R-329,
/// is P3's.
#[test]
fn an_enum_crosses_to_c_and_an_open_one_back() {
    let types = "const Side := enum u8 { left; right; };\nconst Level := enum open u32 { low; };\n\
                 @c_layout const Held := struct { side: Side = .left; };\n\
                 @c_layout const Kept := struct { level: Level = .low; levels: Level[3] = .{ .low, .low, .low }; };\n";
    let crossing = "@c_import const take: fn(side: Side, held: Held, find: ?c_fn(fn() -> Side)) -> Level;\n\
                    @c_import const give: fn() -> Kept;\n@c_import(.{ variadic = true }) const print: fn(count: u32);\n\
                    const use := fn() { print(2, Side.left, take(.right, .{}, meta.zero(?c_fn(fn() -> Side)))); };";
    let source = format!("const meta := scope \"std/meta\";\n{types}{crossing}");
    assert_eq!(declarations_check(&source), Vec::new());
    for returned in [
        "@c_import const give: fn() -> Side;",
        "@c_import const give: fn() -> Held;",
        "const use := fn(give: c_fn(fn() -> Side)) { give(); };",
    ] {
        let source = format!("scope main;\n\n{types}{returned}\nconst main := fn() {{ }};\n");
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P3\n"), "{returned}");
    }
}

#[test]
fn r057_a_variadic_c_function_takes_what_c_can_pass_behind_its_own_parameters() {
    let statements = "\
let wide: f32 = 1.5;
let small: u8 = 4;
let letter: c_char = 65;
let corner := drawing.Corner.{};
let printed: c_int = drawing.line_print(\"none\");
drawing.line_print(\"%f %d %c %d %p\", wide, small, letter, true, &corner);
drawing.line_print(\"%d %f\", 3, 2.5);";
    assert_eq!(main_check(statements), Vec::new());
    for (statement, code) in [
        ("drawing.line_print();", "N0012"),
        ("drawing.line_print(4);", "N0009"),
        ("let text: String = \"\"; drawing.line_print(\"%s\", text);", "N0009"),
        ("drawing.line_print(\"%s\", \"text\");", "N0009"),
        ("let print := drawing.line_print;", "N0017"),
    ] {
        assert_eq!(main_check(statement), found(code, 7), "{statement}");
    }
    let own = "@c_import(.{ variadic = 1 }) const line_print: fn(format: *u8);";
    assert_eq!(declarations_check(own), found("N0013", 3), "it is a truth value");
}

/// A binding names C's typedefs: a constant whose value is written as a type is that type, no type of its own.
#[test]
fn a_constant_names_the_type_its_value_is_written_as() {
    let named = "\
const Count := c_int;
const Row := u64[4];
const RowFind := ?*mut Row;
const Compare := ?c_fn(fn(left: Count, right: Count) -> Count);
@c_layout
const Sorter := struct { compare: Compare = .none; row: RowFind = .none; };
const sum := fn(row: Row, count: c_int) -> u64 {
    let same: Count = count;
    let sorter := Sorter.{};
    if let .some(compare) := sorter.compare {
        let order: c_int = compare(same, count);
    }
    return row[1];
};";
    assert_eq!(declarations_check(named), Vec::new());
    for (declarations, code) in [
        ("const Chain := *Chain;", "N0041"),
        ("const Left := *Right; const Right := *Left;", "N0041"),
        ("const Row := *Missing;", "N0008"),
        ("const COUNT: c_int = 3000000000;", "N0010"),
        ("const COUNT: c_int = 1.5;", "N0010"),
        ("const Count := c_int; const twice := fn() -> u32 { return Count; };", "N0017"),
    ] {
        assert_eq!(declarations_check(declarations), found(code, 3), "{declarations}");
    }
}

#[test]
fn r057_scalar_c_import_calls_check() {
    let platform = platform_with_std(Seed(0));
    let call = b"scope main;\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\nconst main := fn() {\n    let written := write(1, \"hi\\n\", 3);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, call);
    assert_eq!((code, diagnostics.len()), (0, 0), "a scalar C call checks: {diagnostics:?}");
    let wrong = b"scope main;\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\nconst work := fn(text: String) {\n    let written := write(text, \"hi\", 2);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, wrong);
    assert_eq!((code, diagnostics.len()), (1, 1), "a String for an s32 is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(6), "the error is at the argument");
}

/// Codegen names functions of its own under `__nya_`, so no `@c_import` calls one, by its mark or by its name, R-057.
#[test]
fn a_c_import_of_a_symbol_the_compiler_keeps_is_refused_at_its_mark() {
    for (import, place) in [
        ("@c_import(.{ symbol = \"__nya_yield\" }) const kept: fn();", (3, 23)),
        ("@c_import const __nya_kept: fn();", (3, 1)),
    ] {
        let source = format!("scope main;\n\n{import}\n\nconst main := fn() {{ }};\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{import}: {diagnostics:?}");
        assert_eq!(checker_codes(&diagnostics), [frontend::diagnostic::Code::MarkInvalid.to_string()], "{import}");
        assert_eq!(diagnostic_positions(&diagnostics), [place], "{import}");
    }
    let source = b"scope main;\n\n@c_import const _nya_free: fn();\n\nconst main := fn() { };\n";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

/// `nya build -target <target> -format json` of `source` on `platform`: the exit code and the diagnostic events.
fn build_run(platform: &Platform, source: &str, target: &str) -> (u8, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let arguments = ["build", SOURCE_PATH, "-target", target, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let diagnostics = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic")
        .collect();
    (code, diagnostics)
}

/// clang 23.1.7 defines `_Float16` on every target of R-012 but `wasm64`, where it reports "_Float16 is not supported
/// on this target", so there `f16` across C is an error, R-199.
#[test]
fn r303_f16_across_c_is_an_error_where_clang_has_no_float16() {
    let source = "scope main;

@c_import const half_ratio: fn(value: f32) -> f16;

const main := fn() {
    let ratio := half_ratio(1.5);
};
";
    let (code, diagnostics) = build_run(&platform_with_std(Seed(0)), source, "wasm64-web");
    assert_eq!((code, diagnostics.len()), (1, 1), "f16 crosses C only where clang defines _Float16: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "{diagnostics:?}");
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(needle_line(source, "@c_import const half_ratio")),
        "the error is at the C signature: {diagnostics:?}"
    );
    let message = diagnostics[0]["message"].as_str().expect("a diagnostic carries its message");
    assert!(message.contains("f16"), "the error names f16: {message}");
}

#[test]
fn r303_struct_aligned_over_16_bytes_passed_by_value_is_an_error() {
    let declarations = "scope main;

@c_layout
@align(16)
const Even := struct {
    value: u64;
};

@c_layout
@align(32)
const Wide := struct {
    value: u64;
};
";
    let even = format!("{declarations}\n@c_import const take_even: fn(value: Even) -> s32;\n");
    source_checks_clean(&even, "a struct aligned to 16 bytes passes by value");
    let wide_pointer = format!("{declarations}\n@c_import const take_wide: fn(value: *Wide) -> s32;\n");
    source_checks_clean(&wide_pointer, "a struct aligned over 16 bytes passes by pointer");
    let parameter = format!("{declarations}\n@c_import const take_wide: fn(value: Wide) -> s32;\n");
    source_one_error_at(&parameter, "const take_wide", "a parameter aligned over 16 bytes by value");
    let result = format!("{declarations}\n@c_import const make_wide: fn() -> Wide;\n");
    source_one_error_at(&result, "const make_wide", "a result aligned over 16 bytes by value");
}

#[test]
fn r037_c_layout_enum_states_its_type() {
    let unstated = "scope main;

@c_layout
const Mode := enum {
    off;
    on;
};
";
    algebraic_one_error(unstated, Some("enum {"), &[], "a @c_layout enum without a backing type");
    let stated = "scope main;

@c_layout
const Mode := enum u32 {
    off;
    on;
};
";
    algebraic_checks_clean(stated, "a @c_layout enum stating u32");
}

#[test]
fn c_import_symbol_is_one_a_c_library_can_define() {
    let platform = platform_with_std(Seed(0));
    let refused = [
        "@c_import(.{ symbol = \"\" }) const f: fn();",
        "@c_import(.{ symbol = \"ab\\0c\" }) const f: fn();",
        "@c_import(.{ symbol = \"\\u{1}\" }) const f: fn();",
        "@c_import(.{ symbol = \"llvm.trap\" }) const f: fn();",
        "@c_import(.{ symbol = \"gone)\" }) const f: fn();",
        "@c_import(.{ symbol = \"gone(\" }) const f: fn();",
        "@c_import(.{ symbol = \".LC0\" }) const f: fn() -> s32;",
        "@c_import(.{ symbol = \".L\" }) const f: fn() -> s32;",
        "@c_import(.{ symbol = \".text\" }) const f: fn() -> s32;",
        "@c_import(.{ symbol = \"main\" }) const f: fn() -> s32;",
        "@c_import const main: fn() -> s32;",
        "@c_import(.{ symbol = \"main.f() -> language.core.void\" }) const g: fn();",
    ];
    for declaration in refused {
        let (_, code, diagnostics) = check_run(&platform, format!("scope main;\n\n{declaration}\n").as_bytes());
        assert_eq!(code, 1, "{declaration}: {diagnostics:?}");
        assert_eq!(codes_and_lines(&diagnostics), [("N0013".to_owned(), 3)], "{declaration}");
    }
    for symbol in ["main_loop", "_main", "llvm", "llvm_trap", "f.part", "write@GLIBC_2.2.5"] {
        let source = format!("scope main;\n\n@c_import(.{{ symbol = \"{symbol}\" }}) const f: fn();\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "`{symbol}`: {diagnostics:?}");
    }
}
