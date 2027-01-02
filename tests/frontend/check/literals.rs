//! Literals of declared types: the values a list fills, and what one says that nothing gives a type or names no field.

use std::path::Path;

use harness::sim::Seed;

use super::super::check::{
    SOURCE_PATH, check_error_text, check_run, check_source, codes_and_lines, needle_line, platform_with_std,
    primary_site, source_checks_clean, source_one_error_at, with_main,
};
use super::indexing::assert_refused;

const TYPES: &str = "scope main;\n\nconst Point := struct {\n    x: u32;\n    y: u32;\n};\n\n\
    const Shade := union {\n    dark;\n    light: u32;\n};\n\n";

/// The one diagnostic of `TYPES` and a function holding `statement`, on its line.
fn statement_error(statement: &str) -> serde_json::Value {
    let source = format!("{TYPES}const f := fn(first: u32) {{\n    {statement}\n}};\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code, 1, "{statement}: {diagnostics:?}");
    let found = codes_and_lines(&diagnostics);
    assert_eq!(found.iter().map(|(_, line)| *line).collect::<Vec<_>>(), [14], "{statement}: {diagnostics:?}");
    diagnostics[0].clone()
}

#[test]
fn a_list_fills_an_array_with_as_many_values_of_its_element() {
    let source = format!(
        "{TYPES}const f := fn(first: u32) {{\n    let bare: u32[2] = .{{ first, first }};\n    \
         let grid: u32[2][2] = .{{ .{{ 1, 2 }}, .{{ 3, first }} }};\n    \
         let points: Point[1] = .{{ .{{ x = first, y = 2 }} }};\n    let typed := f32[2].{{ 1.0, -0.5 }};\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "R-118, R-280: {diagnostics:?}");
    for (statement, what) in [
        ("let wrong: u32[3] = .{ 1, 2 };", "`Array(u32, 3)` holds 3 values, given 2"),
        ("let wrong: u32[1] = .{ 1, 2 };", "`Array(u32, 1)` holds 1 values, given 2"),
        ("let wrong: u8[2] = .{ 1, 300 };", "out of the range of `u8`"),
        ("let wrong: u32[2] = .{ 1, true };", "expected `u32`, found `b8`"),
    ] {
        let message = statement_error(statement)["message"].as_str().unwrap_or_default().to_owned();
        assert!(message.contains(what), "{statement}: {message}");
    }
}

#[test]
fn a_literal_nothing_gives_a_type_offers_the_type_that_fits_it() {
    for (statement, edit) in [
        ("let value := .{ x = 1, y = first };", Some("Point")),
        ("let value := .dark;", Some("Shade")),
        ("let value := .light(3);", Some("Shade")),
        ("let value := .{ 1, first };", Some("(1, first)")),
        ("let value := .{ z = 1 };", None),
        ("let value := .missing;", None),
        ("let value := .{};", None),
    ] {
        let error = statement_error(statement);
        let edits: Vec<&str> =
            error["edits"].as_array().into_iter().flatten().filter_map(|edit| edit["text"].as_str()).collect();
        assert_eq!(edits, edit.into_iter().collect::<Vec<_>>(), "{statement}: {error}");
    }
}

#[test]
fn a_struct_takes_no_positional_value() {
    let error = statement_error("let wrong: Point = .{ 1, 2 };");
    assert!(error["message"].as_str().unwrap_or_default().contains("names its fields"), "R-118: {error}");
}

/// `..` alone is a pattern's rest, R-212, wherever it stands among a value's items; in a list it is the full range.
#[test]
fn a_value_literal_takes_no_rest_of_a_pattern() {
    for statement in [
        "let wrong: Point = .{ x = 3, .. };",
        "let wrong := Point.{ .., x = 3 };",
        "let wrong: Point = .{ .. };",
        "let wrong: u32[2] = .{ x = 3, .. };",
        "let wrong: f32x2 = .{ 1, .. };",
    ] {
        let error = statement_error(statement);
        let message = error["message"].as_str().unwrap_or_default();
        assert!(message.starts_with("`..` stands for the fields a pattern leaves out"), "{statement}: {error}");
    }
}

/// A storage's literal gives every element, no more and no fewer, R-280.
#[test]
fn a_storage_literal_of_another_count_is_one_error() {
    for items in ["1, 2", "1, 2, 3, 4, 5"] {
        let storage = format!("meta.storage_literal(meta.storage(s32, 4), .{{ {items} }})");
        let statement = format!("    let values: s32[4] = meta.storage_literal(s32[4], .{{ items = {storage} }});");
        assert_refused("", &[("N0012", &statement)]);
    }
}

/// A variant written through its type is a value, R-118, which P3 builds: until then, in a body, it reports the phase
/// and is never an error of the program, nor is a path that goes on after it. A name that is no variant and nothing
/// attached stays one.
#[test]
fn a_variant_through_its_type_waits_for_its_phase() {
    const ATTACHED: &str = "const Shade.depth := fn(shade: Shade) -> u32 {\n    return 1;\n};\n\n";
    for statement in [
        "let shade := Shade.dark;",
        "let shade := Shade.light(3);",
        "let shade := Shade.light(first);",
        "let make: fn(payload: u32) -> Shade = Shade.light;",
        "let depth := Shade.dark.depth();",
    ] {
        let source = format!("{TYPES}{ATTACHED}const f := fn(first: u32) {{\n    {statement}\n}};\n");
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P3\n"), "{statement}");
    }
    for statement in ["let shade := T.dark;", "let shade := T.light(3);", "let make: fn(payload: u32) -> T = T.light;"]
    {
        let source = format!(
            "{TYPES}const g := fn(value: $T) {{\n    {statement}\n}};\nconst f := fn(shade: Shade) {{\n    \
             g(shade);\n}};\n"
        );
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P3\n"), "{statement}");
    }
    for (statement, message) in [
        ("let depth := Shade.pale.depth();", "no scope or value named `pale`"),
        ("let shade := Shade.pale;", "no value named `pale`"),
        ("let shade := Shade.pale(3);", "nothing named `pale` is attached to `Shade`"),
        ("let shade := Point.x;", "no value named `x`"),
    ] {
        let error = statement_error(statement);
        assert_eq!((&error["code"], &error["message"]), (&"N0008".into(), &message.into()), "{statement}: {error}");
    }
}

/// A literal builds its fields and binds none, R-212: `field as name` is one error in every place a literal has.
#[test]
fn r212_a_rename_in_a_value_literal_is_one_error() {
    let types = "scope main;\nconst S := struct { a: s64; b: s64; };\nconst take := fn(s: S) { };\n\
        const Shade := union { v: S; };\n";
    for value in [
        "let q := S.{ a = 1, i as c };",
        "let q := S.{ a = 1, b as c };",
        "let q: S = .{ a as c, b = 1 };",
        "take(.{ a as c, b = 1 });",
        "take(S.{ a as c, b = 1 });",
        "take({ let q: S = .{ a as c, b = 1 }; q });",
        "let q: Shade = .v(.{ a as c, b = 1 });",
        "let q := Shade.v(.{ a as c, b = 1 });",
        "let q: s64[2] = .{ i as k, 1 };",
        "let q: s64[2] = .{ 1, i as k };",
        "if .{ a as c } { }",
        "const q := S.{ a = 1, b as d };",
    ] {
        let source = format!("{types}const main := fn() {{ let i: s64 = 3; {value} }};\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let codes: Vec<&str> = diagnostics.iter().filter_map(|diagnostic| diagnostic["code"].as_str()).collect();
        assert_eq!((code, codes), (1, vec!["N0032"]), "{value}: {diagnostics:?}");
    }
}

#[test]
fn r102_a_constant_has_the_type_before_its_literal_without_its_value() {
    for sizes in ["SIZES: u64[3] = .{", "SIZES := u64[3].{"] {
        let source = format!(
            "scope main;\n\nconst {sizes} SIZES.count, 1, 2 }};\n\nconst size_first := fn() -> u64 {{\n    return SIZES[0];\n}};\n"
        );
        let (code, diagnostics) = check_source(&source);
        assert_eq!((code, diagnostics.len()), (0, 0), "{sizes}: {diagnostics:?}");
    }
}

/// `apply` over a `u32` and a step whose signature it states, lines 1 to 5, then `main` from line 7.
const APPLY_DECLARATION: &[&str] = &[
    "scope main;",
    "",
    "const apply := fn(value: u32, step: fn(value: u32) -> u32) -> u32 {",
    "    return step(value);",
    "};",
];

#[test]
fn r219_literal_without_types_takes_them_from_the_parameter_signature() {
    let platform = platform_with_std(Seed(0));
    let typed = with_main(
        APPLY_DECLARATION,
        &[
            "    let offset: u32 = 2;",
            "    let next := apply(3, fn(value) value + 1);",
            "    let shifted := apply(3, fn[offset](value) value + offset);",
            "    let braced := apply(3, fn(value) {",
            "        return value * 2;",
            "    });",
        ],
    );
    let (_, code, diagnostics) = check_run(&platform, typed.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "each literal takes `fn(value: u32) -> u32`: {diagnostics:?}");
    let placeless = with_main(APPLY_DECLARATION, &["    let step := fn(value) value + 1;"]);
    let (_, code, diagnostics) = check_run(&platform, placeless.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "nothing gives the literal its types: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (8, 17, "fn(value) value + 1"), "the error is at the literal");
    let uncaptured = with_main(
        APPLY_DECLARATION,
        &["    let offset: u32 = 2;", "    let shifted := apply(3, fn(value) value + offset);"],
    );
    let (_, code, diagnostics) = check_run(&platform, uncaptured.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "captures stay explicit: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (9, 47, "offset"), "the error is at the uncaptured name");
}

#[test]
fn r219_literal_at_an_overloaded_callee_takes_the_types_of_the_chosen_candidate() {
    let platform = platform_with_std(Seed(0));
    let mut declarations: Vec<&str> = APPLY_DECLARATION.to_vec();
    declarations.extend([
        "",
        "const apply := fn(value: String, step: fn(value: String) -> String) -> String {",
        "    return step(value);",
        "};",
    ]);
    let chosen = with_main(
        &declarations,
        &["    let next := apply(3, fn(value) value + 1);", "    let same := apply(\"cat\", fn(value) value);"],
    );
    let (_, code, diagnostics) = check_run(&platform, chosen.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "the first argument chooses, the literal follows: {diagnostics:?}");
    let mistyped = with_main(&declarations, &["    let next := apply(\"cat\", fn(value) value + 1);"]);
    let (_, code, diagnostics) = check_run(&platform, mistyped.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "the literal checks once, as `fn(value: String)`: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!(
        (line, column, text.as_str()),
        (12, 40, "value + 1"),
        "the error is in the literal's body, never at the call: no `String + 1` exists"
    );
}

/// The line of `source` that starts with `prefix` after its indentation.
fn line_starting_with<'a>(source: &'a str, prefix: &str) -> &'a str {
    source.lines().find(|line| line.trim_start().starts_with(prefix)).unwrap_or_else(|| panic!("a line {prefix:?}"))
}

const SIZE_STRUCT: &str = "scope main;\n\nconst Size := struct {\n    width: u32;\n    height: u32 = 1;\n};\n\n";

#[test]
fn r049_struct_literal_names_every_field_without_default() {
    let named =
        format!("{SIZE_STRUCT}const square := fn(side: u32) -> Size {{\n    return .{{ width = side }};\n}};\n");
    source_checks_clean(&named, "a field with a default may be left out");
    let both = format!(
        "{SIZE_STRUCT}const square := fn(side: u32) -> Size {{\n    return .{{ width = side, height = side }};\n}};\n"
    );
    source_checks_clean(&both, "a default field may be named");
    let missing =
        format!("{SIZE_STRUCT}const square := fn(side: u32) -> Size {{\n    return .{{ height = side }};\n}};\n");
    source_one_error_at(&missing, "return .{ height", "width has no default and is not named");
    let added = "scope main;\n\nconst Size := struct {\n    width: u32;\n    height: u32 = 1;\n    depth: u32;\n};\n\n\
const square := fn(side: u32) -> Size {\n    return .{ width = side };\n};\n";
    source_one_error_at(added, "return .{ width", "a field added without a default breaks the literal");
}

const VELOCITY_DECLARATIONS: &str = "scope main;

const Velocity := struct {
    x: u32;
    y: u32;
};

const Body := struct {
    velocity: Velocity = .{ x = 0, y = 0 };
};

const Direction := enum u8 {
    north;
    south;
};

const Velocity.sum := fn(velocity: Velocity) -> u32 {
    return velocity.x + velocity.y;
};

const speed := fn(velocity: Velocity) -> u32 {
    return velocity.x + velocity.y;
};
";

/// P1a's literals: named fields where a type is expected and after `T`, and variants with and without a payload.
const LITERAL_DECLARATIONS: &str = "scope main;

const Point := struct {
    x: u32;
    y: u32;
};

const Segment := struct {
    start: Point;
    end: Point;
};

const Sample := union {
    idle;
    counted: u32;
    located: Point;
};

const sum := fn(point: Point) -> u32 {
    return point.x + point.y;
};

const describe := fn(sample: Sample) {};
";

#[test]
fn r102_named_field_and_variant_literals_take_the_type_expected_where_they_stand() {
    let placed = format!(
        "{LITERAL_DECLARATIONS}
const origin := fn() -> Point {{
    return .{{ x = 0, y = 0 }};
}};

const idle := fn() -> Sample {{
    return .idle;
}};

const drift := fn(x: u32) -> u32 {{
    let mut point: Point = .{{ x = x, y = 2 }};
    point = .{{ y = x, x = 1 }};
    let segment: Segment = .{{ start = .{{ x = 1, y = 2 }}, end = point }};
    let typed := Point.{{ x = 3, y = x }};
    let mut sample: Sample = .idle;
    sample = .counted(25);
    describe(.idle);
    describe(.counted(x));
    describe(.located(.{{ x = 1, y = 2 }}));
    return (sum(.{{ x = 4, y = 5 }}) + Point.{{ x = 6, y = 7 }}.x) + (sum(typed) + segment.end.y);
}};
"
    );
    source_checks_clean(
        &placed,
        "a declared type, an assignment, a field, a parameter, a payload, a return type and `T.{ ... }`",
    );
    for (statement, what) in [
        ("let wrong: Point = .{ x = 1, y = 2, z = 3 };", "a declared type has no field z"),
        ("let wrong := sum(.{ x = 1, y = 2, z = 3 });", "a parameter's type has no field z"),
        ("let wrong := Point.{ x = 1, y = 2, z = 3 };", "the type written before the literal has no field z"),
        ("let wrong: Point = .{ x = 1 };", "a literal names every field without a default, R-049"),
        ("let wrong := Point.{ x = 1 };", "`T.{ ... }` names every field without a default, R-049"),
        ("let wrong: Point = .{ x = 1, y = true };", "a field takes its own type"),
        ("let wrong: Sample = .missing;", "the expected union has no variant missing"),
        ("let wrong: Sample = .counted;", "a variant with a payload is not a value without it"),
        ("let wrong: Sample = .idle(3);", "a variant without a payload takes none"),
        ("let wrong: Sample = .counted(true);", "a payload takes the variant's type"),
    ] {
        let source = format!("{LITERAL_DECLARATIONS}\nconst drift := fn() {{\n    {statement}\n}};\n");
        source_one_error_at(&source, "let wrong", what);
    }
}

#[test]
fn r102_literal_takes_its_type_from_where_it_stands() {
    let placed = format!(
        "{VELOCITY_DECLARATIONS}
const drift := fn(x: u32, y: u32) -> Velocity {{
    let declared: Velocity = .{{ x = x, y = 1 }};
    let body: Body = .{{ velocity = .{{ x, y }} }};
    let total := speed(.{{ x = 2, y = 3 }}) + Velocity.{{ x = 4, y = 5 }}.sum() + declared.y + body.velocity.x;
    let lanes := f32x4.{{ 1.0, 2.0, 3.0, 4.0 }} + f32x4.{{ 4.0, 3.0, 2.0, 1.0 }};
    return .{{ x = total, y }};
}};

const heading := fn() -> Direction {{
    let first: Direction = .north;
    return .south;
}};
"
    );
    source_checks_clean(
        &placed,
        "a declared type, a field, a parameter, a return type, a receiver, an operand and an enum value",
    );
    let distinct = format!(
        "{VELOCITY_DECLARATIONS}
const Position := distinct Velocity;

const start := fn() -> Position {{
    return .{{ x = 1, y = 2 }};
}};

const moved := fn(x: u32) -> Position {{
    return .{{ x = x, y = 2 }};
}};
"
    );
    source_checks_clean(
        &distinct,
        "a literal where a distinct type is expected, a run time value in the declaring module",
    );
    for (statement, what) in [
        ("let wrong: Velocity = .{ x = 1, y = 2, z = 3 };", "a declared type has no field z"),
        ("let wrong := speed(.{ x = 1, y = 2, z = 3 });", "a parameter's type has no field z"),
        ("let wrong: Body = .{ velocity = .{ x = 1, y = 2, z = 3 } };", "a field's type has no field z"),
        ("let wrong: Direction = .west;", "the expected enum has no value west"),
    ] {
        let source =
            format!("{VELOCITY_DECLARATIONS}\nconst drift := fn() -> u32 {{\n    {statement}\n    return 0;\n}};\n");
        source_one_error_at(&source, "let wrong", what);
    }
}

const ANONYMOUS_FUNCTIONS: &str = "
const same := fn(value: $T) -> T {
    return value;
};

const both := fn(first: $T, second: T) -> u32 {
    return 2;
};

const field_count := fn(value: $T) -> u32 {
    return 2;
};
";

#[test]
fn r102_literal_given_to_a_generic_is_one_structural_type_never_nominal() {
    let placed = format!(
        "{VELOCITY_DECLARATIONS}{ANONYMOUS_FUNCTIONS}
const shapes := fn(one: u32, two: u32) -> u32 {{
    let first := same(.{{ x = one, y = two }});
    let second := same(.{{ x = two, y = one }});
    let typed := same(Velocity.{{ x = one, y = two }});
    return both(first, second) + speed(typed);
}};

const labels := fn(small: u32, rounded: b8) -> u32 {{
    return field_count(.{{ small, rounded }});
}};
"
    );
    source_checks_clean(
        &placed,
        "one anonymous type for two literals, the short field form and `T.{ ... }` as a generic argument",
    );
    for (statement, what) in [
        ("let wrong: Velocity = same(.{ x = one, y = two });", "an anonymous struct never converts to a nominal one"),
        ("let wrong := speed(same(.{ x = one, y = two }));", "an anonymous struct is no Velocity argument"),
        (
            "let wrong := both(same(.{ x = one, y = two }), same(.{ y = two, x = one }));",
            "fields in another order are another type",
        ),
        (
            "let wrong := both(same(.{ x = one, y = two }), same(.{ x = one, y = flag }));",
            "fields of other types are another type",
        ),
    ] {
        let source = format!(
            "{VELOCITY_DECLARATIONS}{ANONYMOUS_FUNCTIONS}
const shapes := fn(one: u32, two: u32, flag: b8) -> u32 {{
    {statement}
    return 0;
}};
"
        );
        source_one_error_at(&source, "let wrong", what);
    }
}

#[test]
fn r102_run_time_value_converts_into_a_distinct_type_only_in_its_module() {
    let platform = platform_with_std(Seed(0));
    let places = "scope places;

pub const Velocity := struct {
    x: u32;
    y: u32;
};

pub const Position := distinct Velocity;
";
    platform.files.write(Path::new("/project/places.nl"), places.as_bytes()).expect("the simulated file system writes");
    let source = "scope main;

const places := scope \"places\";

const start := fn() -> places.Position {
    return .{ x = 1, y = 2 };
};

const shifted := fn(x: u32) -> places.Position {
    return .{ x = x, y = 2 };
};
";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "untyped literals convert in any module: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "{diagnostics:?}");
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(needle_line(source, "return .{ x = x")),
        "a run time value converts only in the declaring module: {diagnostics:?}"
    );
}

/// `source` with the diagnostic's one edit applied: its span's bytes replaced by its text.
fn edit_apply(source: &str, error: &serde_json::Value) -> String {
    let edits = error["edits"].as_array().expect("a diagnostic carries its edits");
    assert_eq!(edits.len(), 1, "one fix: {edits:?}");
    let span = &edits[0]["span"];
    let start = span["byte_start"].as_u64().expect("an edit's span starts") as usize;
    let end = span["byte_end"].as_u64().expect("an edit's span ends") as usize;
    let text = edits[0]["text"].as_str().expect("an edit carries its text");
    format!("{}{text}{}", &source[..start], &source[end..])
}

#[test]
fn r102_literal_without_expected_type_is_an_error_with_a_fix() {
    let named = format!(
        "{VELOCITY_DECLARATIONS}
const origin := fn() -> u32 {{
    let point := .{{ x = 1, y = 2 }};
    return 0;
}};
"
    );
    let error = source_one_error_at(&named, "let point", "a named literal where no type is expected");
    let fixed = edit_apply(&named, &error);
    let line = line_starting_with(&fixed, "let point");
    let typed = line.strip_prefix("    let point := ").and_then(|rest| rest.strip_suffix(".{ x = 1, y = 2 };"));
    let typed =
        typed.unwrap_or_else(|| panic!("the fix writes `T.{{ x = 1, y = 2 }}` in place of the literal: {line:?}"));
    assert!(
        typed.starts_with(|first: char| first.is_ascii_uppercase())
            && typed.chars().all(|character| character.is_ascii_alphanumeric() || character == '_'),
        "the fix names one type, in PascalCase, before the literal: {line:?}"
    );
    let positional = format!(
        "{VELOCITY_DECLARATIONS}
const origin := fn() -> u32 {{
    let pair := .{{ 1, 2 }};
    return 0;
}};
"
    );
    let error = source_one_error_at(&positional, "let pair", "a positional literal where no type is expected");
    let fixed = edit_apply(&positional, &error);
    assert_eq!(line_starting_with(&fixed, "let pair"), "    let pair := (1, 2);", "the fix offers the tuple `(1, 2)`");
}

#[test]
fn r102_format_writes_the_placed_literal_and_the_short_field_form() {
    let platform = platform_with_std(Seed(0));
    let before = "scope main;

const Size := struct {
    width: u32;
    height: u32;
};

const area := fn(width: u32, height: u32) -> u32 {
    let size := Size.{ width = width, height = height };
    let copy: Size = .{ width = size.width, height = 1 };
    let twice: Size = Size.{ width = size.width, height = 2 };
    return copy.width * size.height * twice.height;
};

const unit := fn() -> Size {
    return Size.{ width = 1, height = 1 };
};
";
    let after = "scope main;

const Size := struct {
    width: u32;
    height: u32;
};

const area := fn(width: u32, height: u32) -> u32 {
    let size := Size.{ width, height };
    let copy := Size.{ width = size.width, height = 1 };
    let twice := Size.{ width = size.width, height = 2 };
    return copy.width * size.height * twice.height;
};

const unit := fn() -> Size {
    return .{ width = 1, height = 1 };
};
";
    platform.files.write(Path::new(SOURCE_PATH), before.as_bytes()).expect("the simulated file system writes");
    let code = cli::run(&["format", SOURCE_PATH].map(str::to_owned), &platform);
    assert_eq!(code, 0, "nya format");
    let formatted = platform.files.read(Path::new(SOURCE_PATH)).expect("the formatted file reads");
    assert_eq!(String::from_utf8_lossy(&formatted), after);
}

const SHAPE_DECLARATIONS: &str = "scope main;

const Circle := struct {
    radius: u32;
};

const Shape := union {
    circle: Circle;
    point;
};
";

#[test]
fn r118_positional_literal_builds_arrays_slices_and_vectors_only() {
    let positional = "scope main;

const VALUES: Slice(*u32) = .{ 1, 2, 3 };

const sums := fn() -> u32 {
    let items: u32[3] = .{ 4, 5, 6 };
    let lanes: f32x4 = .{ 1.0, 2.0, 3.0, 4.0 };
    return items[0] + VALUES[1];
};
";
    source_checks_clean(positional, "an array, a constant slice and a vector build from a list");
    let structure = format!(
        "{SHAPE_DECLARATIONS}
const unit := fn() -> Circle {{
    return .{{ 1 }};
}};
"
    );
    source_one_error_at(&structure, "return .{ 1 }", "a struct names its fields");
    let bare = format!(
        "{SHAPE_DECLARATIONS}
const unit := fn(radius: u32) -> Circle {{
    return .{{ radius }};
}};
"
    );
    source_checks_clean(&bare, "a bare name is the field of that name");
}

#[test]
fn r118_union_values_are_variants_and_payload_variants_are_functions() {
    let variants = format!(
        "{SHAPE_DECLARATIONS}
const shapes := fn() -> u32 {{
    let round: Shape = .circle(.{{ radius = 2 }});
    let dot: Shape = .point;
    let written := Shape.circle(.{{ radius = 3 }});
    let maybe: ?u32 = .some(3);
    let missing: ?u32 = .none;
    let typed := Option(u32).none;
    let make: fn(payload: Circle) -> Shape = Shape.circle;
    let made := make(.{{ radius = 4 }});
    let constant := Shape.point;
    return 0;
}};
"
    );
    source_checks_clean(&variants, "variants by expected type and through their type, a payload variant as a function");
    for (statement, what) in [
        ("let wrong := Shape.point();", "a variant without payload is no function to call"),
        ("let wrong: fn() -> Shape = Shape.point;", "a variant without payload is a constant, no function value"),
    ] {
        let source =
            format!("{SHAPE_DECLARATIONS}\nconst shapes := fn() -> u32 {{\n    {statement}\n    return 0;\n}};\n");
        source_one_error_at(&source, "let wrong", what);
    }
    let attached = format!(
        "{SHAPE_DECLARATIONS}
const Shape.circle := fn(radius: u32) -> Shape {{
    return .point;
}};
"
    );
    source_one_error_at(&attached, "const Shape.circle", "an attachment named like a variant");
}
