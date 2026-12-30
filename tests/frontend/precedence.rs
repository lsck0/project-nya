//! `crates/frontend/src/precedence.rs`: the fold of flat operator chains by `language/core`'s precedence groups, R-269:
//! programs built and run, and the errors `nya check` reports where two adjacent operators' groups have no path between
//! them, `and` and `or` among them, R-101; groups read from imported files, R-269's import rules, and families of one
//! symbol skeleton, R-270, each through `nya check` over the simulated platform.

use std::collections::BTreeSet;

use harness::sim::{Platform, Seed};

use super::check::{
    MERGING, ProgramRun, assert_one_edit, assert_one_error, assert_project_clean, assert_project_one_error, check_run,
    diagnostic_edits, edits_apply, event_places, function_source, line_in, location_in, platform_with_std,
    primary_place, primary_span, program_run, project_check, project_events, project_path, report_program, span_places,
};

const MAIN: &str = "main.nl";

const MERGE_USE: &str = r#"scope main;

const merging := scope "merging";

@precedence(merging.merge) const (_ <|> _) := fn(left: b8, right: u32) -> b8 {
    return left;
};

const probe := fn(flag: b8) -> b8 {
    return flag <|> 1 + 2;
};
"#;

const OTHER: &str = r"scope other;

@precedence(.multiply) pub const (_ <|> _) := fn(left: u32, right: u32) -> u32 {
    return left;
};

pub const zero := fn() -> u32 {
    return 0;
};
";

const LOOPING: &str = r#"scope looping;

const meta := scope "std/meta";

pub const PRECEDENCE := meta.precedence_groups(.{
    .low = .{ higher_than = .{ .high } },
    .high = .{ higher_than = .{ .low } },
});

pub const zero := fn() -> u32 {
    return 0;
};
"#;

#[test]
fn r269_imported_groups_take_new_symbols_and_a_symbol_has_one_group() {
    assert_project_clean(
        &[(MAIN, MERGE_USE), ("merging.nl", MERGING)],
        "a new symbol joins an imported group placed below `add`, and that import counts as used",
    );
    let ungrouped = "scope main;\n\nconst (_ <&> _) := fn(left: b8, right: b8) -> b8 {\n    return left;\n};\n";
    let files = [(MAIN, ungrouped)];
    assert_project_one_error(&files, MAIN, "const (_ <&> _)", "a new infix symbol without a group");
    let second = r#"scope main;

const merging := scope "merging";
const other := scope "other";

@precedence(merging.merge) const (_ <|> _) := fn(left: b8, right: u32) -> b8 {
    return left;
};

const main := fn() {
    let nothing := other.zero();
};
"#;
    let files = [(MAIN, second), ("merging.nl", MERGING), ("other.nl", OTHER)];
    let (code, diagnostics) = project_check(&files);
    assert_eq!((code, diagnostics.len()), (1, 1), "one symbol in two groups is one error: {diagnostics:?}");
    let declarations = [
        (MAIN.to_owned(), line_in(&files, MAIN, "const (_ <|> _)")),
        ("other.nl".to_owned(), line_in(&files, "other.nl", "const (_ <|> _)")),
    ];
    let primary = primary_place(&diagnostics[0]).expect("the error has a primary span");
    assert!(declarations.contains(&primary), "the error is at a declaration: {primary:?}");
    let places = span_places(&diagnostics[0]);
    for declaration in &declarations {
        assert!(places.contains(declaration), "the error names both declarations: {places:?}");
    }
    let cycle = "scope main;\n\nconst looping := scope \"looping\";\n\nconst main := fn() {\n    let nothing := looping.zero();\n};\n";
    let files = [(MAIN, cycle), ("looping.nl", LOOPING)];
    let (code, diagnostics) = project_check(&files);
    assert_eq!((code, diagnostics.len()), (1, 1), "a group closing a cycle is one error: {diagnostics:?}");
    let entries = [
        ("looping.nl".to_owned(), line_in(&files, "looping.nl", ".low =")),
        ("looping.nl".to_owned(), line_in(&files, "looping.nl", ".high =")),
    ];
    let primary = primary_place(&diagnostics[0]).expect("the error has a primary span");
    assert!(entries.contains(&primary), "the error is where the cycle is declared: {primary:?}");
    let relating = "scope main;\n\nconst gluing := scope \"gluing\";\n\nconst main := fn() {\n    let nothing := gluing.zero();\n};\n";
    let files = [(MAIN, relating), ("gluing.nl", GLUING)];
    assert_one_error(
        project_check(&files),
        &files,
        "gluing.nl",
        ".glue =",
        "a group relating two imported groups the graph leaves unrelated",
    );
}

/// A library placing its group between `bit_and` and `add`, which `language/core` leaves unrelated, R-269.
const GLUING: &str = r#"scope gluing;

const meta := scope "std/meta";

pub const PRECEDENCE := meta.precedence_groups(.{
    .glue = .{ lower_than = .{ .bit_and }, higher_than = .{ .add } },
});

pub const zero := fn() -> u32 {
    return 0;
};
"#;

/// A library `name` declaring its own group `merge`, placed `placement`.
fn merge_group(name: &str, placement: &str) -> String {
    format!(
        "scope {name};\n\nconst meta := scope \"std/meta\";\n\npub const PRECEDENCE := meta.precedence_groups(.{{\n    .merge = .{{ {placement} }},\n}});\n"
    )
}

const TWO_MERGES: &str = r#"scope main;

const alpha := scope "alpha";
const beta := scope "beta";

@precedence(alpha.merge) const (_ <|> _) := fn(left: b8, right: u32) -> b8 {
    return left;
};

@precedence(beta.merge) const (_ <&> _) := fn(left: u32, right: u32) -> u32 {
    return left;
};

const probe := fn(flag: b8) -> b8 {
    return flag <|> 1 <&> 2 + 3;
};
"#;

const BACK: &str = r#"scope back;

const meta := scope "std/meta";
const root := scope "main";

pub const PRECEDENCE := meta.precedence_groups(.{
    .merge = .{ lower_than = .{ .add }, higher_than = .{ .compare } },
});

pub const LIMIT: u32 = root.LIMIT;
"#;

#[test]
fn r269_groups_are_qualified_by_their_scope_and_the_fold_survives_a_bad_import() {
    let alpha = merge_group("alpha", "lower_than = .{ .add }, higher_than = .{ .compare }");
    let beta = merge_group("beta", "lower_than = .{ .multiply }, higher_than = .{ .add }");
    let files = [(MAIN, TWO_MERGES), ("alpha.nl", alpha.as_str()), ("beta.nl", beta.as_str())];
    assert_project_clean(&files, "`alpha.merge` and `beta.merge` never collide by name");
    let missing = MERGE_USE.replace("scope \"merging\"", "scope \"missing\"");
    let files = [(MAIN, missing.as_str())];
    assert_one_error(
        project_check(&files),
        &files,
        MAIN,
        "const merging",
        "a missing import is one load error, and the chain over its group gives none",
    );
    let cycle = MERGE_USE.replace(
        "const merging := scope \"merging\";\n",
        "const merging := scope \"back\";\n\npub const LIMIT: u32 = 3;\n",
    );
    let cycle = cycle.replace("return flag <|> 1 + 2;", "return flag <|> merging.LIMIT + 2;");
    assert_project_clean(&[(MAIN, cycle.as_str()), ("back.nl", BACK)], "the fold reads a group across an import cycle");
}

const GRID: &str = r"scope main;

const Row := struct {
    base: u64;
};

const Grid := struct {
    base: u64;
};

const Grid.(_[_]) := fn(grid: *Grid, row: u64) -> Row {
    return .{ base = grid.base + row };
};

const Row.(_[_]) := fn(row: *Row, column: u64) -> u64 {
    return row.base + column;
};

const Grid.(_[_][_]) := fn(grid: *Grid, row: u64, column: u64) -> u64 {
    return grid.base + row + column;
};

const main := fn() {
    let grid: Grid = .{ base = 1 };
    let cell := grid[1][2];
    let row := grid[1];
    let parted := (grid[1])[2];
};
";

/// Types `Level0` to `Level<depth>`, each indexing into the next by `u64`, the last into `u64`, and a composite on
/// `Level0` over `indexes` of them returning what the parts chained give.
fn levels(depth: usize, indexes: usize) -> String {
    let mut source = String::from("scope main;\n");
    for level in 0..=depth {
        source.push_str(&format!("\nconst Level{level} := struct {{\n    base: u64;\n}};\n"));
    }
    for level in 0..=depth {
        let (result, body) = if level == depth {
            ("u64".to_owned(), "level.base + index".to_owned())
        } else {
            (format!("Level{}", level + 1), ".{ base = level.base + index }".to_owned())
        };
        source.push_str(&format!(
            "\nconst Level{level}.(_[_]) := fn(level: *Level{level}, index: u64) -> {result} {{\n    return {body};\n}};\n"
        ));
    }
    let skeleton = "[_]".repeat(indexes);
    let parameters: String = (0..indexes).map(|index| format!(", index{index}: u64")).collect();
    let result = if indexes == depth + 1 { "u64".to_owned() } else { format!("Level{indexes}") };
    let chained: String = (1..indexes).map(|index| format!("[index{index}]")).collect();
    source.push_str(&format!(
        "\nconst Level0.(_{skeleton}) := fn(level: *Level0{parameters}) -> {result} {{\n    let first := level[index0];\n    return first{chained};\n}};\n"
    ));
    source
}

#[test]
fn r270_family_composite_returns_its_parts_chained_up_to_four_indexes() {
    assert_project_clean(&[(MAIN, GRID)], "a composite index and its parts, a parenthesis breaking the shape");
    let four = levels(4, 4);
    assert_project_clean(&[(MAIN, four.as_str())], "a composite of four indexes");
    let five = levels(4, 5);
    let files = [(MAIN, five.as_str())];
    assert_project_one_error(&files, MAIN, "const Level0.(_[_][_][_][_][_])", "a composite past four indexes");
    let mismatch = GRID.replace(
        "fn(grid: *Grid, row: u64, column: u64) -> u64 {\n    return grid.base + row + column;",
        "fn(grid: *Grid, row: u64, column: u64) -> u32 {\n    return 0;",
    );
    let files = [(MAIN, mismatch.as_str())];
    assert_project_one_error(&files, MAIN, "const Grid.(_[_][_])", "a composite returns what its parts chained would");
    let own_shape = GRID.replace("return grid.base + row + column;", "return grid[row][column];");
    let files = [(MAIN, own_shape.as_str())];
    let error = assert_project_one_error(&files, MAIN, "return grid[row][column];", "a body applying its own shape");
    assert_one_edit(&error, "grid[row][column]", "(grid[row])[column]");
}

/// A scope named `name` declaring the pattern `(scaled _ by _)`.
fn scaled_pattern(name: &str) -> String {
    format!(
        "scope {name};\n\npub const (scaled _ by _) := fn(value: u32, factor: u32) -> u32 {{\n    return value * factor;\n}};\n"
    )
}

#[test]
fn r270_two_imported_patterns_of_one_shape_conflict_at_the_import() {
    let scaling = scaled_pattern("scaling");
    let sizing = scaled_pattern("sizing");
    let one = "scope main;\n\nconst scaling := scope \"scaling\";\n\nconst area := fn() -> u32 {\n    return scaled 3 by 4;\n};\n";
    assert_project_clean(&[(MAIN, one), ("scaling.nl", scaling.as_str())], "a form opens at its leading word");
    let both = "scope main;\n\nconst scaling := scope \"scaling\";\nconst sizing := scope \"sizing\";\n\nconst area := fn() -> u32 {\n    return scaled 3 by 4;\n};\n";
    let files = [(MAIN, both), ("scaling.nl", scaling.as_str()), ("sizing.nl", sizing.as_str())];
    let (code, diagnostics) = project_check(&files);
    assert_eq!((code, diagnostics.len()), (1, 1), "two patterns of one shape are one error: {diagnostics:?}");
    let imports = [
        (MAIN.to_owned(), line_in(&files, MAIN, "const scaling")),
        (MAIN.to_owned(), line_in(&files, MAIN, "const sizing")),
    ];
    let primary = primary_place(&diagnostics[0]).expect("the error has a primary span");
    assert!(imports.contains(&primary), "the error is at an import, never at the use: {primary:?}");
    let reserved =
        "scope main;\n\nconst (while _ until _) := fn(condition: b8, value: u32) -> u32 {\n    return value;\n};\n";
    let files = [(MAIN, reserved)];
    assert_project_one_error(&files, MAIN, "const (while _ until _)", "a prelude keyword opens no other form");
}

const OVERRIDE: &str = r"scope main;
@override_syntax

const (while _ until _) := fn(condition: b8, value: u32) -> u32 {
    return value;
};

const main := fn() {
    let value := while true until 3;
};
";

const PARSING: &str = r#"scope main;

const meta := scope "std/meta";

const Bag := struct {
    count: u32;
};

const (_ in _) := fn(value: u32, bag: *Bag) -> Slice(*u32) {
    return .{};
};

const (twice _ {_}) := fn($count: u32, $body: meta.Code) -> meta.Code {
    return quote {
        $body;
        $body;
    };
};

const main := fn() {
    let bound: u32 = 3;
    let mut count: u32 = 0;
    while count < bound {
        count += 1;
    }
    let ready := count > 1;
    let mut total: u32 = 0;
    if ready { total = 1; } total = 2;
    let bag: Bag = .{ count = 2 };
    for item in (3 in bag) {
        total += *item;
    }
    twice 2 {
        total += 1;
    }
};
"#;

#[test]
fn r270_override_syntax_redefines_a_prelude_form_and_forms_parse_without_types() {
    assert_project_clean(&[(MAIN, OVERRIDE)], "`@override_syntax` on the line after the scope line frees `while`");
    assert_project_clean(
        &[(MAIN, PARSING)],
        "a variable after `<` in a `while`, a statement after a block on its line, `in` in parentheses in a `for` \
         and a block operand",
    );
    let operand = PARSING.replace("    twice 2 {\n        total += 1;\n    }\n", "    twice 2 total;\n");
    let files = [(MAIN, operand.as_str())];
    assert_project_one_error(&files, MAIN, "twice 2 total;", "a declared `{_}` matches only a block");
}

/// A library declaring the form `(retry _ {_})`, R-270.
const TRYING: &str = r#"scope trying;

const meta := scope "std/meta";

pub const (retry _ {_}) := fn($count: u32, $body: meta.Code) -> meta.Code {
    return quote {
        $body;
    };
};
"#;

const FORMS: &str = r#"scope main;

const meta := scope "std/meta";
const trying := scope "trying";

const (when _ {_} otherwise _) := fn(condition: b8, $first: meta.Code, $second: meta.Code) -> meta.Code {
    return quote {
        if $condition {
            $first;
        } else {
            $second;
        }
    };
};

@precedence(.multiply) const (lift _ by _) := fn(value: u32, factor: u32) -> u32 {
    return value * factor;
};

const attempts := fn(retry: u32) -> u32 {
    switch retry {
        case 0: {
            return 1;
        };
        case _: {
            return retry;
        };
    }
};

const pick := fn(ready: b8, other: b8) -> u32 {
    let mut chosen: u32 = 0;
    when ready {
        chosen = 1;
    } otherwise {
        chosen = 2;
    }
    if ready {
        chosen = 3;
    } else if other {
        chosen = 4;
    } else {
        chosen = 5;
    }
    retry 2 {
        chosen += 1;
    }
    let lifted := lift 1 by (2 + 3);
    return chosen + lifted + attempts(chosen);
};
"#;

#[test]
fn r270_forms_open_at_a_leading_word_and_a_block_fills_a_declared_hole() {
    let files = [(MAIN, FORMS), ("trying.nl", TRYING)];
    assert_project_clean(
        &files,
        "a block matching a declared trailing `_`, `else if` nesting, a form's word as a scrutinee before `{` and \
         a trailing hole in parentheses",
    );
    let tighter = FORMS.replace("lift 1 by (2 + 3)", "lift 1 by 2 + 3");
    let files = [(MAIN, tighter.as_str()), ("trying.nl", TRYING)];
    let error = assert_project_one_error(
        &files,
        MAIN,
        "lift 1 by 2 + 3",
        "a declared group tighter than the loosest trailing hole asks for parentheses",
    );
    assert_one_edit(&error, "2 + 3", "(2 + 3)");
    let nested = FORMS.replace(
        "    let mut chosen: u32 = 0;\n",
        "    let mut chosen: u32 = 0;\n    @precedence(.add) const (_ <%> _) := fn(left: u32, right: u32) -> u32 {\n        return left;\n    };\n",
    );
    let files = [(MAIN, nested.as_str()), ("trying.nl", TRYING)];
    assert_project_one_error(&files, MAIN, "const (_ <%> _)", "an operator declaration stands at top level only");
}

/// A library declaring a grid indexed by its parts, `Grid.(_[_])` then `Row.(_[_])`, and by the composite
/// `Grid.(_[_][_])` last, so leaving the composite out moves no other declaration.
const CELLS: &str = r"scope cells;

pub const Row := struct {
    base: u64;
};

pub const Grid := struct {
    base: u64;
};

pub const Grid.(_[_]) := fn(grid: *Grid, row: u64) -> Row {
    return .{ base = grid.base + row };
};

pub const Row.(_[_]) := fn(row: *Row, column: u64) -> u64 {
    return row.base + column;
};

pub const Grid.(_[_][_]) := fn(grid: *Grid, row: u64, column: u64) -> u64 {
    return grid.base + row + column;
};
";

/// The file indexing `cells.Grid`, the same bytes whether `cells` declares the composite or not.
const INDEXING: &str = r#"scope main;

const cells := scope "cells";

const main := fn() {
    let grid: cells.Grid = .{ base = 1 };
    let cell := grid[1][2];
};
"#;

/// `value` with every number outside a span replaced by `null`: the tree's shape and spans, no item ids.
fn without_ids(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(fields) if fields.get("file").is_some_and(serde_json::Value::is_string) => {
            value.clone()
        }
        serde_json::Value::Object(fields) => {
            serde_json::Value::Object(fields.iter().map(|(key, field)| (key.clone(), without_ids(field))).collect())
        }
        serde_json::Value::Array(items) => serde_json::Value::Array(items.iter().map(without_ids).collect()),
        serde_json::Value::Number(_) => serde_json::Value::Null,
        other => other.clone(),
    }
}

/// `nya check main.nl -compiler_dump fold` over `files`: the dump events naming a span of `main.nl`, ids dropped.
fn main_fold(files: &[(&str, &str)]) -> Vec<serde_json::Value> {
    let path = project_path(MAIN);
    let (code, events) = project_events(files, &["check", &path, "-compiler_dump", "fold"]);
    assert_eq!(code, 0, "the grid checks and its fold dumps: {events:?}");
    let folded: Vec<serde_json::Value> = events
        .iter()
        .filter(|event| event["event"] == "dump")
        .filter(|event| event_places(std::slice::from_ref(event)).iter().any(|(file, _)| file == MAIN))
        .map(without_ids)
        .collect();
    assert!(!folded.is_empty(), "the fold dumps `main.nl`'s declarations: {events:?}");
    folded
}

/// The places outside `main.nl` that `nya query definition` names at the `[` of `[2]` in `grid[1][2]`.
fn index_definition(files: &[(&str, &str)]) -> BTreeSet<(String, u64)> {
    let at = location_in(files, MAIN, "[2]", 0);
    let (code, events) = project_events(files, &["query", "definition", "-at", &at]);
    assert_eq!(code, 0, "nya query definition -at {at} answers: {events:?}");
    event_places(&events).into_iter().filter(|(file, _)| file != MAIN).collect()
}

#[test]
fn r270_family_choice_changes_the_call_and_never_the_tree() {
    let composite = [(MAIN, INDEXING), ("cells.nl", CELLS)];
    let partless = CELLS.replace(
        "\npub const Grid.(_[_][_]) := fn(grid: *Grid, row: u64, column: u64) -> u64 {\n    return grid.base + row + column;\n};\n",
        "",
    );
    assert_ne!(partless, CELLS, "the composite is removed");
    let parts = [(MAIN, INDEXING), ("cells.nl", partless.as_str())];
    let whole = ("cells.nl".to_owned(), line_in(&composite, "cells.nl", "pub const Grid.(_[_][_])"));
    assert_eq!(index_definition(&composite), BTreeSet::from([whole]), "the composite answers `grid[1][2]` whole");
    let last = ("cells.nl".to_owned(), line_in(&parts, "cells.nl", "pub const Row.(_[_])"));
    assert_eq!(index_definition(&parts), BTreeSet::from([last]), "without it the parts chain, `[2]` on the `Row`");
    assert_eq!(main_fold(&composite), main_fold(&parts), "the composite and its parts give `grid[1][2]` one tree");
}

const WRONG_LINE: &str = "wrong\n";
const DOUBLE: &str = "const double := fn(value: u32) -> u32 {\n    return value + value;\n};\n\n";

/// Asserts that `source` is one error on line 4 that carries a fix, and returns the source with the fix applied;
/// each caller compares that source with the parentheses it expects.
fn parentheses_fix_assert(platform: &Platform, case: &str, source: &str) -> Vec<u8> {
    let (_, code, diagnostics) = check_run(platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "{case} is one error: {diagnostics:?}");
    let span = primary_span(&diagnostics[0]);
    assert_eq!(span["line"].as_u64(), Some(4), "the error on {case} is at the chain: {span}");
    assert!(!diagnostic_edits(&diagnostics[0]).is_empty(), "the error on {case} carries a fix: {diagnostics:?}");
    edits_apply(source.as_bytes(), &diagnostics[0])
}

/// One chain of two adjacent operators from unrelated groups: its parameters, result type and expression, the two
/// ways parentheses group it, and whether both type, which alone decides that the fixed source checks; R-269 names
/// no grouping the fix must choose.
struct Unrelated {
    parameters: &'static str,
    result: &'static str,
    expression: &'static str,
    left: &'static str,
    right: &'static str,
    both_type: bool,
}

/// Asserts that the fix of `case`'s one error adds the parentheses of one of its two groupings, and, where both
/// type, that the fixed source checks.
fn unrelated_fix_assert(platform: &Platform, case: &Unrelated) {
    let source = function_source(case.parameters, case.result, case.expression);
    let fixed = parentheses_fix_assert(platform, &format!("`{}`", case.expression), &source);
    let fixed = String::from_utf8(fixed).expect("the fixed source is UTF-8");
    let groupings = [case.left, case.right].map(|grouped| function_source(case.parameters, case.result, grouped));
    assert!(groupings.contains(&fixed), "the fix of `{}` groups one pair: {fixed}", case.expression);
    if case.both_type {
        let (_, code, diagnostics) = check_run(platform, fixed.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "the parenthesized `{fixed}` checks: {diagnostics:?}");
    }
}

const AND_THEN_OR: Unrelated = Unrelated {
    parameters: "first: b8, second: b8, third: b8",
    result: "b8",
    expression: "first and second or third",
    left: "(first and second) or third",
    right: "first and (second or third)",
    both_type: true,
};
const OR_THEN_AND: Unrelated = Unrelated {
    parameters: "first: b8, second: b8, third: b8",
    result: "b8",
    expression: "first or second and third",
    left: "(first or second) and third",
    right: "first or (second and third)",
    both_type: true,
};

#[test]
fn r269_std_core_groups_fold_chains_tightest_first() {
    let locals = "    let one: u32 = 1;\n    let two: u32 = 2;\n    let three: u32 = 3;\n    let four: u32 = 4;\n    \
                  let six: u32 = 6;\n    let ten: u32 = 10;\n    let sixty_four: u32 = 64;\n    let yes: b8 = true;\n    \
                  let no: b8 = false;\n";
    let cases: &[(&str, &str)] = &[
        ("(two * three + four) == 10", "multiply over add"),
        ("(two + three * four) == 14", "add under multiply"),
        ("(ten % four + one) == 3", "remainder over add"),
        ("(one + ten % four) == 3", "add under remainder"),
        ("(ten - three - two) == 5", "add folds left"),
        ("(sixty_four / four / two) == 8", "multiply folds left"),
        ("(ten % four * three) == 6", "remainder and multiply fold left"),
        ("(six & three ^ one) == 3", "bit_and over bit_xor"),
        ("(three ^ one | one) == 3", "bit_xor over bit_or"),
        ("(one | six & two) == 3", "bit_or under bit_and"),
        ("one < two == yes", "compare over equal"),
        ("one == one and two < three", "equal over and"),
        ("two >= three or one != two", "compare over or"),
        ("(not yes and no) == no", "not over and"),
        ("not yes or yes", "not over or"),
        ("not one == two", "not under equal"),
        ("(double(two) * three + one) == 13", "calls over every group"),
    ];
    let (source, expected) = report_program(DOUBLE, locals, cases);
    let run = program_run("r269_fold", &source);
    assert!(!run.stdout.contains(WRONG_LINE), "a chain folded against the groups: {}", run.stdout);
    assert_eq!(run, ProgramRun { code: 0, stdout: expected, stderr: String::new() });
}

#[test]
fn r269_comparisons_and_equalities_do_not_chain() {
    let platform = platform_with_std(Seed(0));
    let chained: &[(&str, &str, &str)] = &[
        ("left: u32, middle: u32, right: u32", "b8", "left < middle < right"),
        ("left: u32, middle: u32, right: u32", "b8", "left <= middle >= right"),
        ("left: b8, middle: b8, right: b8", "b8", "left == middle == right"),
        ("left: b8, middle: b8, right: b8", "b8", "left != middle == right"),
    ];
    for (parameters, result, expression) in chained {
        let source = function_source(parameters, result, expression);
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "`{expression}` is one error: {diagnostics:?}");
        let span = primary_span(&diagnostics[0]);
        assert_eq!(span["line"].as_u64(), Some(4), "the error on `{expression}` is at the chain: {span}");
    }
    let related = function_source("left: u32, right: u32, flag: b8", "b8", "left < right == flag");
    let (_, code, diagnostics) = check_run(&platform, related.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "`compare` lies above `equal`: {diagnostics:?}");
}

#[test]
fn r269_unrelated_groups_are_an_error_whose_fix_adds_parentheses() {
    let platform = platform_with_std(Seed(0));
    let unrelated = [
        Unrelated {
            parameters: "value: u32, mask: u32",
            result: "b8",
            expression: "value & mask == 0",
            left: "(value & mask) == 0",
            right: "value & (mask == 0)",
            both_type: false,
        },
        Unrelated {
            parameters: "value: u32, mask: u32",
            result: "b8",
            expression: "value | mask < 8",
            left: "(value | mask) < 8",
            right: "value | (mask < 8)",
            both_type: false,
        },
        Unrelated {
            parameters: "value: u32, mask: u32",
            result: "b8",
            expression: "value ^ mask != 1",
            left: "(value ^ mask) != 1",
            right: "value ^ (mask != 1)",
            both_type: false,
        },
        Unrelated {
            parameters: "value: u32, mask: u32",
            result: "u32",
            expression: "value + mask & 7",
            left: "(value + mask) & 7",
            right: "value + (mask & 7)",
            both_type: true,
        },
        AND_THEN_OR,
        OR_THEN_AND,
    ];
    for case in &unrelated {
        unrelated_fix_assert(&platform, case);
    }
}

#[test]
fn r101_mixing_and_with_or_needs_parentheses() {
    let platform = platform_with_std(Seed(0));
    for case in [&AND_THEN_OR, &OR_THEN_AND] {
        unrelated_fix_assert(&platform, case);
    }
    let clean = [
        "(first and second) or third",
        "first or (second and third)",
        "first and second and third",
        "first or second or third",
    ];
    for expression in clean {
        let source = function_source("first: b8, second: b8, third: b8", "b8", expression);
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "`{expression}` checks: {diagnostics:?}");
    }
}

#[test]
fn r269_grouped_prefix_right_of_a_tighter_infix_is_an_error_offering_parentheses() {
    let platform = platform_with_std(Seed(0));
    let not_right = function_source("left: b8, right: b8", "b8", "left == not right");
    let fixed = parentheses_fix_assert(&platform, "`left == not right`", &not_right);
    assert_eq!(
        String::from_utf8_lossy(&fixed),
        function_source("left: b8, right: b8", "b8", "left == (not right)"),
        "the fix groups the prefix `not`"
    );
    let (_, code, diagnostics) = check_run(&platform, &fixed);
    assert_eq!((code, diagnostics.len()), (0, 0), "`left == (not right)` checks: {diagnostics:?}");
    let range_source = |index: &str| {
        format!("scope main;\n\nconst value := fn(values: u32[4]) -> u64 {{\n    return values[{index}].count;\n}};\n")
    };
    let grouped: &[(&str, &str)] = &[("2 * ..3", "2 * (..3)"), ("1.. * 2", "(1..) * 2")];
    for (index, parenthesized) in grouped {
        let fixed = parentheses_fix_assert(&platform, &format!("`{index}`"), &range_source(index));
        assert_eq!(
            String::from_utf8_lossy(&fixed),
            range_source(parenthesized),
            "the fix of `{index}` groups the range operator"
        );
    }
    let looser = "scope main;\n\nconst value := fn(values: u32[4], start: u64) -> u64 {\n    \
                  return values[start + 2..].count;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, looser.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "`start + 2..` is `(start + 2)..`: {diagnostics:?}");
}
