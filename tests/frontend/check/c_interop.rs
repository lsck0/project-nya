//! What a binding declares of C: the marks `@c_layout`, R-058, `@c_union`, R-227, and `@opaque`, R-133, and the C
//! number types of `std/core`, R-304, distinct types over scalars, R-033. `tests/backend/triangle.rs` compares the
//! layouts with clang's, and `tests/shipped/` runs programs over SDL's binding.

use std::path::Path;

use harness::sim::{Platform, Seed};

use super::super::check::{LIBRARY_PATH, check_error_text, check_run, codes_and_lines, platform_with_std};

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
        ("let base: s32 = 1; let count := c_int.(base);", "N0011"),
        ("let count: c_int = 1; let long: c_long = count;", "N0009"),
        ("let count: c_int = 1; let long: c_long = 1; let sum := count + long;", "N0015"),
        ("let count: c_int = 3000000000;", "N0010"),
        ("let letter: c_char = 200;", "N0010"),
        ("let count: s32 = drawing.BUTTON_LEFT;", "N0009"),
    ] {
        assert_eq!(main_check(statement), found(code, 7), "{statement}");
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
