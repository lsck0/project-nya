//! `for` over ranges, slices and what attaches `walk`, R-059, R-194, R-217, R-236, and the loops and recursion without a
//! limit, R-067.

use harness::sim::Seed;

use crate::lines::line_of;

use super::super::check::{
    assert_checks, assert_one_error_at, assert_one_error_naming, check_error_text, checked, container_check,
    errors_checks_clean, errors_one_error_at, errors_run_prints, platform_with_std, severity_lines, source_line_of,
};

#[test]
fn r059_for_walks_integer_ranges() {
    const RANGE_WALKS: &[u8] = br"scope main;

const total := fn(count: u32) -> u32 {
    let mut sum: u32 = 0;
    for index in 0..count {
        sum = sum + index;
    }
    for index in 0..=count {
        sum = sum + index;
    }
    let again: Range(u32) = (0..count).walk();
    for index in (0..count).walk() {
        sum = sum + index;
    }
    return sum;
};
";
    const RANGE_BINDING_IS_ITS_INTEGER: &[u8] = br"scope main;

const label := fn(count: u32) {
    for index in 0..count {
        let text: String = index;
    }
};
";
    const INCLUSIVE_BINDING_IS_ITS_INTEGER: &[u8] = br"scope main;

const label := fn(count: u32) {
    for index in 0..=count {
        let text: String = index;
    }
};
";
    const FLOAT_RANGE_DOES_NOT_WALK: &[u8] = br"scope main;

const sweep := fn(low: f64, high: f64) {
    for value in low..high {}
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, RANGE_WALKS, "`for` walks `0..count` and `0..=count`, and a range's walk is the range");
    assert_one_error_at(&platform, RANGE_BINDING_IS_ITS_INTEGER, 5, "a `u32` range binding used as a `String`");
    assert_one_error_at(&platform, INCLUSIVE_BINDING_IS_ITS_INTEGER, 5, "a `u32` `..=` binding used as a `String`");
    assert_one_error_naming(
        &platform,
        FLOAT_RANGE_DOES_NOT_WALK,
        (4, 5),
        "walk",
        "`for` over a `Range(f64)`, which walks no float, an error at the `for`",
    );
}

#[test]
fn r059_for_walks_a_type_attaching_walk() {
    const ATTACHED_WALK: &[u8] = br"scope main;

const Team := struct {
    size: u32;
};

const Team.walk := fn(team: *Team) -> Range(u32) {
    return 0..team.size;
};

const total := fn(count: u32) -> u32 {
    let mut sum: u32 = 0;
    let team: Team = .{ size = count };
    for member in team {
        sum = sum + member;
    }
    return sum;
};
";
    const WALK_MISSING: &[u8] = br"scope main;

const Team := struct {
    size: u32;
};

const total := fn(team: Team) -> u32 {
    for member in team {}
    return team.size;
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, ATTACHED_WALK, "`for` walks a `Team` through the `walk` it attaches");
    assert_one_error_naming(
        &platform,
        WALK_MISSING,
        (8, 5),
        "walk",
        "`for` over a type that attaches no `walk`, an error at the `for`",
    );
}

#[test]
fn r059_for_walks_a_character_range() {
    const CHARACTER_RANGE_WALKS: &[u8] = br"scope main;

const last := fn() -> char {
    let mut found: char = 'a';
    for letter in 'a'..='z' {
        found = letter;
    }
    return found;
};
";
    const CHARACTER_BINDING_IS_ITS_CHAR: &[u8] = br"scope main;

const label := fn() {
    for letter in 'a'..='z' {
        let code: u32 = letter;
    }
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, CHARACTER_RANGE_WALKS, "`for` walks the `RangeInclusive(char)` of `'a'..='z'`");
    assert_one_error_at(&platform, CHARACTER_BINDING_IS_ITS_CHAR, 5, "a `char` range binding used as a `u32`");
}

#[test]
fn r059_for_walks_a_slice_yielding_element_pointers() {
    const SLICE_WALKS: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const total := fn(readings: Slice(*Reading)) -> s64 {
    let mut sum: s64 = 0;
    for reading in readings {
        let pointer: *Reading = reading;
        sum = sum + pointer.value;
    }
    return sum;
};

const clear := fn(readings: Slice(*mut Reading)) {
    for reading in readings {
        let pointer: *mut Reading = reading;
        pointer.value = 0;
    }
};
";
    const SLICE_BINDING_IS_ITS_ELEMENT: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const label := fn(readings: Slice(*Reading)) {
    for reading in readings {
        let text: String = reading.value;
    }
};
";
    const SLICE_READ_ONLY: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const clear := fn(readings: Slice(*Reading)) {
    for reading in readings {
        reading.value = 0;
    }
};
";
    const SLICE_BINDING_IS_NOT_MUT: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const label := fn(readings: Slice(*Reading)) {
    for reading in readings {
        let copy: *mut Reading = reading;
    }
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, SLICE_WALKS, "`for` walks a `Slice(*Reading)` and writes through a `Slice(*mut Reading)`");
    assert_one_error_at(
        &platform,
        SLICE_BINDING_IS_ITS_ELEMENT,
        10,
        "a `*Reading` binding's `s64` field as a `String`",
    );
    assert_one_error_naming(
        &platform,
        SLICE_READ_ONLY,
        (10, 9),
        "`reading`",
        "a write through a `Slice(*Reading)` binding names the binding",
    );
    assert_one_error_naming(
        &platform,
        SLICE_BINDING_IS_NOT_MUT,
        (10, 34),
        "`*mut Reading`",
        "a `*Reading` binding taken as a `*mut Reading` names the type it needs",
    );
}

#[test]
fn r067_recursion_and_unbounded_loops_warn_unless_limited() {
    let unbounded = r#"scope main;

const countdown := fn(remaining: u32) -> u32 {
    if remaining == 0 {
        return 0;
    }
    return countdown(remaining - 1) + 1;
};

const spin := fn() {
    let mut running: b8 = true;
    while running {
        running = false;
    }
    loop {
        break;
    }
};
"#;
    let (code, diagnostics) = checked(unbounded);
    assert_eq!(code, 0, "warnings compile: {diagnostics:?}");
    let lines = severity_lines(&diagnostics);
    assert_eq!(lines.len(), 3, "the recursion, the `while` and the `loop` each warn once: {diagnostics:?}");
    assert!(lines.iter().all(|(severity, _)| severity == "warning"), "{diagnostics:?}");
    for needle in ["while running", "loop {"] {
        let line = Some(source_line_of(unbounded, needle));
        assert!(lines.iter().any(|(_, at)| *at == line), "a warning stands at `{needle}` as written: {diagnostics:?}");
    }
    let recursion =
        [Some(source_line_of(unbounded, "const countdown")), Some(source_line_of(unbounded, "return countdown("))];
    assert_eq!(
        lines.iter().filter(|(_, at)| recursion.contains(at)).count(),
        1,
        "the recursion's warning stands at `countdown`'s declaration or its recursive call: {diagnostics:?}"
    );
    let bounded = r#"scope main;

const countdown := fn(remaining: u32) -> u32
limit depth 8
{
    if remaining == 0 {
        return 0;
    }
    return countdown(remaining - 1) + 1;
};

const descend := fn(remaining: u32) -> u32
requires remaining < 100 and remaining != 50
limit depth 100
{
    if remaining == 0 {
        return 0;
    }
    return descend(remaining - 1) + 1;
};

const twice := fn(remaining: u32) -> u32
limit depth 8 and calls 1000
{
    if remaining == 0 {
        return 0;
    }
    return twice(remaining - 1) + 1;
};

const forever := fn(remaining: u32) -> u32
limit none
{
    if remaining == 0 {
        return 0;
    }
    return forever(remaining - 1) + 1;
};

const spin := fn() {
    let mut running: b8 = true;
    while running limit iterations 4 {
        running = false;
    }
    loop limit none {
        break;
    }
};
"#;
    let (code, diagnostics) = checked(bounded);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "a bound or `limit none` marks each place, entries join with `and`, and `limit` stands on the line after \
         `requires`: {diagnostics:?}"
    );
}

const RANGES: &str = r#"scope main;

const bytes := fn() -> RangeInclusive(u8) {
    return 0..=255;
};

const counts := fn(end: u64) -> Range(u64) {
    return 0..end;
};

const lanes := fn(low: f32x4, high: f32x4) -> Range(f32x4) {
    return low..high;
};

const letters := fn() -> u32 {
    let mut total: u32 = 0;
    for letter in 'a'..='z' {
        total = total + 1;
    }
    return total;
};
"#;

const RANGE_CHARACTER_EXCLUSIVE: &str = r#"scope main;

const letters := fn() -> u32 {
    let mut total: u32 = 0;
    for letter in 'a'..'z' {
        total = total + 1;
    }
    return total;
};
"#;

const RANGE_TEXT: &str = r#"scope main;

const words := fn() -> Range(String) {
    return "a".."b";
};
"#;

const RANGE_FLOAT_INDEX: &str = r#"scope main;

const front := fn(values: Slice(*u32)) -> Slice(*u32) {
    return values[0.0..1.0];
};
"#;

/// `a..b` and `a..=b` are `language/core`'s generic operators over `Addable` types, the numbers and the vectors,
/// returning `Range(T)` and `RangeInclusive(T)`, so `0..=255` over `u8` is a value and `f32x4` makes a range; `walk`
/// takes an `Integer` range, or a `char` one only through `..=`, and indexing over a range requires `Integer`, R-236.
#[test]
fn r236_ranges_are_std_generic_operators_over_addable_types() {
    errors_one_error_at(RANGE_CHARACTER_EXCLUSIVE, "for letter in 'a'..'z'", &[], "`..` over `char` walks not");
    errors_one_error_at(RANGE_TEXT, "return \"a\"..\"b\";", &["Addable"], "`String` is not `Addable`");
    errors_one_error_at(RANGE_FLOAT_INDEX, "values[0.0..1.0]", &["Integer"], "an `f64` range indexes not");
    errors_checks_clean(RANGES, "ranges over `u8`, `u64`, `f32x4` and `char`");
}

const OWN_WALK_AND_PIPE: &str = r#"scope main;

const io := scope "std/io";

const Countdown := struct {
    remaining: u32;
};

const Countdown.walk := fn(countdown: Countdown) -> Countdown {
    return countdown;
};

const Countdown.next := fn(state: *mut Countdown) -> ?u32 {
    if state.remaining == 0 {
        return .none;
    }
    state.remaining = state.remaining - 1;
    return state.remaining;
};

const doubled := fn(value: u32) -> u32 {
    return value * 2;
};

const added := fn(value: u32, amount: u32) -> u32 {
    return value + amount;
};

const main := fn() {
    let start: Countdown = .{ remaining = 3 };
    let mut total: u32 = 0;
    for left in start {
        total = total + left;
    }
    let piped := total |> doubled |> added(1);
    if piped == 7 {
        io.println("walked 2, 1, 0 and piped to 7");
    } else {
        io.println("wrong");
    }
};
"#;

/// `for` takes any type that attaches `walk`, a program's own `Countdown` among them, and `|>` any call, a program's
/// own functions among them, a bare step called with the piped value alone, R-236, R-194, R-218.
#[test]
fn r236_for_takes_any_type_attaching_walk_and_pipe_any_call() {
    errors_run_prints("r236_own_walk", OWN_WALK_AND_PIPE, "walked 2, 1, 0 and piped to 7\n");
}

/// `std`'s walks over a `*mut` array and a `Slice(*mut u32)` yield `*mut u32` entries, R-194, written through.
const WRITING_WALKS: &str = r#"scope main;

const double_slice := fn(values: Slice(*mut u32)) {
    for value in values {
        *value *= 2;
    }
};

const main := fn() {
    let mut values: u32[3] = .{ 1, 2, 3 };
    for value in &mut values {
        *value *= 2;
    }
    double_slice(values[..]);
};
"#;

/// `values[..]` on a `let mut` array is a reading `Slice(*u32)`, R-278, so its walk yields `*u32`, never written.
const READING_WALK: &str = r#"scope main;

const main := fn() {
    let mut values: u32[3] = .{ 1, 2, 3 };
    let view := values[..];
    for value in view {
        *value *= 2;
    }
};
"#;

#[test]
fn r194_for_over_a_mut_container_yields_the_mut_entries_its_next_returns() {
    let (code, diagnostics) = container_check(WRITING_WALKS);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "a walk over `&mut values` or a `Slice(*mut u32)` yields `*mut u32` entries: {diagnostics:?}"
    );
    let (code, diagnostics) = container_check(READING_WALK);
    assert_eq!((code, diagnostics.len()), (1, 1), "a walk over a `Slice(*u32)` yields `*u32`: {diagnostics:?}");
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(line_of(READING_WALK.as_bytes(), "*value *= 2;")),
        "the error is at the write: {diagnostics:?}"
    );
}

const LAST_ITEM: &str = r#"scope main;

const .{ iter } := scope "std";

const last_item := fn(walk: $W, fallback: W.Item) -> W.Item {
    let mut last := fallback;
    for item in walk {
        last = item;
    }
    return last;
};

const first_item := fn(walk: $W) -> ?W.Item {
    let mut state := walk;
    return state.next();
};

const main := fn() {
    let numbers: Range(s32) = 0..5;
    let values: s32[3] = .{ 4, 5, 6 };
    let text: String = "nya";
    BINDING
};
"#;

/// One binding per walk and adapter of R-217: `first_item` returns `?W.Item`, so each binding checks only when the
/// walk's `Item` is the type its `next` yields.
const ITEM_BINDINGS: &[&str] = &[
    "let mapped: ?s32 = first_item(numbers |> iter.map(fn(n) n * 10));",
    "let filtered: ?s32 = first_item(numbers |> iter.filter(fn(n) n > 2));",
    "let filter_mapped: ?s32 = first_item(numbers |> iter.filter_map(fn(n: s32) -> ?s32 { return n; }));",
    "let flat_mapped: ?s32 = first_item(numbers |> iter.flat_map(fn(n) 0..n));",
    "if let .some((index, value)) := first_item(numbers |> iter.enumerate()) { _ = index; let number: s32 = value; }",
    "if let .some((left, right)) := first_item(numbers |> iter.zip(numbers)) { let both: s32 = left + right; }",
    "let chained: ?s32 = first_item(numbers |> iter.chain(numbers));",
    "let taken: ?s32 = first_item(numbers |> iter.take(2));",
    "let skipped: ?s32 = first_item(numbers |> iter.skip(2));",
    "let taken_while: ?s32 = first_item(numbers |> iter.take_while(fn(n) n < 3));",
    "let skipped_while: ?s32 = first_item(numbers |> iter.skip_while(fn(n) n < 3));",
    "let stepped: ?s32 = first_item(numbers |> iter.step(2));",
    "let reversed: ?s32 = first_item(numbers |> iter.reverse());",
    "if let .some(chunk) := first_item(values[..] |> iter.chunks(2)) { let size: u64 = chunk.count; }",
    "if let .some(part) := first_item(values[..] |> iter.windows(2)) { let size: u64 = part.count; }",
    "let scanned: ?s32 = first_item(numbers |> iter.scan(0, fn(total, n) total + n));",
    "let ranged: ?s32 = first_item(numbers);",
    "let sliced: ?*s32 = first_item(values[..]);",
    "if let .some(value) := first_item(values.walk()) { let number: s32 = value; }",
    "let character: ?char = first_item(text);",
    "let last: s32 = last_item(numbers |> iter.map(fn(n) n * 10), 0);",
];

#[test]
fn r217_every_walk_and_adapter_attaches_its_item() {
    let typed = LAST_ITEM.replace("BINDING", &ITEM_BINDINGS.join("\n    "));
    let (code, diagnostics) = container_check(&typed);
    assert_eq!((code, diagnostics.len()), (0, 0), "`W.Item` is the type each walk's `next` yields: {diagnostics:?}");
    let mistyped = LAST_ITEM.replace("BINDING", "let wrong: String = last_item(numbers |> iter.map(fn(n) n * 10), 0);");
    let (code, diagnostics) = container_check(&mistyped);
    assert_eq!((code, diagnostics.len()), (1, 1), "a map's `Item` of `s32` is no `String`: {diagnostics:?}");
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(line_of(mistyped.as_bytes(), "let wrong: String")),
        "the error is at the binding: {diagnostics:?}"
    );
}

/// An operator of `std` over a type that waits for a later phase is none of a range's, so the import refuses no range.
#[test]
fn a_range_stands_in_a_file_that_imports_an_operator_over_a_type_of_a_later_phase() {
    for scope in ["std", "std/iter", "std/sql", "std/gpu", "std/text", "std/index"] {
        let source = format!(
            "scope main;\n\nconst imported := scope \"{scope}\";\n\n\
             const f := fn() -> u32 {{\n    let mut sum: u32 = 0;\n    for i in 0 .. 4 {{ sum += i; }}\n    \
             for i in 0 ..= 4 {{ sum += i; }}\n    return sum;\n}};\n"
        );
        assert_checks(&platform_with_std(Seed(0)), source.as_bytes(), scope);
    }
    for used in ["fn(a: index.Index(u32, u32)) { let r := a .. a; }", "index.Index"] {
        let source = format!("scope main;\n\nconst index := scope \"std/index\";\nconst f := {used};\n");
        let (code, error) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(code, 2, "{used}: {error}");
        assert!(error.contains("not supported yet: P5"), "{used}: {error}");
    }
}
