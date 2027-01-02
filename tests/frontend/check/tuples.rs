//! Tuples, R-213: their types and values, what `let` takes apart, how they convert part by part, R-279, and the
//! patterns nested in one another through them, payloads and pointers, R-212.

use harness::sim::Seed;

use super::super::check::{
    algebraic_checks_clean, algebraic_one_error, algebraic_reports, check_run, platform_with_std,
};

const DECLARATIONS: &str = "scope main;

const Cell := union {
    left: (u32, u8);
    right: (u32, u8);
    empty;
};

const Named := union {
    held: *u32;
    count: u32;
    inner: Cell;
};

const bounds := fn() -> (u32, u8) {
    return (7, 2);
};

const twice := fn(value: $T) -> (T, T) {
    return (value, value);
};
";

/// The exit code and the diagnostics of a function holding `body` over the declarations above.
fn body_run(body: &str) -> (u8, Vec<serde_json::Value>) {
    let source = format!(
        "{DECLARATIONS}\nconst f := fn(pair: (u32, u8), cell: Cell, named: Named, flag: b8) {{\n    {body}\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    (code, diagnostics)
}

fn checks(body: &str) {
    let (code, diagnostics) = body_run(body);
    assert_eq!((code, diagnostics.len()), (0, 0), "{body}: {diagnostics:?}");
}

/// Holds that `body` has one error, of this code and with `what` in its message.
fn one_error(body: &str, expected_code: &str, what: &str) {
    let (code, diagnostics) = body_run(body);
    assert_eq!((code, diagnostics.len()), (1, 1), "{body}: {diagnostics:?}");
    let message = diagnostics[0]["message"].as_str().unwrap_or_default();
    assert_eq!(diagnostics[0]["code"], expected_code, "{body}: {message}");
    assert!(message.contains(what), "{body}: {message}");
}

#[test]
fn a_tuple_is_built_read_and_taken_apart() {
    for body in [
        "let value: (u32, u8) = (1, 2);",
        "let count: u32 = bounds().0;",
        "let nested := (pair, (flag, 1.5)); let deep: b8 = nested.1.0;",
        "let (a, b) := pair; let sum: u32 = a; let small: u8 = b;",
        "let (a, (b, _)) := (flag, pair); let count: u32 = b;",
        "let mut (a, b) := pair; a = 1; b = 2;",
        "let mut held := pair; held.0 = 4; let (a, b) := &mut held; *a = 5; *b = 6;",
        "let (a, b) := &pair; let read: *u32 = a;",
        "let rows: (u32, u8)[2] = .{ (1, 2), pair }; for (a, b) in rows[..] { let read: u32 = a; }",
        "let (a, b) := twice(flag); let read: b8 = b;",
        "let (a, b) := twice(pair); let read: u8 = b.1;",
    ] {
        checks(body);
    }
}

#[test]
fn what_is_no_tuple_is_one_error() {
    for (body, code, what) in [
        ("let value := (1,);", "N0017", "a tuple has two parts or more"),
        ("let value: (u32,) = pair;", "N0017", "a tuple has two parts or more"),
        ("let value := pair.2;", "N0020", "has no field `2`"),
        ("let (a, b, c) := pair;", "N0037", "`(u32, u8)` has 2 parts, and this pattern 3"),
        ("let (a, b) := flag;", "N0037", "`b8` is no tuple"),
        ("let (1, b) := pair;", "N0037", "this pattern does not match every value"),
        ("let mut value := (flag, 2);", "N0042", "states no type"),
        ("let mut (a, b) := (flag, 2);", "N0042", "states no type"),
    ] {
        one_error(body, code, what);
    }
}

#[test]
fn a_tuple_converts_part_by_part() {
    for body in [
        "let wide: (u64, u16) = pair;",
        "let wide: ((u64, u8), b8) = (pair, flag);",
        "let mut count: u32 = 1; let held: (*mut u32, u8) = (&mut count, 1); let read: (*u32, u32) = held;",
    ] {
        checks(body);
    }
    for (body, found) in [
        ("let narrow: (u16, u8) = pair;", "expected `(u16, u8)`, found `(u32, u8)`"),
        ("let longer: (u32, u8, u8) = pair;", "expected `(u32, u8, u8)`, found `(u32, u8)`"),
        (
            "let count: u32 = 1; let read: (u32, u8) = (&count, 1); let held := (&count, 1); let other: (u32, u8) = held;",
            "found `(*u32",
        ),
        ("let read: *(u32, u8) = &pair; let wide: *(u64, u8) = read;", "expected `*(u64, u8)`"),
    ] {
        one_error(body, "N0009", found);
    }
}

#[test]
fn patterns_nest_through_tuples_payloads_and_pointers() {
    for body in [
        "switch cell { case .left((a, b)), .right((a, b)): { let read: u32 = a; }; case .empty: {}; }",
        "switch &cell { case .left((a, _)), .right((a, _)): { let read: *u32 = a; }; case .empty: {}; }",
        "switch pair { case (1, _): {}; case (a, 2): { let read: u32 = a; }; case _: {}; }",
        "switch (cell, flag) { case (.left((1, b)), true) if b > 3: {}; case (_, on): {}; }",
        "if let .left((a, 3)) := cell and let (b, _) := pair and a == b {}",
        "switch &named { case .held(count), .count(count): { let read: *u32 = count; }; case .inner(.empty): {}; case _: {}; }",
    ] {
        checks(body);
    }
    for (body, what) in [
        ("switch cell { case .left((a, b)), .right((b, a)): {}; case .empty: {}; }", "this pattern binds `a` as `u8`"),
        ("switch cell { case .left((a, b)), .right((a, c)): {}; case .empty: {}; }", "binds `c` and not `b`"),
        ("switch cell { case .left((a, b)), .right((a, _)): {}; case .empty: {}; }", "binds no `b`"),
        ("switch cell { case .left((_, a)), .right((b, a)): {}; case .empty: {}; }", "binds `b`, which another"),
        ("switch cell { case .left((a, b, c)): { a; }; case _: {}; }", "has 2 parts, and this pattern 3"),
        ("switch cell { case .left(a, b): { a; }; case _: {}; }", "carries one payload"),
        ("switch cell { case .empty(a): { a; }; case _: {}; }", "carries no payload"),
        ("switch cell { case .none((a, b)): { a; }; case _: {}; }", "has no variant `none`"),
        ("switch cell { case bounds(): {}; case _: {}; }", "a pattern is no call"),
        ("switch named { case .count(.empty): {}; case _: {}; }", "`u32` has no variant `empty`"),
        ("let held := &pair; switch &held { case (a, b): { a; }; case _: {}; }", "looks through one pointer"),
    ] {
        one_error(body, "N0037", what);
    }
    one_error("switch pair { case (a, a): {}; }", "N0030", "`a` is bound twice");
    one_error("switch named { case .count(a), .inner(.left((a, a))): {}; case _: {}; }", "N0030", "`a` is bound twice");
}

/// Coverage goes through the parts, several arms taking together what none takes alone, R-046.
#[test]
fn a_switch_covers_a_tuple_part_by_part() {
    checks("switch cell { case .left((a, b)): {}; case .right(_): {}; case .empty: {}; }");
    checks("switch (flag, flag) { case (true, _): {}; case (_, true): {}; case (false, false): {}; }");
    for (body, code, what) in [
        ("switch pair { case (a, b): {}; case _: {}; }", "N0036", "the arms before this `case`"),
        (
            "switch (flag, flag) { case (_, true): {}; case (_, false): {}; case (true, _): {}; }",
            "N0036",
            "the arms before",
        ),
        ("switch pair { case (a, b) if flag: {}; }", "N0035", "takes `(0, 0)`"),
        ("switch pair { case (0, 0), (1, _): {}; case (_, 1): {}; }", "N0035", "takes `(0, 2)`"),
        ("switch cell { case .left((a, b)): {}; case .empty: {}; }", "N0035", "takes `.right((0, 0))`"),
        ("switch (flag, flag) { case (true, _): {}; case (_, true): {}; }", "N0035", "takes `(false, false)`"),
    ] {
        one_error(body, code, what);
    }
}

/// A `switch` over `columns` booleans, whose arms each list the columns they want set or clear.
fn columns_switch(columns: usize, arms: &[Vec<(usize, bool)>], guard: &str, last: &str) -> String {
    let scrutinee = vec!["flag"; columns].join(", ");
    let mut text = format!("switch ({scrutinee}) {{");
    for arm in arms {
        let mut parts = vec!["_"; columns];
        for &(column, wanted) in arm {
            parts[column] = if wanted { "true" } else { "false" };
        }
        text.push_str(&format!(" case ({}){guard}: {{}};", parts.join(", ")));
    }
    format!("{text}{last} }}")
}

/// Wide tables stay inside the coverage budget as long as their arms leave little to tell apart, guarded or not.
#[test]
fn a_switch_over_thirty_columns_is_inside_the_coverage_budget() {
    const COLUMNS: usize = 30;
    let each_set: Vec<Vec<(usize, bool)>> = (0..COLUMNS).map(|column| vec![(column, true)]).collect();
    let all_clear = vec![(0..COLUMNS).map(|column| (column, false)).collect()];
    checks(&columns_switch(COLUMNS, &[each_set.clone(), all_clear].concat(), "", ""));
    let missing = format!("takes `({})`", vec!["false"; COLUMNS].join(", "));
    one_error(&columns_switch(COLUMNS, &each_set, "", ""), "N0035", &missing);
    checks(&columns_switch(COLUMNS, &each_set, " if flag", " case _: {};"));
    one_error(&columns_switch(COLUMNS, &each_set, " if flag", ""), "N0035", &missing);
}

/// The pigeonhole principle over 13 pigeons and 12 holes, a column for each pair: no value escapes the arms, and
/// proving it takes more rows than the budget holds in any order of the columns.
#[test]
fn a_switch_past_the_coverage_budget_is_one_error() {
    const HOLES: usize = 12;
    let column = |pigeon: usize, hole: usize| pigeon * HOLES + hole;
    let mut arms: Vec<Vec<(usize, bool)>> = Vec::new();
    for pigeon in 0..=HOLES {
        arms.push((0..HOLES).map(|hole| (column(pigeon, hole), false)).collect());
    }
    for hole in 0..HOLES {
        for first in 0..=HOLES {
            for second in first + 1..=HOLES {
                arms.push(vec![(column(first, hole), true), (column(second, hole), true)]);
            }
        }
    }
    let body = columns_switch((HOLES + 1) * HOLES, &arms, "", "");
    one_error(&body, "N0035", "`switch` needs more than 10000000 coverage rows");
}

/// Tuples that hold the one before twice, by pointer or by value, are walked once for each type and not once for each
/// place it stands in, of which 60 levels have 2^60.
#[test]
fn a_tuple_that_doubles_at_each_level_is_checked_by_its_types() {
    use super::depth::{checked, program};
    for (pair, levels) in [("(&v, &v)", 60), ("(v, v)", 24)] {
        let level = |index: usize| format!("const t{index} := fn(v: $T) {{ let t := {pair}; t{}(t); }};\n", index + 1);
        let row = (0..levels).map(level).collect::<String>() + &format!("const t{levels} := fn(v: $T) {{ }};\n");
        assert_eq!(checked(&program(&row, "t0(true);")).messages, Vec::<String>::new(), "{pair}");
    }
}

#[test]
fn r213_tuple_is_a_structural_product_built_read_and_destructured() {
    let source = r#"scope main;

const io := scope "std/io";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const bounds := fn() -> (u32, u32) {
    return (2, 7);
};

const width := fn(span: (u32, u32)) -> u32 {
    return span.1 - span.0;
};

const extent := fn() -> struct { low: u32; high: u32; } {
    return .{ low = 3, high = 9 };
};

const Box := struct {
    size: struct { width: u32; height: u32; };
};

const main := fn() {
    let (low, high) := bounds();
    report(low == 2 and high == 7, "a tuple destructures by position");
    let pair := (4, 1);
    report(pair.0 == 4 and pair.1 == 1, "a tuple is read by .0 and .1");
    report(width(bounds()) == 5, "two tuples of the same types are one type");
    let .{ low as start, high as end } := extent();
    report(end - start == 6, "an anonymous struct return type is built and destructured");
    let box: Box = .{ size = .{ width = 4, height = 5 } };
    report(box.size.width * box.size.height == 20, "an anonymous struct field is built and read");
};
"#;
    algebraic_reports(
        "r213_tuples",
        source,
        &[
            "a tuple destructures by position",
            "a tuple is read by .0 and .1",
            "two tuples of the same types are one type",
            "an anonymous struct return type is built and destructured",
            "an anonymous struct field is built and read",
        ],
    );
}

#[test]
fn r213_no_one_element_tuple_no_unit_type_and_anonymous_structs_are_structural() {
    let single = "scope main;\n\nconst first := fn() -> s32 {\n    let single := (3);\n    return single.0;\n};\n";
    algebraic_one_error(single, Some("single.0"), &[], "(3) is no tuple, so it has no .0");
    let unit = "scope main;\n\nconst nothing := fn() -> () {\n};\n";
    algebraic_one_error(unit, Some("-> ()"), &[], "() is no type");
    let void = "scope main;\n\nconst nothing := fn() -> void {\n};\n";
    algebraic_checks_clean(void, "void is the empty product");
    let places = "scope main;

const Box := struct {
    size: struct { width: u32; };
};

const Crate := struct {
    size: struct { width: u32; };
};

const repack := fn(box: Box) -> Crate {
    return .{ size = box.size };
};
";
    algebraic_checks_clean(places, "the same struct written in two fields is one type");
    let returned = "scope main;

const Measured := struct {};
const Measured.extent: fn(item: *Self) -> struct { width: u32; height: u32; };

const Tile := struct {
    side: u32;
};

const Tile.extent := fn(tile: *Tile) -> struct { width: u32; height: u32; } {
    return .{ width = tile.side, height = tile.side };
};

const tile_extent := fn(tile: *Tile) -> struct { width: u32; height: u32; } {
    return tile.extent();
};

const width_of := fn(item: *$T) -> u32
requires T: Measured
{
    return item.extent().width;
};

const tile_width := fn(tile: *Tile) -> u32 {
    return width_of(tile);
};

const same := fn(value: $T) -> T {
    return value;
};

const literal_extent := fn(width: u32, height: u32) -> struct { width: u32; height: u32; } {
    return same(.{ width, height });
};
";
    algebraic_checks_clean(returned, "two return types, a shape's requirement and a literal given to $T are one type");
    for (target, what) in [
        ("struct { height: u32; width: u32; }", "fields in another order are another type"),
        ("struct { width: u32; depth: u32; }", "a field of another name is another type"),
        ("struct { width: u32; height: b8; }", "a field of another type is another type"),
        ("Size", "an anonymous struct never converts to a nominal one"),
    ] {
        let differing = format!(
            "scope main;

const Size := struct {{
    width: u32;
    height: u32;
}};

const extent := fn() -> struct {{ width: u32; height: u32; }} {{
    return .{{ width = 2, height = 3 }};
}};

const converted := fn() -> {target} {{
    return extent();
}};
"
        );
        algebraic_one_error(&differing, Some("return extent()"), &[], what);
    }
    let same_place = "scope main;

const Box := struct {
    size: struct { width: u32; };
};

const resize := fn(width: u32) -> Box {
    return .{ size = .{ width = width } };
};

const copy := fn(box: Box) -> Box {
    return .{ size = box.size };
};
";
    algebraic_checks_clean(same_place, "a field's anonymous struct is built like any struct");
}

/// A field's default, mark, tag and `///` line are part of an anonymous struct's identity: a pointer to one passes
/// where the parameter writes the same, and any difference is another pointee type.
#[test]
fn r213_what_else_a_field_carries_is_part_of_an_anonymous_structs_identity() {
    let program = |returned: &str, taken: &str| {
        format!(
            "scope main;

const Bounds := struct {{
    maximum: u32;
}};

const extent := fn() -> struct {{ {returned} }} {{
    return .{{ width = 2 }};
}};

const width_of := fn(size: *struct {{ {taken} }}) -> u32 {{
    return size.width;
}};

const measured := fn() -> u32 {{
    let size := extent();
    return width_of(&size);
}};
"
        )
    };
    let plain = "width: u32;";
    let carried = [
        ("width: u32 = 1;", "width: u32 = 2;", "a default"),
        ("@align(64) width: u32;", "@align(32) width: u32;", "a mark"),
        ("#Bounds.{ maximum = 9 } width: u32;", "#Bounds.{ maximum = 8 } width: u32;", "a tag"),
        ("/// The width in cells.\n    width: u32;", "/// The width in pixels.\n    width: u32;", "a `///` line"),
    ];
    for (one, other, what) in carried {
        algebraic_checks_clean(&program(one, one), &format!("{what} equal in both places"));
        for (returned, taken) in [(one, other), (one, plain), (plain, one)] {
            algebraic_one_error(
                &program(returned, taken),
                Some("width_of(&size)"),
                &[],
                &format!("{what} that differs"),
            );
        }
    }
}

#[test]
fn r213_struct_literal_given_to_a_type_parameter_is_structural() {
    let structural = "scope main;

const width_of := fn(value: $T) -> u32 {
    return value.x;
};

const same := fn(first: $T, second: T) -> b8 {
    return true;
};

const measured := fn(x: u32) -> u32 {
    let other: u32 = 2;
    if same(.{ x }, .{ x = other }) {
        return width_of(.{ x });
    }
    return 0;
};
";
    algebraic_checks_clean(structural, "two .{ x } literals given to $T parameters are one structural type");
    let nominal = "scope main;

const Point := struct {
    x: u32;
};

const pointed := fn(value: $T) -> Point {
    return value;
};

const made := fn(x: u32) -> Point {
    return pointed(.{ x });
};
";
    algebraic_one_error(
        nominal,
        None,
        &["Point"],
        "the structural struct a $T binds never converts to a nominal one with the same fields",
    );
}

#[test]
fn r213_trace_handle_is_empty_until_recorded_and_no_part_of_the_value() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";
const error := scope "std/error";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Exhausted := union {
    out_of_memory;
};

const Full := union {
    full;
};

const reserve := fn(count: u32) -> Result(u32, error.Error) {
    if count > 8 {
        let failure: Exhausted = .out_of_memory;
        return .error(failure);
    }
    return .value(count);
};

const main := fn() {
    let empty := meta.default(error.Trace);
    let built: union { full; } = .full;
    report(meta.trace(&built) == empty, "a literal builds the empty trace");
    let number: s64 = 4;
    let token: OneOf(String, s64) = number;
    report(meta.trace(&token) == empty, "a wrap builds the empty trace");
    report(meta.size_of(Exhausted) < meta.size_of(union { out_of_memory; }), "a const-bound union carries no trace handle");
    let structural := meta.type_info(union { full; });
    let nominal := meta.type_info(Full);
    report(meta.variants(union { full; }).count == meta.variants(Full).count, "meta.variants leaves the handle out");
    report(structural.fields.count == nominal.fields.count, "meta.type_info's fields leave the handle out");
    report(structural.variants.count == nominal.variants.count, "meta.type_info's variants leave the handle out");
    if let .error(failure) := reserve(9) {
        report(failure.name == "out_of_memory", "a const-bound error converts into error.Error by variant name");
    } else {
        report(false, "a const-bound error converts into error.Error by variant name");
    }
};
"#;
    algebraic_reports(
        "r213_trace_handle",
        source,
        &[
            "a literal builds the empty trace",
            "a wrap builds the empty trace",
            "a const-bound union carries no trace handle",
            "meta.variants leaves the handle out",
            "meta.type_info's fields leave the handle out",
            "meta.type_info's variants leave the handle out",
            "a const-bound error converts into error.Error by variant name",
        ],
    );
}
