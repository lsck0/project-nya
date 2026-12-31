//! `check/uses.rs` and `check/candidates.rs` of `crates/frontend/src/`: two-pass overload resolution by parameter
//! types, its second tier of conversions and postponed arguments, R-186, R-282, R-279, R-031, R-283, R-313; operators
//! as functions, attached functions and the visibility of attachments, R-185, R-192, R-222; each resolved by `nya
//! check` or answered by `nya query` over the simulated platform; one golden fixture per resolution niche of R-282, and
//! the metamorphic shuffle, a program whose declarations are reordered by seed resolving as the original does. A case a
//! later phase brings is listed with that phase in `tests/requirements.toml`: floats with R-043 at P3, a conversion's
//! `requires` with R-082 at P5, tuples with R-213 at P6. Indexing's reading and writing overloads chosen by the place,
//! an index returning a value, the integer types an index takes and the types of ranges, R-278, through `nya check`.
//! P6's part of R-186 and R-282, return types: the result-type sets bottom up, the expected type top down.

use std::collections::BTreeSet;
use std::sync::Arc;

use harness::sim::{Platform, Random, Seed, SeededTest, SimulatedConsole, seeded_run};
use serde_json::Value;

use super::check::{
    MAIN, MONEY, NUMBERS, SCALE, SOURCE_PATH, assert_checks, assert_one_error, assert_one_error_at,
    assert_project_clean, assert_project_one_error, check_run, error_at, error_line, event_places, line_containing,
    line_in, location_in, names_all, place, platform_with_std, primaries, primary_site, project_check, project_events,
    project_located, run_output, span_places, with_main, with_meta,
};

const R186_BY_PARAMETERS: &str = r#"scope main;

const describe := fn(value: u32) -> b8 {
    return value == 0;
};

const describe := fn(value: String) -> String {
    return value;
};

const use_describe := fn(count: u32, name: String) {
    let empty := describe(count);
    let empty_flag: b8 = empty;
    let label := describe(name);
    let label_text: String = label;
    let literal := describe(3);
    let literal_flag: b8 = literal;
    let mismatch: String = describe(count);
};
"#;

#[test]
fn r186_overloads_resolve_by_parameter_types() {
    let files = [(MAIN, R186_BY_PARAMETERS)];
    let why = "each call takes the overload its argument fits, a literal the u32 one, whose b8 is no String";
    assert_project_one_error(&files, MAIN, "let mismatch", why);
}

const R186_DUPLICATES: &str = r#"scope main;

const twice := fn(value: u32) -> u32 {
    return value + value;
};

const twice := fn(count: u32) -> u32 {
    return count * 2;
};

const bound := 3;

const bound := fn() -> u32 {
    return 3;
};
"#;

#[test]
fn r186_duplicate_declaration_is_one_error_naming_both() {
    let files = [(MAIN, R186_DUPLICATES)];
    let at = |needle| place(&files, MAIN, needle);
    let (code, located, _) = project_located(&files);
    let expected = vec![
        error_at(at("fn(count: u32)"), &[at("fn(value: u32)"), at("fn(count: u32)")]),
        error_at(at("const bound := fn"), &[at("const bound := 3"), at("const bound := fn")]),
    ];
    assert_eq!((code, located), (1, expected), "equal parameter types, and a constant beside a function");
}

const R186_NONE_OR_SEVERAL: &str = r#"scope main;

const describe := fn(value: u32) -> b8 {
    return value == 0;
};

const describe := fn(value: u64) -> b8 {
    return value == 0;
};

const use_describe := fn(flag: b8, small: u8) {
    let none := describe(flag);
    let several := describe(small);
};
"#;

#[test]
fn r186_use_fitting_none_or_several_is_an_error_naming_the_candidates() {
    let files = [(MAIN, R186_NONE_OR_SEVERAL)];
    let at = |needle| place(&files, MAIN, needle);
    let candidates = [at("fn(value: u32)"), at("fn(value: u64)")];
    let (code, located, _) = project_located(&files);
    let expected = vec![
        error_at(at("let none"), &[candidates[0].clone(), candidates[1].clone(), at("let none")]),
        error_at(at("let several"), &[candidates[0].clone(), candidates[1].clone(), at("let several")]),
    ];
    assert_eq!((code, located), (1, expected), "a b8 fits neither, a u8 widens into both and no fit is closer");
}

const R186_LITERALS_AND_DEFAULTS: &str = r#"scope main;

const SpawnOptions := struct {
    name: String;
};

const spawn := fn(name: String) -> b8 {
    return name.count == 0;
};

const spawn := fn(options: SpawnOptions) -> String {
    return options.name;
};

const heal := fn(amount: u32) -> b8 {
    return amount == 0;
};

const heal := fn(amount: u32, bonus: u32 = 1) -> String {
    return "healed";
};

const use_overloads := fn(label: String) {
    let spawned := spawn(.{ name = label });
    let spawned_text: String = spawned;
    let healed := heal(5, 2);
    let healed_text: String = healed;
    let ambiguous := heal(5);
};
"#;

#[test]
fn r186_inferred_literal_excludes_and_defaults_are_ambiguous_only_at_the_call() {
    let files = [(MAIN, R186_LITERALS_AND_DEFAULTS)];
    let at = |needle| place(&files, MAIN, needle);
    let (code, located, _) = project_located(&files);
    let expected = vec![error_at(
        at("let ambiguous"),
        &[at("fn(amount: u32) -> b8"), at("fn(amount: u32, bonus"), at("let ambiguous")],
    )];
    assert_eq!(
        (code, located),
        (1, expected),
        "`.{{ name }}` builds no String; only `heal(5)` cannot tell the two apart"
    );
}

const R186_RECEIVERS: &str = r#"scope main;

const Entity := struct {
    health: u32;
};

const Slice.damage := fn(entities: Slice(*mut Entity), amount: u32) -> String {
    return "batch";
};

const Entity.damage := fn(entity: *mut Entity, amount: u32) -> b8 {
    entity.health = entity.health - amount;
    return entity.health == 0;
};

const use_damage := fn(entity: *mut Entity, entities: Slice(*mut Entity)) {
    let one := entity.damage(10);
    let one_flag: b8 = one;
    let many := entities.damage(10);
    let many_text: String = many;
    let one_text: String = entity.damage(10);
};
"#;

#[test]
fn r186_value_and_batch_receivers_are_two_attachments() {
    let files = [(MAIN, R186_RECEIVERS)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "let one_text")]),
        "each call finds only the attachment its receiver's type holds, the value one giving a b8"
    );
}

const R186_GAME: &str = r#"scope game;

pub const describe := fn(value: u32) -> b8 {
    return value == 0;
};

pub const describe := fn(value: String) -> String {
    return value;
};
"#;

const R186_WHOLE_SET: &str = r#"scope main;

const .{ describe } := scope "game";

const use_describe := fn(name: String) {
    let counted: b8 = describe(3);
    let named: String = describe(name);
    let mismatch: String = describe(4);
};
"#;

#[test]
fn r186_name_imported_takes_its_whole_overload_set() {
    let files = [(MAIN, R186_WHOLE_SET), ("game.nl", R186_GAME)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "let mismatch")]),
        "`.{{ describe }}` binds both overloads, each call resolving through the import"
    );
}

const R186_FIRST: &str = r#"scope first;

pub const spawn := fn(name: String) -> b8 {
    return name.count == 0;
};
"#;

const R186_SECOND: &str = r#"scope second;

pub const spawn := fn(count: u32) -> b8 {
    return count == 0;
};
"#;

const R186_TWO_SCOPES: &str = r#"scope main;

const .{ spawn } := scope "first";
const .{ spawn } := scope "second";

const use_spawn := fn() -> b8 {
    return spawn(3);
};
"#;

#[test]
fn r186_name_bound_from_two_scopes_is_an_error_naming_both() {
    let files = [(MAIN, R186_TWO_SCOPES), ("first.nl", R186_FIRST), ("second.nl", R186_SECOND)];
    let at = |needle| place(&files, MAIN, needle);
    let (code, located, _) = project_located(&files);
    let expected = vec![error_at(at("scope \"second\""), &[at("scope \"first\""), at("scope \"second\"")])];
    assert_eq!((code, located), (1, expected), "only the declaring scope adds to a set");
}

const R186_FREE_AND_ATTACHED: &str = r#"scope main;

const Money := struct {
    cents: u64;
};

const Money.(_ + _) := fn(left: Money, right: Money) -> Money {
    return .{ cents = left.cents + right.cents };
};

const (_ + _) := fn(left: Money, right: Money) -> Money {
    return .{ cents = left.cents + right.cents + 1 };
};
"#;

const R186_FREE_AND_ATTACHED_USE: &str = r#"
const use_money := fn(left: Money, right: Money) {
    let total := left + right;
};
"#;

#[test]
fn r186_free_and_attached_operator_over_one_tuple_is_an_error_only_at_a_use() {
    let files = [(MAIN, R186_FREE_AND_ATTACHED)];
    assert_project_clean(&files, "no use sees both `+` over (Money, Money), so nothing is an error");
    let source = format!("{R186_FREE_AND_ATTACHED}{R186_FREE_AND_ATTACHED_USE}");
    let files = [(MAIN, source.as_str())];
    let at = |needle| place(&files, MAIN, needle);
    let (code, located, _) = project_located(&files);
    let expected = vec![error_at(at("let total"), &[at("const Money.(_ + _)"), at("const (_ + _)"), at("let total")])];
    assert_eq!((code, located), (1, expected), "the use sees both, and the error names the free and the attached one");
}

const R282_PER_NODE: &str = r#"scope main;

const Wide := struct {
    value: u64;
};

@implicit
const to_wide := fn(value: u32) -> Wide {
    return .{ value = value };
};

const choose := fn(value: Wide) -> Wide {
    return value;
};

const choose := fn(value: u64) -> String {
    return "u64";
};

const wrap := fn(value: Wide) -> Wide {
    return value;
};

const use_choose := fn() {
    let chosen := choose(3);
    let chosen_text: String = chosen;
    let wrapped := wrap(3);
    let wrapped_back: Wide = wrapped;
    let chosen_wide: Wide = chosen;
};
"#;

#[test]
fn r282_second_tier_is_tried_per_node_only_where_nothing_fits_exactly() {
    let files = [(MAIN, R282_PER_NODE)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "let chosen_wide")]),
        "`choose(3)` takes u64 over the conversion into Wide, its String no Wide; `wrap(3)` alone converts"
    );
}

const R282_WIDENING: &str = r#"scope main;

const scale := fn(value: s16) -> s16 {
    return value;
};

const scale := fn(value: s32) -> s32 {
    return value;
};

const use_widening := fn(factor: s16, narrow: u32, wide: u64) {
    let product := scale(3) * factor;
    let product_back: s16 = product;
    let alone := scale(3);
    let alone_narrow: s16 = alone;
    let sum := narrow + wide;
    let sum_narrow: u32 = sum;
    let from_set: s64 = scale(3);
};
"#;

#[test]
fn r282_widening_joins_operands_and_never_chooses_an_overload() {
    let files = [(MAIN, R282_WIDENING)];
    let at = |needle| place(&files, MAIN, needle);
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (
            1,
            vec![
                error_line(&files, MAIN, "let alone_narrow"),
                error_line(&files, MAIN, "let sum_narrow"),
                error_line(&files, MAIN, "let from_set"),
            ]
        ),
        "`scale(3) * factor` is s16; `scale(3)` alone defaults to s32; mixed widths take u64; an s64 both members of \
         the set widen to picks neither"
    );
    let set = error_at(at("let from_set"), &[at("fn(value: s16)"), at("fn(value: s32)"), at("let from_set")]);
    assert_eq!(located[2], set, "the set's error names both candidates");
}

const R282_FLOAT_WIDENING: &str = r#"scope main;

const root := fn(value: f32) -> f32 {
    return value;
};

const root := fn(value: f64) -> f64 {
    return value;
};

const use_widening := fn(ratio: f32) {
    let product := root(2.0) * ratio;
    let product_back: f32 = product;
    let alone := root(2.0);
    let alone_narrow: f32 = alone;
};
"#;

#[test]
fn r282_float_operand_set_fits_exactly_and_a_float_literal_defaults_to_f64() {
    let files = [(MAIN, R282_FLOAT_WIDENING)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "let alone_narrow")]),
        "`root(2.0) * ratio` takes the f32 overload, R-282; `root(2.0)` alone defaults to f64"
    );
}

const R282_THROUGH_OPERATOR: &str = r#"scope main;

const Narrow := struct {
    value: u32;
};

const Wide := struct {
    value: u64;
};

@implicit
const to_wide := fn(narrow: Narrow) -> Wide {
    return .{ value = narrow.value };
};

const Narrow.(_ * _) := fn(left: Narrow, right: Narrow) -> Narrow {
    return .{ value = left.value * right.value };
};

const Wide.(_ * _) := fn(left: Wide, right: Wide) -> String {
    return "wide";
};

const product := fn(left: Narrow, right: Narrow, a: u32, b: u32) -> Wide {
    let t: u64 = a * b;
    let wide: Wide = left * right;
    let text: String = left * right;
    return wide;
};
"#;

#[test]
fn r282_expected_type_does_not_reach_through_an_operator() {
    let files = [(MAIN, R282_THROUGH_OPERATOR)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "let text")]),
        "`a * b`'s product widens into u64; `left * right` multiplies as Narrow, then converts to Wide, and a Narrow \
         is no String"
    );
}

const R282_DERIVATIONS: &str = r#"scope main;

const inner := fn(value: ?u32) -> u64 {
    return 1;
};

const inner := fn(value: ?u16) -> u64 {
    return 2;
};

const outer := fn(value: u64) -> b8 {
    return value == 1;
};

const use_derivations := fn() {
    let result := outer(inner(.none));
};
"#;

#[test]
fn r282_one_candidate_reached_by_two_derivations_is_ambiguous() {
    let files = [(MAIN, R282_DERIVATIONS)];
    let at = |needle| place(&files, MAIN, needle);
    let (code, located, _) = project_located(&files);
    let expected = vec![error_at(at("let result"), &[at("fn(value: ?u32)"), at("fn(value: ?u16)"), at("let result")])];
    assert_eq!((code, located), (1, expected), "one `outer` under two choices of `inner`");
}

const R282_FREE_RESULT: &str = r#"scope main;

const Box := struct(T: type) {
    value: T;
};

const box := fn(value: $T) -> Box(T) {
    return .{ value = value };
};

const first_of := fn(left: Box($T), right: Box(T)) -> T {
    return left.value;
};

const use_boxes := fn(first: Box(u32)) {
    let total := first_of(first, box(80));
    let total_back: u32 = total;
    let signed: s32 = first_of(first, box(80));
};
"#;

#[test]
fn r282_call_binding_a_free_variable_from_its_result_checks_once_earlier_arguments_bind_it() {
    let files = [(MAIN, R282_FREE_RESULT)];
    let why = "`box(80)` builds a Box(u32) once `first` binds T, never a Box(s32), and the u32 result is no s32";
    assert_one_error(project_check(&files), &files, MAIN, "let signed", why);
}

const R282_LITERAL_DEFAULTS: &str = r#"scope main;

const describe := fn(value: u32) -> b8 {
    return value == 0;
};

const describe := fn(value: s32) -> String {
    return "s32";
};

const Money := struct {
    cents: u64;
};

const Money.(_ * _) := fn(money: Money, factor: u32) -> b8 {
    return factor == 0;
};

const Money.(_ * _) := fn(money: Money, factor: s32) -> String {
    return "s32";
};

const use_describe := fn(money: Money) {
    let chosen := describe(3);
    let chosen_text: String = chosen;
    let chosen_flag: b8 = chosen;
    let product := money * 3;
    let product_text: String = product;
    let product_flag: b8 = product;
};
"#;

#[test]
fn r282_literals_take_their_defaults_once_where_only_they_tell_candidates_apart() {
    let files = [(MAIN, R282_LITERAL_DEFAULTS)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "let chosen_flag"), error_line(&files, MAIN, "let product_flag")]),
        "`describe(3)` and `money * 3` over u32 and s32 take the s32 one alike"
    );
}

const R282_DISTINCT_CLASS: &str = r#"scope main;

const Meters := distinct u32;

const Seconds := distinct u64;

const pick := fn(length: Meters) -> b8 {
    return length == Meters.(0);
};

const pick := fn(label: String) -> String {
    return label;
};

const wait := fn(duration: Seconds) -> Seconds {
    return duration;
};

const use_distinct := fn() {
    let flag: b8 = pick(3);
    let waited: Seconds = wait(5);
    let mismatch: String = pick(4);
};
"#;

#[test]
fn r282_integer_literal_class_holds_every_distinct_integer() {
    let files = [(MAIN, R282_DISTINCT_CLASS)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "let mismatch")]),
        "an integer literal fits `Meters` and `Seconds`, no list naming them, and the Meters overload gives a b8"
    );
}

const R282_MUTABILITY_PAIR: &str = r#"scope main;

const peek := fn(values: Slice(*u32)) -> u32 {
    return values[0];
};

const peek := fn(values: Slice(*mut u32)) -> u32 {
    values[0] = 0;
    return 0;
};

const measure := fn(values: $S) -> u64 {
    return 1;
};

const use_pair := fn() {
    let mut buffer: u32[3] = .{ 1, 2, 3 };
    let read: u32 = peek(buffer[..]);
    let view := buffer[..];
    let writer: Slice(*mut u32) = view;
    let measured := measure(buffer[..]);
};
"#;

#[test]
fn r282_reading_and_writing_pair_resolves_to_the_reading_one() {
    let files = [(MAIN, R282_MUTABILITY_PAIR)];
    let (code, located, diagnostics) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "let writer"), error_line(&files, MAIN, "let measured")]),
        "a pair differing only in mutability resolves to the reading one: `peek` is no ambiguity, and `buffer[..]` on a \
         `let mut` array is a `Slice(*u32)`, R-278; a `$S` both members fit is an error"
    );
    let measured_line = place(&files, MAIN, "let measured").1;
    let measured = diagnostics
        .iter()
        .find(|diagnostic| {
            diagnostic["spans"].as_array().is_some_and(|spans| {
                spans.iter().any(|span| span["primary"] == true && span["line"].as_u64() == Some(measured_line))
            })
        })
        .expect("the error at `measure`");
    let edits = measured["edits"].as_array().cloned().unwrap_or_default();
    let typed_let = edits.iter().any(|edit| edit["text"].as_str().is_some_and(|text| text.contains(": Slice(*u32) =")));
    assert!(typed_let, "the fix is a typed `let`: {edits:?}");
}

const R282_MISSING_MUT: &str = r#"scope main;

const fill := fn(values: Slice(*mut u32)) {
    values[0] = 1;
};

const use_fill := fn() {
    let values: u32[3] = .{ 1, 2, 3 };
    fill(values[..]);
    let mut writable: u32[3] = .{ 1, 2, 3 };
    fill(writable[..]);
};
"#;

#[test]
fn r282_only_fit_needing_mut_names_the_value() {
    let files = [(MAIN, R282_MISSING_MUT)];
    let why = "the reading slice of a plain local fits no *mut";
    let error = assert_project_one_error(&files, MAIN, "fill(values[..])", why);
    let message = error["message"].as_str().unwrap_or_default();
    assert!(message.contains("`values` must be `let mut`"), "the error names the value: {message}");
}

const R313_NAMES_AS_VALUES: &str = r#"scope main;

const is_small := fn(value: u32) -> b8 {
    return value < 10;
};

const is_small := fn(value: String) -> b8 {
    return value.count < 10;
};

const apply := fn(predicate: fn(value: u32) -> b8, value: u32) -> b8 {
    return predicate(value);
};

const use_names := fn(count: u32, left: u32, right: u32) {
    let small := apply(is_small, count);
    let chosen: fn(value: u32) -> b8 = is_small;
    let less: fn(left: u32, right: u32) -> b8 = (_ < _);
    let ordered := less(left, right);
};
"#;

const R313_UNDECIDED: &str = r#"scope main;

const is_small := fn(value: u32) -> b8 {
    return value < 10;
};

const is_small := fn(value: String) -> b8 {
    return value.count < 10;
};

const apply := fn(predicate: fn(value: u32) -> b8) -> b8 {
    return predicate(3);
};

const apply := fn(predicate: fn(value: String) -> b8) -> b8 {
    return predicate("rat");
};

const use_names := fn() {
    let result := apply(is_small);
    let chosen := is_small;
};
"#;

#[test]
fn r313_names_as_values_are_postponed_arguments() {
    let files = [(MAIN, R313_NAMES_AS_VALUES)];
    assert_project_clean(&files, "each name checks once against the one function type its place gives");
    let files = [(MAIN, R313_UNDECIDED)];
    let at = |needle| place(&files, MAIN, needle);
    let (code, located, _) = project_located(&files);
    let expected = vec![
        error_at(
            at("let result"),
            &[at("fn(value: u32) -> b8) -> b8"), at("fn(value: String) -> b8) -> b8"), at("let result")],
        ),
        error_at(
            at("let chosen"),
            &[at("const is_small := fn(value: u32)"), at("const is_small := fn(value: String)"), at("let chosen")],
        ),
    ];
    assert_eq!((code, located), (1, expected), "nothing leaves one function type: the candidates are named");
}

const R313_SHARED_AND_BOUND: &str = r#"scope main;

const is_small := fn(value: u32) -> b8 {
    return value < 10;
};

const is_small := fn(value: String) -> b8 {
    return value.count < 10;
};

const apply := fn(predicate: fn(value: u32) -> b8, bound: u32) -> b8 {
    return predicate(bound);
};

const apply := fn(predicate: fn(value: u32) -> b8, bound: s32) -> String {
    return "s32";
};

const filter_one := fn(predicate: fn(value: $T) -> b8, value: T) -> T {
    return value;
};

const use_names := fn(count: u32) {
    let shared: String = apply(is_small, 3);
    let bound: u32 = filter_one(is_small, count);
    let mismatch: String = filter_one(is_small, count);
};
"#;

#[test]
fn r313_postponed_name_checks_against_one_shared_type_with_bound_variables_substituted() {
    let files = [(MAIN, R313_SHARED_AND_BOUND)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "let mismatch")]),
        "two `apply`s with one function type let `is_small` check; `count` binds T, so `is_small` checks as u32"
    );
}

const R313_TYPED_LITERAL: &str = r#"scope main;

const apply := fn(predicate: fn(value: u32) -> b8) -> u32 {
    return 1;
};

const apply := fn(predicate: fn(value: String) -> b8) -> String {
    return "text";
};

const use_literals := fn() {
    let picked: String = apply(fn(value: String) -> b8 {
        return value.count < 10;
    });
    let mismatch: u32 = apply(fn(value: String) -> b8 {
        return value.count < 10;
    });
};
"#;

#[test]
fn r313_literal_with_every_parameter_type_written_takes_part_like_any_argument() {
    let files = [(MAIN, R313_TYPED_LITERAL)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "let mismatch")]),
        "the typed literal picks the String overload of `apply`"
    );
}

const R279_LOCAL: &str = r#"scope main;

const Narrow := struct {
    value: u32;
};

const Wide := struct {
    value: u64;
};

const Widest := struct {
    value: u64;
    extra: u32;
};

@implicit
const to_wide := fn(narrow: Narrow) -> Wide {
    return .{ value = narrow.value };
};

@implicit
const to_widest := fn(wide: Wide) -> Widest {
    return .{ value = wide.value, extra = 0 };
};

const takes_wide := fn(wide: Wide) -> u64 {
    return wide.value;
};

const takes_widest := fn(widest: Widest) -> u64 {
    return widest.value;
};

const use_conversions := fn(narrow: Narrow, wide: Wide, total: u64, count: u32) {
    let converted := takes_wide(narrow);
    let once := takes_widest(wide);
    let sum := total + count;
    let sum_back: u64 = sum;
    let chained := takes_widest(narrow);
};
"#;

#[test]
fn r279_declared_conversion_applies_once_per_site() {
    let files = [(MAIN, R279_LOCAL)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "let chained")]),
        "one conversion per site, never a chain of two"
    );
}

const R279_UNITS: &str = r#"scope units;

pub const Narrow := struct {
    value: u32;
};

pub const Wide := struct {
    value: u64;
};
"#;

const R279_CONVERSIONS: &str = r#"scope conversions;

const units := scope "units";

@implicit
pub const to_wide := fn(narrow: units.Narrow) -> units.Wide {
    return .{ value = narrow.value };
};
"#;

const R279_BRIDGE: &str = r#"scope bridge;

const conversions := scope "conversions";
const units := scope "units";

pub const widened := fn(narrow: units.Narrow) -> units.Wide {
    return narrow;
};
"#;

const R279_UNIMPORTED: &str = r#"scope main;

const units := scope "units";

const takes_wide := fn(wide: units.Wide) -> u64 {
    return wide.value;
};

const use_narrow := fn(narrow: units.Narrow) -> u64 {
    return takes_wide(narrow);
};
"#;

const R279_IMPORTED: &str = r#"scope main;

const units := scope "units";
const conversions := scope "conversions";

const takes_wide := fn(wide: units.Wide) -> u64 {
    return wide.value;
};

const use_narrow := fn(narrow: units.Narrow) -> u64 {
    return takes_wide(narrow);
};
"#;

const R279_THROUGH_BRIDGE: &str = r#"scope main;

const units := scope "units";
const bridge := scope "bridge";

const takes_wide := fn(wide: units.Wide) -> u64 {
    return wide.value;
};

const use_narrow := fn(narrow: units.Narrow) -> u64 {
    let bridged := bridge.widened(narrow);
    return takes_wide(narrow);
};
"#;

#[test]
fn r279_declared_conversion_is_seen_only_where_its_scope_is_imported_directly() {
    let library = [("units.nl", R279_UNITS), ("conversions.nl", R279_CONVERSIONS), ("bridge.nl", R279_BRIDGE)];
    let files = [(MAIN, R279_UNIMPORTED), library[0], library[1]];
    let why = "the conversion is not in scope without its import";
    let error = assert_project_one_error(&files, MAIN, "return takes_wide", why);
    let edits = error["edits"].as_array().cloned().unwrap_or_default();
    let import = edits.iter().any(|edit| {
        edit["applicability"] == "certain"
            && edit["text"].as_str().is_some_and(|text| text.contains("scope \"conversions\""))
    });
    assert!(import, "the error carries the import to add as a certain edit: {edits:?}");
    let files = [(MAIN, R279_IMPORTED), library[0], library[1]];
    let (code, located, _) = project_located(&files);
    assert_eq!((code, located), (0, vec![]), "imported, the conversion applies and the import counts as used");
    let files = [(MAIN, R279_THROUGH_BRIDGE), library[0], library[1], library[2]];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "return takes_wide")]),
        "`bridge` converts by its own import, and a scope importing `bridge` sees `to_wide` no further"
    );
}

const R279_REQUIRES: &str = r#"scope main;

const Bounded := struct(capacity: u64) {
    count: u32;
};

const Wide := struct {
    value: u64;
};

@implicit
const to_wide := fn(bounded: Bounded($capacity)) -> Wide
requires capacity > 0
{
    return .{ value = bounded.count };
};

const takes_wide := fn(wide: Wide) -> u64 {
    return wide.value;
};

const use_bounded := fn(full: Bounded(4), empty: Bounded(0)) {
    let converted := takes_wide(full);
    let refused := takes_wide(empty);
};
"#;

#[test]
fn r279_conversion_applies_only_where_its_requires_holds() {
    let files = [(MAIN, R279_REQUIRES)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "let refused")]),
        "`Bounded(0)` fails `capacity > 0`, so nothing converts it"
    );
}

const R279_CONVERTS: &str = r#"scope main;

const Holder := struct(T: type) {
    value: T;
};

const Chain := struct(T: type) {
    value: T;
    next: *Chain(T);
};

const use_relations := fn(count: u32, maybe: ?u32, pair: u32[2], writer: Holder(*mut u32), readers: Slice(*Holder(*mut u32)), held: Holder(u32), chain: Chain(*mut u32)) {
    let wide: u64 = count;
    let maybe_wide: ?u64 = maybe;
    let pair_wide: u64[2] = pair;
    let reader: Holder(*u32) = writer;
    let read_only: Slice(*Holder(*u32)) = readers;
    let held_wide: Holder(u64) = held;
    let chain_reader: Chain(*u32) = chain;
};

const stop := fn(fails: fn() -> noreturn) -> u64 {
    return fails();
};
"#;

const R279_REFUSES: &str = r#"scope main;

const Cell := struct(T: type) {
    slot: *mut T;
};

const Tagged := struct(T: type) {
    index: u32;
};

const Holder := struct(T: type) {
    value: T;
};

const Point := struct {
    x: u32;
    y: u32;
    z: u32;
};

const Flat := struct {
    x: u32;
    y: u32;
};

const Meters := distinct u32;

const use_relations := fn(cell: Cell(*mut u32), tagged: Tagged(u32), narrow: *u32, writer: *mut u32, raw: u32, reads: fn(target: *u32) -> b8, gives_writer: fn() -> *mut u32, narrows: Slice(*u32), writers: Slice(*mut Holder(*mut u32)), point: Point) {
    let reading: Cell(*u32) = cell;
    let retagged: Tagged(u64) = tagged;
    let wide: *u64 = narrow;
    let wide_writer: *mut u64 = writer;
    let length: Meters = raw;
    let writes: fn(target: *mut u32) -> b8 = reads;
    let gives_reader: fn() -> *u32 = gives_writer;
    let wides: Slice(*u64) = narrows;
    let rewritten: Slice(*mut Holder(*u32)) = writers;
    let flat: Flat = point;
};
"#;

#[test]
fn r279_widen_over_types_converts_and_types_subtype_decides_implicit_conversions() {
    let files = [(MAIN, R279_CONVERTS)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, located),
        (0, vec![]),
        "a scalar, an option and an array part by part, a covariant argument held by value and in a reading slice, \
         two instances of one generic part by part, a recursive instance coinductively and `noreturn` into a u64"
    );
    let files = [(MAIN, R279_REFUSES)];
    let (code, located, diagnostics) = project_located(&files);
    let expected = [
        "let reading",
        "let retagged",
        "let wide:",
        "let wide_writer",
        "let length",
        "let writes",
        "let gives_reader",
        "let wides",
        "let rewritten",
        "let flat",
    ]
    .map(|needle| error_line(&files, MAIN, needle))
    .to_vec();
    assert_eq!(
        (code, primaries(&located)),
        (1, expected),
        "a *mut argument, a phantom one, another pointee, a writing pointer to another target, a distinct type, a function type a contravariant parameter or a \
         covariant result would admit, a slice to another layout, \
         a writing slice to another element type and a struct without width subtyping never convert"
    );
    let wides_line = place(&files, MAIN, "let wides").1;
    let offered = diagnostics.iter().any(|diagnostic| {
        let at_wides = diagnostic["spans"].as_array().is_some_and(|spans| {
            spans.iter().any(|span| span["primary"] == true && span["line"].as_u64() == Some(wides_line))
        });
        let text = diagnostic.to_string();
        at_wides && (text.contains("slice.map") || text.contains("iter.map"))
    });
    assert!(offered, "the slice to another layout offers `slice.map` or `iter.map`: {diagnostics:?}");
}

const R279_TUPLES: &str = r#"scope main;

const use_tuples := fn(pair: (u32, u8), writers: (*mut u32, u16)) {
    let pair_wide: (u64, u16) = pair;
    let readers: (*u32, u32) = writers;
    let narrowed: (u16, u8) = pair;
};
"#;

#[test]
fn r279_tuples_convert_part_by_part() {
    let files = [(MAIN, R279_TUPLES)];
    let why = "each part of a tuple converts on its own, and one part that cannot convert refuses the tuple";
    assert_project_one_error(&files, MAIN, "let narrowed", why);
}

const R279_ANONYMOUS_STRUCTS: &str = r#"scope main;

const Size := struct {
    width: u32;
    height: u8;
};

const Extent := struct {
    width: u64;
    height: u16;
};

const use_structs := fn(size: struct { width: u32; height: u8; }, named: Size) {
    let wide: struct { width: u64; height: u16; } = size;
    let one_wider: struct { width: u32; height: u16; } = size;
    let defaulted: struct { width: u32 = 7; height: u8; } = size;
    let narrowed: struct { width: u16; height: u8; } = size;
    let turned: struct { height: u8; width: u32; } = size;
    let renamed: struct { width: u32; depth: u8; } = size;
    let shorter: struct { width: u32; } = size;
    let nominal: Size = size;
    let nominal_wide: Extent = size;
    let nameless: struct { width: u32; height: u8; } = named;
    let nameless_wide: struct { width: u64; height: u16; } = named;
};
"#;

#[test]
fn r279_anonymous_structs_convert_field_by_field_and_never_to_or_from_a_nominal_one() {
    let files = [(MAIN, R279_ANONYMOUS_STRUCTS)];
    let (code, located, _) = project_located(&files);
    let expected = [
        "let narrowed",
        "let turned",
        "let renamed",
        "let shorter",
        "let nominal:",
        "let nominal_wide",
        "let nameless:",
        "let nameless_wide",
    ]
    .map(|needle| error_line(&files, MAIN, needle))
    .to_vec();
    assert_eq!(
        (code, primaries(&located)),
        (1, expected),
        "each field widens on its own with the same names in the same order; a narrowed field, another order, name or \
         count, and a const-bound struct on either side never convert"
    );
}

const R031_WIDENS: &str = r#"scope main;

const use_widening := fn(tiny: u8, small: u16, count: u32, signed: s64) {
    let compared := count < signed;
    let product := tiny * count;
    let product_back: u32 = product;
    let as_wider: u64 = small;
    let as_signed: s64 = count;
    let small_signed: s32 = small;
};
"#;

const R031_REFUSES: &str = r#"scope main;

const use_widening := fn(tiny: u8, count: u32, signed: s64, wide: u64, small_signed: s32) {
    let mixed := wide < signed;
    let product := small_signed * count;
    let joined := tiny * count;
    let joined_narrow: u16 = joined;
    let narrowed: u16 = count;
    let same_width: s32 = count;
    let unsigned: u64 = small_signed;
    let untyped := 3;
    let untyped_unsigned: u32 = untyped;
};
"#;

#[test]
fn r031_widening_keeps_every_value_and_nothing_else_is_implicit() {
    let files = [(MAIN, R031_WIDENS)];
    let (code, located, _) = project_located(&files);
    assert_eq!((code, located), (0, vec![]), "u32 < s64 as s64, u8 * u32 as u32, and every integer widening of R-031");
    let files = [(MAIN, R031_REFUSES)];
    let (code, located, _) = project_located(&files);
    let expected = [
        "let mixed",
        "let product",
        "let joined_narrow",
        "let narrowed",
        "let same_width",
        "let unsigned",
        "let untyped_unsigned",
    ]
    .map(|needle| error_line(&files, MAIN, needle))
    .to_vec();
    assert_eq!(
        (code, primaries(&located)),
        (1, expected),
        "u64 < s64, s32 * u32, u8 * u32 joined at exactly u32, each conversion that may lose a value or cross signedness, and a literal's own s32"
    );
}

const R043_WIDENS: &str = r#"scope main;

const use_widening := fn(tiny: u8, small: u16, count: u32, ratio: f32) {
    let product := small * ratio;
    let product_back: f32 = product;
    let tiny_float: f32 = tiny;
    let as_float: f32 = small;
    let as_double: f64 = count;
};
"#;

const R043_REFUSES: &str = r#"scope main;

const use_widening := fn(count: u32, wide: u64, ratio: f32) {
    let product := count * ratio;
    let as_float: f32 = count;
    let as_double: f64 = wide;
};
"#;

#[test]
fn r043_integer_widens_to_a_float_only_where_every_value_converts_exactly() {
    let files = [(MAIN, R043_WIDENS)];
    let (code, located, _) = project_located(&files);
    assert_eq!((code, located), (0, vec![]), "u16 * f32 as f32, 8 and 16 bit integers to f32, a u32 to f64, R-031");
    let files = [(MAIN, R043_REFUSES)];
    let (code, located, _) = project_located(&files);
    let expected =
        ["let product", "let as_float", "let as_double"].map(|needle| error_line(&files, MAIN, needle)).to_vec();
    assert_eq!((code, primaries(&located)), (1, expected), "u32 * f32, a u32 to f32 and a u64 to f64 may round");
}

/// `report` and `is_none` of the `std/convert` programs, which print one line per check.
const CONVERT_HELPERS: &str = r#"
const report := fn(holds: b8, text: String) {
    if holds {
        io.println(text);
    } else {
        io.println("wrong");
    }
};

const is_none := fn(value: ?u8) -> b8 {
    if let .some(inner) := value {
        return false;
    }
    return true;
};
"#;

const R031_CONVERT_PATH: &str = "target/frontend/r031_convert/main.nl";
const R031_CONVERT_MAIN: &str = r#"
const main := fn() {
    let wide: u32 = 300;
    let fits: u32 = 200;
    let bits: u32 = 0x1234;
    let below: s32 = -1;
    report(is_none(convert.checked(u8, wide)), "checked out of range");
    report(is_none(convert.checked(u8, below)), "checked below range");
    report(not is_none(convert.checked(u8, fits)), "checked in range");
    report(convert.exact(u8, fits) == 200, "exact in range");
    report(convert.truncate(u8, bits) == 0x34, "truncate keeps the low bits");
    report(convert.saturate(u8, wide) == 255, "saturate clamps above");
    report(convert.saturate(u8, below) == 0, "saturate clamps below");
};
"#;

const R031_EXACT_PATH: &str = "target/frontend/r031_exact/main.nl";
const R031_EXACT: &str = r#"scope main;

const convert := scope "std/convert";

const main := fn() {
    let wide: u32 = 300;
    let narrow := convert.exact(u8, wide);
};
"#;

/// The exit status of R-121's default trap handler.
const TRAP_STATUS: u8 = 101;

/// The `scope main;` program importing `std/io` and `std/convert`, holding `CONVERT_HELPERS` and `main`.
fn convert_program(main: &str) -> String {
    format!(
        "scope main;\n\nconst io := scope \"std/io\";\nconst convert := scope \"std/convert\";\n{CONVERT_HELPERS}{main}"
    )
}

/// Runs each `(path, source, why)` and asserts it traps with kind `overflow`, the first line of its stderr being
/// R-121's `trap: overflow at path:line:column`.
fn assert_overflow_traps(programs: &[(&str, &str, &str)]) {
    for &(path, source, why) in programs {
        let (code, texts) = run_output(path, source, "stderr");
        let trap = texts.concat();
        let first = trap.lines().next().unwrap_or_default();
        assert_eq!(code, TRAP_STATUS, "{why} traps: {trap}");
        assert!(first.starts_with("trap: overflow at "), "{why} traps with kind `overflow`: {trap}");
    }
}

#[test]
fn r031_std_convert_names_its_check_or_its_rounding() {
    let program = convert_program(R031_CONVERT_MAIN);
    let (code, texts) = run_output(R031_CONVERT_PATH, &program, "stdout");
    let expected = [
        "checked out of range",
        "checked below range",
        "checked in range",
        "exact in range",
        "truncate keeps the low bits",
        "saturate clamps above",
        "saturate clamps below",
    ]
    .map(|text| format!("{text}\n"))
    .to_vec();
    assert_eq!((code, texts), (0, expected), "every integer `std/convert` call of R-031 gives its stated result");
    assert_overflow_traps(&[(R031_EXACT_PATH, R031_EXACT, "`convert.exact` out of range")]);
}

const R043_CONVERT_PATH: &str = "target/frontend/r043_convert/main.nl";
const R043_CONVERT_MAIN: &str = r#"
const main := fn() {
    let zero: f64 = 0.0;
    let not_a_number := zero / zero;
    let fraction: f64 = 2.5;
    let whole: f64 = 7.0;
    let negative: f64 = -2.7;
    let even_half: f64 = 2.5;
    let odd_half: f64 = 3.5;
    report(is_none(convert.checked(u8, fraction)), "checked with a fraction");
    report(is_none(convert.checked(u8, not_a_number)), "checked of NaN");
    report(not is_none(convert.checked(u8, whole)), "checked of a whole float");
    report(convert.truncate(s32, negative) == -2, "truncate rounds toward zero");
    report(convert.round_nearest(s32, even_half) == 2, "half rounds to even below");
    report(convert.round_nearest(s32, odd_half) == 4, "half rounds to even above");
    report(convert.saturate(s32, not_a_number) == 0, "saturate maps NaN to zero");
};
"#;

const R043_TRUNCATE_NAN_PATH: &str = "target/frontend/r043_truncate_nan/main.nl";
const R043_TRUNCATE_NAN: &str = r#"scope main;

const convert := scope "std/convert";

const main := fn() {
    let zero: f64 = 0.0;
    let not_a_number := zero / zero;
    let truncated := convert.truncate(s32, not_a_number);
};
"#;

#[test]
fn r043_std_convert_from_a_float_checks_rounds_and_saturates() {
    let program = convert_program(R043_CONVERT_MAIN);
    let (code, texts) = run_output(R043_CONVERT_PATH, &program, "stdout");
    let expected = [
        "checked with a fraction",
        "checked of NaN",
        "checked of a whole float",
        "truncate rounds toward zero",
        "half rounds to even below",
        "half rounds to even above",
        "saturate maps NaN to zero",
    ]
    .map(|text| format!("{text}\n"))
    .to_vec();
    assert_eq!((code, texts), (0, expected), "every float `std/convert` call of R-031 gives its stated result");
    assert_overflow_traps(&[(R043_TRUNCATE_NAN_PATH, R043_TRUNCATE_NAN, "`convert.truncate` of NaN")]);
}

const R283_READS: &str = r#"scope main;

const Entity := struct {
    health: u32;
};

const Entity.(_ + _) := fn(left: *Entity, right: *Entity) -> u32 {
    return left.health + right.health;
};

const read := fn(target: *u32) -> u32 {
    return target;
};

const peek := fn(target: *$T) -> T {
    return target;
};

const use_pointers := fn(writer: *mut Entity, reader: *Entity, total: u64, value: *mut u32) {
    let health := writer + reader;
    let read_value := read(value);
    let peeked: u32 = peek(value);
    let sum := total + value;
    let sum_back: u64 = sum;
};
"#;

const R283_NEVER_BACK: &str = r#"scope main;

const bump := fn(target: *mut u32) {
    *target = 1;
};

const same := fn(value: $T) -> T {
    return value;
};

const use_pointers := fn(reader: *u32, value: *mut u32) {
    bump(reader);
    let copied := same(value);
    let pointer_back: *mut u32 = copied;
};
"#;

#[test]
fn r283_writing_pointer_passes_as_reading_one_and_reads_where_a_value_is_wanted() {
    let files = [(MAIN, R283_READS)];
    let (code, located, _) = project_located(&files);
    assert_eq!((code, located), (0, vec![]), "*mut passes as *, operands join as *Entity, `total + value` joins u64");
    let files = [(MAIN, R283_NEVER_BACK)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, primaries(&located)),
        (1, vec![error_line(&files, MAIN, "bump(reader)"), error_line(&files, MAIN, "let pointer_back")]),
        "no *T becomes a *mut T, and a bare $T binds the pointee"
    );
}

/// R-186's own example: `origin` over `f32x3` and `Transform`, lines 1 to 13, then `main` from line 15.
const ORIGIN_DECLARATIONS: &[&str] = &[
    "scope main;",
    "",
    "const Transform := struct {",
    "    position: f32x3;",
    "};",
    "",
    "const origin := fn() -> f32x3 {",
    "    return .{ 0, 0, 0 };",
    "};",
    "",
    "const origin := fn() -> Transform {",
    "    return .{ position = origin() };",
    "};",
];

/// `count` over `u32` and `u64`, lines 1 to 9, then `main` from line 11.
const COUNT_DECLARATIONS: &[&str] = &[
    "scope main;",
    "",
    "const count := fn() -> u32 {",
    "    return 1;",
    "};",
    "",
    "const count := fn() -> u64 {",
    "    return 2;",
    "};",
];

/// Asserts `source` checks with exit 0 and no diagnostic.
fn assert_source_clean(source: &str, why: &str) {
    assert_project_clean(&[(MAIN, source)], why);
}

/// Asserts `source` checks to exactly one error whose primary span is `(line, column, text)` and whose spans are on
/// the lines of `spans`, each the first line holding its needle; returns that error.
fn assert_source_one_error(source: &str, primary: (u64, u64, &str), spans: &[&str], why: &str) -> serde_json::Value {
    let files = [(MAIN, source)];
    let at = |needle| place(&files, MAIN, needle);
    let (code, located, diagnostics) = project_located(&files);
    let (line, _, _) = primary;
    let primary_place = (MAIN.to_owned(), line);
    let span_places: Vec<(String, u64)> = spans.iter().map(|needle| at(needle)).collect();
    assert_eq!((code, located), (1, vec![error_at(primary_place, &span_places)]), "{why}: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), primary, "{why}: the primary span");
    diagnostics.into_iter().next().expect("one diagnostic")
}

#[test]
fn r186_return_type_overload_resolves_from_the_annotation_and_errors_without() {
    let annotated = with_main(
        ORIGIN_DECLARATIONS,
        &["    let start: Transform = origin();", "    let position: f32x3 = origin();"],
    );
    assert_source_clean(&annotated, "an annotation picks the overload");
    let unannotated = with_main(ORIGIN_DECLARATIONS, &["    let start := origin();"]);
    assert_source_one_error(
        &unannotated,
        (16, 18, "origin()"),
        &["fn() -> f32x3", "fn() -> Transform", "let start"],
        "two overloads of `origin` fit: the error is at the use, naming both candidates",
    );
}

#[test]
fn r186_name_as_value_resolves_from_the_function_type_it_must_have() {
    let typed = with_main(ORIGIN_DECLARATIONS, &["    let make: fn() -> Transform = origin;"]);
    assert_source_clean(&typed, "the function type picks the overload");
    let untyped = with_main(ORIGIN_DECLARATIONS, &["    let make := origin;"]);
    assert_source_one_error(
        &untyped,
        (16, 17, "origin"),
        &["fn() -> f32x3", "fn() -> Transform", "let make"],
        "nothing gives a function type and `origin` names two: the error is at the name",
    );
}

#[test]
fn r186_conversions_count_for_nothing_in_the_return_type_choice() {
    let exact = with_main(COUNT_DECLARATIONS, &["    let wide: u64 = count();", "    let narrow: u32 = count();"]);
    assert_source_clean(&exact, "each annotation fits one overload exactly");
    let widened = with_main(COUNT_DECLARATIONS, &["    let widest: u128 = count();"]);
    assert_source_one_error(
        &widened,
        (12, 24, "count()"),
        &["fn() -> u32", "fn() -> u64", "let widest"],
        "both widen to u128 and neither wins: the error is at the call, naming both",
    );
}

const R186_RETURN_SYMBOLS_PATH: &str = "target/frontend/r186_return_symbols/main.nl";
const R186_RETURN_SYMBOLS: &str = r#"scope main;

const io := scope "std/io";

const count := fn() -> u32 {
    return 1;
};

const count := fn() -> u64 {
    return 2;
};

const main := fn() {
    let narrow: u32 = count();
    let wide: u64 = count();
    if narrow == 1 {
        io.println("the u32 overload");
    }
    if wide == 2 {
        io.println("the u64 overload");
    }
};
"#;

#[test]
fn r186_return_type_overloads_carry_their_return_type_in_the_stable_symbol() {
    let (code, texts) = run_output(R186_RETURN_SYMBOLS_PATH, R186_RETURN_SYMBOLS, "stdout");
    // Two writes may arrive as one event.
    assert_eq!(
        (code, texts.concat().as_str()),
        (0, "the u32 overload\nthe u64 overload\n"),
        "`main.count() -> u32` and `main.count() -> u64` are two symbols, each call linking to its own"
    );
}

/// `make` over `u32` giving an `A` and over `u64` giving a `B`, lines 1 to 17, then `main` from line 19.
const MAKE_DECLARATIONS: &[&str] = &[
    "scope main;",
    "",
    "const A := struct {",
    "    value: u32;",
    "};",
    "",
    "const B := struct {",
    "    value: u64;",
    "};",
    "",
    "const make := fn(value: u32) -> A {",
    "    return .{ value = value };",
    "};",
    "",
    "const make := fn(value: u64) -> B {",
    "    return .{ value = value };",
    "};",
];

#[test]
fn r186_expected_type_picks_the_candidate_and_so_the_untyped_literals_type() {
    let expected = with_main(
        MAKE_DECLARATIONS,
        &[
            "    let b: B = make(3);",
            "    let wide: u64 = b.value;",
            "    let a: A = make(4);",
            "    let narrow: u32 = a.value;",
        ],
    );
    assert_source_clean(&expected, "`B` picks `make(u64)` and `3` is a u64, `A` picks `make(u32)` and `4` a u32");
    let nothing = with_main(MAKE_DECLARATIONS, &["    let x := make(3);"]);
    assert_source_one_error(
        &nothing,
        (20, 14, "make(3)"),
        &["fn(value: u32) -> A", "fn(value: u64) -> B", "let x"],
        "both fit `3`, its default `s32` fits neither: the error is at the call, naming both",
    );
}

#[test]
fn r282_result_type_sets_flow_down_through_call_arguments() {
    let mut one_place: Vec<&str> = ORIGIN_DECLARATIONS.to_vec();
    one_place.extend(["", "const place := fn(transform: Transform) -> u32 {", "    return 1;", "};"]);
    let source = with_main(&one_place, &["    let placed := place(origin());"]);
    assert_source_clean(&source, "the parameter picks the `Transform` origin");
    let mut two_places = one_place.clone();
    two_places.extend(["", "const place := fn(position: f32x3) -> u32 {", "    return 2;", "};"]);
    let source = with_main(&two_places, &["    let placed := place(origin());"]);
    let files = [(MAIN, source.as_str())];
    let (code, located, diagnostics) = project_located(&files);
    let expected = vec![error_line(&files, MAIN, "let placed")];
    assert_eq!((code, primaries(&located)), (1, expected), "two derivations reach the root: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (24, 19, "place(origin())"), "the error is at the root call");
    assert!(names_all(&diagnostics[0], &["f32x3", "Transform"]), "it names the set: {diagnostics:?}");
}

#[test]
fn r282_free_parameter_bound_through_two_result_types_is_ambiguous() {
    let mut declarations: Vec<&str> = COUNT_DECLARATIONS.to_vec();
    declarations.extend(["", "const describe := fn(value: $T) -> u8 {", "    return 0;", "};"]);
    let typed = with_main(&declarations, &["    let typed: u32 = count();", "    let code := describe(typed);"]);
    assert_source_clean(&typed, "a typed argument binds `T` once");
    let untyped = with_main(&declarations, &["    let code := describe(count());"]);
    let error = assert_source_one_error(
        &untyped,
        (16, 17, "describe(count())"),
        &["fn() -> u32", "fn() -> u64", "let code"],
        "`describe` is reached through both `count`s: the error is at the call",
    );
    assert!(names_all(&error, &["u32", "u64"]), "it names the set: {error:?}");
}

#[test]
fn r282_operand_with_several_result_types_fits_only_exactly() {
    let joined = with_main(
        COUNT_DECLARATIONS,
        &["    let factor: u32 = 3;", "    let product := count() * factor;", "    let narrow: u32 = product;"],
    );
    assert_source_clean(&joined, "the known `u32` operand picks `u32`'s `*`");
    let open =
        with_main(COUNT_DECLARATIONS, &["    let product := count() * count();", "    let narrow: u32 = product;"]);
    let files = [(MAIN, open.as_str())];
    let (code, located, diagnostics) = project_located(&files);
    let expected = vec![error_line(&files, MAIN, "let product")];
    assert_eq!(
        (code, primaries(&located)),
        (1, expected),
        "no operand is one known type, so `*` fits twice, and `narrow` is silent downstream: {diagnostics:?}"
    );
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (12, 20, "count() * count()"), "the error is at the product");
}

#[test]
fn r282_expected_type_comes_only_from_its_statement() {
    let annotated =
        with_main(ORIGIN_DECLARATIONS, &["    let start: Transform = origin();", "    let placed: Transform = start;"]);
    assert_source_clean(&annotated, "the annotation is the statement's own");
    let later = with_main(ORIGIN_DECLARATIONS, &["    let start := origin();", "    let placed: Transform = start;"]);
    assert_source_one_error(
        &later,
        (16, 18, "origin()"),
        &["fn() -> f32x3", "fn() -> Transform", "let start"],
        "no later statement types an earlier `let`: the error is at the first statement's call",
    );
}

#[test]
fn r282_hole_of_a_free_result_type_is_filled_by_the_expected_type() {
    let declarations = [
        "scope main;",
        "",
        "const empty := fn() -> ?$T {",
        "    return .none;",
        "};",
        "",
        "const empty := fn() -> String {",
        "    return \"\";",
        "};",
    ];
    let expected = with_main(&declarations, &["    let port: ?u32 = empty();", "    let name: String = empty();"]);
    assert_source_clean(&expected, "`?u32` fills `?_`, `String` takes the other");
    let nothing = with_main(&declarations, &["    let unknown := empty();"]);
    assert_source_one_error(
        &nothing,
        (12, 20, "empty()"),
        &["fn() -> ?$T", "fn() -> String", "let unknown"],
        "nothing expected leaves both: the error is at the call, naming both",
    );
}

const PRICE: &str = r"scope main;

const Price := struct {
    cents: s64;
};

const Price.(_ + _) := fn(left: Price, right: Price) -> Price {
    return .{ cents = left.cents + right.cents };
};

const Price.(_ * _) := fn(price: Price, count: s64) -> Price {
    return .{ cents = price.cents * count };
};

const (_ * _) := fn(count: s64, price: Price) -> Price {
    return .{ cents = count * price.cents };
};

const Price.(_ == _) := fn(left: *Price, right: *Price) -> b8 {
    return left.cents == right.cents;
};

@precedence(.compare) const Price.(_ <~> _) := fn(left: *Price, right: *Price) -> b8 {
    return left.cents < right.cents;
};

const Price.cheaper := fn(left: *Price, right: *Price) -> b8 {
    return left.cents < right.cents;
};

@precedence(.add) const Price.(_ <$> _) := fn(left: Price, right: Price) -> Price {
    return left;
};

const Tally := struct {
    count: u32;
};

@precedence(.add) const Tally.(_ <+ _) := fn(tally: *mut Tally, amount: u32) -> u32 {
    tally.count = tally.count + amount;
    return tally.count;
};

const Coupon := distinct Price;

const Weight := struct {
    grams: s64;
};

const Weight.(_ * _) := fn(count: s64, weight: Weight) -> Weight {
    return .{ grams = count * weight.grams };
};

const sum_of := fn(left: *Price, right: *Price) -> Price {
    return left + right;
};

const total := fn(small: u8, wide: u16, count: u32, digit: u8) -> u64 {
    let joined := small + wide;
    let digits := count * 10 + digit;
    let product: u64 = count * count;
    return product;
};

const main := fn() {
    let unit: Price = .{ cents = 250 };
    let pair := unit + unit;
    let tripled := 3 * unit;
    let doubled := unit * 2;
    let same := pair == doubled;
    let cheaper := unit <~> pair;
    let mut sum: Price = .{ cents = 0 };
    sum += unit;
    let added := (_ + _)(unit, unit);
    let less: fn(left: u32, right: u32) -> b8 = (_ < _);
    let ordered := less(1, 2);
    let lower := unit.cheaper(&pair);
    let mapped := unit <$> pair;
    let mut tally: Tally = .{ count = 0 };
    let counted := tally <+ 1;
    let count: s64 = 4;
    let load: Weight = .{ grams = 5 };
    let heavy := count * load;
    let summed := sum_of(&unit, &pair);
};
";

#[test]
fn r192_operator_is_a_function_named_by_its_symbol() {
    assert_project_clean(
        &[(MAIN, PRICE)],
        "attached and free operators, a candidate from the second operand, a `*T` operand bringing `T`'s attachments, \
         operands by `&`, joined integer operands and `+=` through `(_ + _)`",
    );
    let cases: &[(&str, &str, &str)] = &[
        (
            "const mixed := fn(small: u8, signed: s8) -> u8 {\n    return small + signed;\n};",
            "small + signed",
            "`u8 + s8` widens neither way",
        ),
        (
            "const less := fn(unit: Price) -> Price {\n    return unit - unit;\n};",
            "unit - unit",
            "no `(_ - _)` takes two prices",
        ),
        (
            "const doubled := fn(coupon: Coupon) -> Coupon {\n    let both := coupon + coupon;\n    return 3 * coupon;\n};",
            "3 * coupon",
            "a distinct type inherits the attached operators, never a free one over its base",
        ),
        (
            "@precedence(.add) const (_ ? _) := fn(left: Price, right: Price) -> Price {\n    return left;\n};",
            "const (_ ? _)",
            "`?` stands in a name only as `(_?)` and `(?_)`",
        ),
        (
            "@precedence(.pipe) const (_ |> _) := fn(left: Price, right: Price) -> Price {\n    return left;\n};",
            "const (_ |> _)",
            "only `language/core` declares `|>`",
        ),
        (
            "const exact := fn(small: u8, wide: u16) -> u16 {\n    return (_ + _)(small, wide);\n};",
            "(_ + _)(small, wide)",
            "a call by name stays exact where `small + wide` joins",
        ),
        (
            "const pointed := fn(unit: Price, other: Price) -> b8 {\n    return unit.cheaper(other);\n};",
            "unit.cheaper(other)",
            "a call's arguments get no automatic `&`",
        ),
        (
            "const frozen := fn() -> u32 {\n    let tally: Tally = .{ count = 0 };\n    return tally <+ 1;\n};",
            "tally <+ 1",
            "a `*mut T` operand passes only from a `mut` place",
        ),
        (
            "@precedence(.add) const Price.(_ : _) := fn(left: Price, right: Price) -> Price {\n    return left;\n};",
            "const Price.(_ : _)",
            "no scope declares another single-character symbol",
        ),
        (
            "@precedence(.add) const Price.(_ .+ _) := fn(left: Price, right: Price) -> Price {\n    return left;\n};",
            "const Price.(_ .+ _)",
            "no scope declares another symbol holding a `.`",
        ),
        (
            "const (_ and _) := fn(left: b8, right: b8) -> b8 {\n    return left;\n};",
            "const (_ and _)",
            "`and` is never redefined",
        ),
        (
            "const (_ or _) := fn(left: b8, right: b8) -> b8 {\n    return left;\n};",
            "const (_ or _)",
            "`or` is never redefined",
        ),
        ("const (not _) := fn(value: b8) -> b8 {\n    return value;\n};", "const (not _)", "`not` is never redefined"),
        (
            "const Price.(&_) := fn(price: Price) -> Price {\n    return price;\n};",
            "const Price.(&_)",
            "prefix `&` is never redefined",
        ),
        (
            "const Price.(*_) := fn(price: Price) -> Price {\n    return price;\n};",
            "const Price.(*_)",
            "prefix `*` is never redefined",
        ),
        (
            "const Price.(_ = _) := fn(left: *mut Price, right: Price) {\n    left.cents = right.cents;\n};",
            "const Price.(_ = _)",
            "`=` is never redefined",
        ),
        (
            "const (_ is _) := fn(left: Price, right: Price) -> b8 {\n    return true;\n};",
            "const (_ is _)",
            "`is` is never redefined",
        ),
        (
            "@precedence(.add) const Price.(_ := _) := fn(left: Price, right: Price) -> Price {\n    return left;\n};",
            "const Price.(_ := _)",
            "`:=` is the language's",
        ),
        (
            "@precedence(.add) const Price.(_ -> _) := fn(left: Price, right: Price) -> Price {\n    return left;\n};",
            "const Price.(_ -> _)",
            "`->` is the language's",
        ),
        (
            "@precedence(.add) const Price.(_ // _) := fn(left: Price, right: Price) -> Price {\n    return left;\n};",
            "const Price.(_ // _)",
            "`//` is the language's",
        ),
    ];
    for &(declaration, needle, why) in cases {
        let source = format!("{PRICE}\n{declaration}\n");
        assert_project_one_error(&[(MAIN, source.as_str())], MAIN, needle, why);
    }
    let both = r"scope main;

const Price := struct {
    cents: s64;
};

const Price.(_ + _) := fn(left: Price, right: Price) -> Price {
    return .{ cents = left.cents + right.cents };
};

const (_ + _) := fn(left: Price, right: Price) -> Price {
    return left;
};

const main := fn() {
    let unit: Price = .{ cents = 250 };
    let pair := unit + unit;
};
";
    let files = [(MAIN, both)];
    let error = assert_project_one_error(&files, MAIN, "unit + unit", "a use seeing an attached and a free fit");
    let places = span_places(&error);
    for needle in ["const Price.(_ + _)", "const (_ + _)"] {
        let place = (MAIN.to_owned(), line_in(&files, MAIN, needle));
        assert!(places.contains(&place), "the error names `{needle}`: {places:?}");
    }
}

const SPAN: &str = r"scope main;

const Span := struct(T: type) {
    low: T;
    count: u32;
};

const (_ in _) := fn(value: $T, span: *Span(T)) -> b8 {
    return span.count > 0;
};

const main := fn() {
    let span: Span(u32) = .{ low = 1, count = 4 };
    let three: u32 = 3;
    let inside := three in span;
    let wide: Span(u64) = .{ low = 1, count = 4 };
    let seven: u64 = 7;
    let also := seven in wide;
};
";

#[test]
fn r192_free_operator_is_generic_in_its_operand() {
    assert_project_clean(&[(MAIN, SPAN)], "a free `(_ in _)` over `$T` serves every `Span(T)`");
    let mismatched = SPAN.replace("    let also := seven in wide;\n", "    let also := true in wide;\n");
    let files = [(MAIN, mismatched.as_str())];
    assert_project_one_error(
        &files,
        MAIN,
        "true in wide",
        "`$T` binds once, `u64` from the span, so a `b8` fits no `T`",
    );
}

const RELAY: &str = r#"scope relay;

const money := scope "money";
const scale := scope "scale";

pub const triple := fn(price: money.Price) -> money.Price {
    return 3 * price;
};
"#;

#[test]
fn r192_free_operator_is_seen_where_its_scope_is_imported_directly() {
    let direct = r#"scope main;

const money := scope "money";
const scale := scope "scale";

const main := fn() {
    let tripled := 3 * money.unit();
};
"#;
    assert_project_clean(
        &[(MAIN, direct), ("money.nl", MONEY), ("scale.nl", SCALE)],
        "the free `(_ * _)` comes with the import of `scale`, which it uses",
    );
    let absent = r#"scope main;

const money := scope "money";

const main := fn() {
    let tripled := 3 * money.unit();
};
"#;
    let files = [(MAIN, absent), ("money.nl", MONEY), ("scale.nl", SCALE)];
    assert_project_one_error(&files, MAIN, "3 * money.unit()", "without `scale` no `(_ * _)` takes a price");
    let further = r#"scope main;

const money := scope "money";
const relay := scope "relay";

const main := fn() {
    let tripled := relay.triple(money.unit());
    let again := 3 * tripled;
};
"#;
    let files = [(MAIN, further), ("money.nl", MONEY), ("scale.nl", SCALE), ("relay.nl", RELAY)];
    assert_project_one_error(&files, MAIN, "3 * tripled", "a free operator reaches no further than a direct import");
}

const ENTITY: &str = r"scope main;

const Entity := struct {
    health: u32;
};

const Entity.damage := fn(entity: *mut Entity, amount: u32) {
    entity.health = entity.health - amount;
};

const Entity.is_alive := fn(entity: *Entity) -> b8 {
    return entity.health > 0;
};

const Entity.healthy := fn(entity: Entity) -> b8 {
    return entity.health > 50;
};

const Entity.spawn := fn(health: u32) -> Entity {
    return .{ health = health };
};

const Slice.damage := fn(entities: Slice(*mut Entity), amount: u32) {
    for entity in entities {
        entity.health = entity.health - amount;
    }
};

const NodeIndex := distinct u32;
const NodeIndex.none := NodeIndex.(u32.maximum);

const heal := fn(entity: *mut Entity, amount: u32) {
    entity.health = entity.health + amount;
    entity.damage(1);
};

const s32.color := fn(value: s32) -> u32 {
    return 1;
};

const hurt_all := fn(entities: Slice(*mut Entity)) {
    entities.damage(1);
};

const main := fn() {
    let mut player := Entity.spawn(100);
    player.damage(10);
    Entity.damage(&mut player, 10);
    let alive := player.is_alive();
    let healthy := player.healthy();
    let fresh := Entity.spawn(3).is_alive();
    heal(&mut player, 5);
    let offset: s32 = 3;
    let shade := offset.color();
    let index := NodeIndex.none;
    let largest := u32.maximum;
    let nothing := u8.zero;
    let unit := u16.one;
    let width := u64.bits;
    let lowest := s8.minimum;
    let highest := s16.maximum;
};
";

#[test]
fn r185_attached_function_is_called_through_its_receiver() {
    assert_project_clean(
        &[(MAIN, ENTITY)],
        "receivers by value, `*T` and `*mut T`, one already a `*mut`, a batch on `Slice`, associated functions, \
         attached constants and an attachment to a built-in",
    );
    let cases: &[(&str, &str, &str)] = &[
        (
            "const probe := fn() {\n    let mut player := Entity.spawn(1);\n    player.heal(5);\n};",
            "player.heal(5)",
            "a free function whose first parameter is the type stays free",
        ),
        (
            "const probe := fn() {\n    let player := Entity.spawn(1);\n    player.damage(1);\n};",
            "player.damage(1)",
            "a `*mut T` receiver takes `&mut` only of a `mut` local",
        ),
        (
            "const probe := fn(entities: Slice(*Entity)) -> b8 {\n    return entities.is_alive();\n};",
            "entities.is_alive()",
            "a call on a `Slice(*Entity)` finds only what is attached to `Slice`",
        ),
        (
            "const Entity.health := fn(entity: *Entity) -> u32 {\n    return 0;\n};",
            "const Entity.health",
            "a type may not have a field and an attached function of one name",
        ),
        (
            "const probe := fn() -> b8 {\n    let pointer := &Entity.spawn(1);\n    return pointer.is_alive();\n};",
            "&Entity.spawn(1)",
            "`&` written by hand takes only places",
        ),
    ];
    for &(declaration, needle, why) in cases {
        let source = format!("{ENTITY}\n{declaration}\n");
        assert_project_one_error(&[(MAIN, source.as_str())], MAIN, needle, why);
    }
}

const FLOAT_CONSTANTS: &str = r"scope main;

const main := fn() {
    let empty: f64 = f64.zero;
    let whole: f32 = f32.one;
    let step: f64 = f64.epsilon;
    let invalid: f32 = f32.nan;
    let floor: f64 = f64.minimum;
    let ceiling: f32 = f32.maximum;
    let endless: f64 = f64.infinity;
};
";

#[test]
fn r185_float_types_attach_their_constants() {
    assert_project_clean(
        &[(MAIN, FLOAT_CONSTANTS)],
        "every constant `language/core` attaches to a float type has that type",
    );
    let crossed = FLOAT_CONSTANTS.replace("let step: f64", "let step: f32");
    let files = [(MAIN, crossed.as_str())];
    assert_project_one_error(&files, MAIN, "f64.epsilon", "`f64.epsilon` is an `f64`, which no `f32` holds");
}

const PAIR: &str = r"scope main;

const Pair := struct(T: type) {
    first: T;
    second: T;
};

const Pair.swap := fn(pair: *mut Pair(u32)) {
    let first := pair.first;
    pair.first = pair.second;
    pair.second = first;
};

const main := fn() {
    let mut pair: Pair(u32) = .{ first = 1, second = 2 };
    pair.swap();
};
";

#[test]
fn r185_type_built_by_a_constructor_takes_its_attachments() {
    assert_project_clean(&[(MAIN, PAIR)], "`Pair(u32)` takes the attachment to its constructor `Pair`");
    let frozen = PAIR.replace("let mut pair", "let pair");
    let files = [(MAIN, frozen.as_str())];
    assert_project_one_error(&files, MAIN, "pair.swap()", "a `*mut T` receiver takes `&mut` only of a `mut` local");
}

const GEOMETRY: &str = r"scope geometry;

pub const Point := struct {
    x: s32;
    y: s32;
};

pub const Point.length_squared := fn(vector: *Point) -> s32 {
    return vector.x * vector.x + vector.y * vector.y;
};

pub const Point.(_ + _) := fn(left: Point, right: Point) -> Point {
    return .{ x = left.x + right.x, y = left.y + right.y };
};

const Point.doubled_x := fn(vector: *Point) -> s32 {
    return vector.x + vector.x;
};

pub const origin := fn() -> Point {
    return .{ x = 0, y = 0 };
};

pub const twice := fn(vector: *Point) -> s32 {
    return vector.doubled_x();
};
";

/// A scope attaching `speed` to `geometry.Point`, a foreign attachment, under the scope name `name`.
fn speed_attachment(name: &str) -> String {
    format!(
        "scope {name};\n\nconst geometry := scope \"geometry\";\nconst Point := geometry.Point;\n\npub const Point.speed := fn(vector: *Point) -> s32 {{\n    return vector.x + vector.y;\n}};\n"
    )
}

const RELAY_START: &str = r#"scope relay;

const geometry := scope "geometry";
const physics := scope "physics";

pub const start := fn() -> geometry.Point {
    let vector := geometry.origin();
    let speed := vector.speed();
    return vector;
};
"#;

const CLASH: &str = r#"scope clash;

const geometry := scope "geometry";
const Point := geometry.Point;

pub const Point.length_squared := fn(vector: *Point) -> s32 {
    return 0;
};

pub const zero := fn() -> s32 {
    return 0;
};
"#;

#[test]
fn r222_attachment_is_seen_by_its_visibility_and_the_declaring_scope_wins() {
    let physics = speed_attachment("physics");
    let racing = speed_attachment("racing");
    let direct = r#"scope main;

const geometry := scope "geometry";
const physics := scope "physics";

const main := fn() {
    let vector := geometry.origin();
    let length := vector.length_squared();
    let speed := vector.speed();
    let doubled := geometry.twice(&vector);
};
"#;
    let files = [(MAIN, direct), ("geometry.nl", GEOMETRY), ("physics.nl", physics.as_str())];
    assert_project_clean(&files, "a `pub` attachment goes with its type, a foreign one with the direct import");
    let hidden = direct.replace("let doubled := geometry.twice(&vector);", "let doubled := vector.doubled_x();");
    let files = [(MAIN, hidden.as_str()), ("geometry.nl", GEOMETRY), ("physics.nl", physics.as_str())];
    assert_project_one_error(&files, MAIN, "vector.doubled_x()", "a non-`pub` attachment stays in its scope");
    let further = r#"scope main;

const relay := scope "relay";

const main := fn() {
    let vector := relay.start();
    let length := vector.length_squared();
    let speed := vector.speed();
};
"#;
    let files =
        [(MAIN, further), ("geometry.nl", GEOMETRY), ("physics.nl", physics.as_str()), ("relay.nl", RELAY_START)];
    assert_project_one_error(
        &files,
        MAIN,
        "vector.speed()",
        "a `pub` attachment goes wherever its type goes, a foreign one no further than a direct import",
    );
    let twice = direct.replace(
        "const physics := scope \"physics\";",
        "const physics := scope \"physics\";\nconst racing := scope \"racing\";",
    );
    let files = [
        (MAIN, twice.as_str()),
        ("geometry.nl", GEOMETRY),
        ("physics.nl", physics.as_str()),
        ("racing.nl", racing.as_str()),
    ];
    let error = assert_project_one_error(&files, MAIN, "vector.speed()", "two foreign attachments answer one call");
    let places = span_places(&error);
    for (file, source) in [("physics.nl", physics.as_str()), ("racing.nl", racing.as_str())] {
        let place = (file.to_owned(), line_in(&[(file, source)], file, "pub const Point.speed"));
        assert!(places.contains(&place), "the error names the attachment in {file}: {places:?}");
    }
    let clashing = r#"scope main;

const geometry := scope "geometry";
const clash := scope "clash";

const main := fn() {
    let vector := geometry.origin();
    let length := vector.length_squared();
    let nothing := clash.zero();
};
"#;
    let files = [(MAIN, clashing), ("geometry.nl", GEOMETRY), ("clash.nl", CLASH)];
    assert_one_error(
        project_check(&files),
        &files,
        "clash.nl",
        "pub const Point.length_squared",
        "the declaring scope's attachment wins, the other is an error at the attachment",
    );
    let adding = CLASH.replace(
        "pub const Point.length_squared := fn(vector: *Point) -> s32 {\n    return 0;\n};",
        "pub const Point.(_ + _) := fn(left: Point, right: Point) -> Point {\n    return left;\n};",
    );
    let summing = clashing.replace("let length := vector.length_squared();", "let sum := vector + vector;");
    let files = [(MAIN, summing.as_str()), ("geometry.nl", GEOMETRY), ("clash.nl", adding.as_str())];
    assert_one_error(
        project_check(&files),
        &files,
        "clash.nl",
        "pub const Point.(_ + _)",
        "the declaring scope's operator wins, the other is an error at the attachment",
    );
}

/// The places outside `main.nl` that `nya query definition -at` the first `needle` of `main.nl` in `files` names.
fn definition_places(files: &[(&str, &str)], needle: &str) -> BTreeSet<(String, u64)> {
    let at = location_in(files, MAIN, needle, 0);
    let (code, events) = project_events(files, &["query", "definition", "-at", &at]);
    assert_eq!(code, 0, "nya query definition -at {at} answers: {events:?}");
    event_places(&events).into_iter().filter(|(file, _)| file != MAIN).collect()
}

#[test]
fn r222_go_to_definition_lands_on_the_attachment() {
    let physics = speed_attachment("physics");
    let calling = r#"scope main;

const geometry := scope "geometry";
const physics := scope "physics";

const main := fn() {
    let vector := geometry.origin();
    let length := vector.length_squared();
    let speed := vector.speed();
};
"#;
    let files = [(MAIN, calling), ("geometry.nl", GEOMETRY), ("physics.nl", physics.as_str())];
    let declaring = ("geometry.nl".to_owned(), line_in(&files, "geometry.nl", "pub const Point.length_squared"));
    assert_eq!(
        definition_places(&files, "length_squared()"),
        BTreeSet::from([declaring]),
        "the declaring scope's `pub` attachment"
    );
    let foreign = ("physics.nl".to_owned(), line_in(&files, "physics.nl", "pub const Point.speed"));
    assert_eq!(definition_places(&files, "speed()"), BTreeSet::from([foreign]), "a foreign attachment");
}

#[test]
fn r222_query_symbols_lists_every_attachment_of_a_type() {
    let physics = speed_attachment("physics");
    let importing = r#"scope main;

const geometry := scope "geometry";
const physics := scope "physics";

const Line := struct {
    count: u32;
};

const Line.doubled := fn(line: *Line) -> u32 {
    return line.count + line.count;
};

const main := fn() {
    let vector := geometry.origin();
    let speed := vector.speed();
};
"#;
    let files = [(MAIN, importing), ("geometry.nl", GEOMETRY), ("physics.nl", physics.as_str())];
    let (code, events) = project_events(&files, &["query", "symbols", "Point.*"]);
    assert_eq!(code, 0, "nya query symbols 'Point.*' answers: {events:?}");
    let expected = [
        ("geometry.nl", "pub const Point.length_squared"),
        ("geometry.nl", "pub const Point.(_ + _)"),
        ("geometry.nl", "const Point.doubled_x"),
        ("physics.nl", "pub const Point.speed"),
    ]
    .map(|(file, needle)| (file.to_owned(), line_in(&files, file, needle)));
    let listed: BTreeSet<(String, u64)> = event_places(&events).into_iter().collect();
    assert_eq!(
        listed,
        BTreeSet::from(expected),
        "the type's own attachments, private and operator ones included, and a foreign one, never the type itself, a \
         free function taking it or another type's attachment"
    );
}

const SHUFFLE_SEEDS: u64 = 10_000;

/// The declarations of the shuffled program, each complete. Two uses are errors whatever the order: `either(tiny)`
/// fits two overloads only through widening, and `pick(flag)` fits none; the other uses each resolve to one overload,
/// which the `return` type checks.
const SHUFFLED_DECLARATIONS: &[&str] = &[
    "const Wide := struct {\n    value: u64;\n};\n",
    "const Narrow := struct {\n    value: u32;\n};\n",
    "const pick := fn(x: u64) -> Wide {\n    return .{ value = x };\n};\n",
    "const pick := fn(x: u32) -> Narrow {\n    return .{ value = x };\n};\n",
    "const either := fn(x: u32) -> u32 {\n    return x;\n};\n",
    "const either := fn(x: u64) -> u64 {\n    return x;\n};\n",
    "const narrow_use := fn(small: u32) -> Narrow {\n    let chosen := pick(small);\n    return chosen;\n};\n",
    "const wide_use := fn(large: u64) -> Wide {\n    let chosen := pick(large);\n    return chosen;\n};\n",
    "const widened_use := fn(tiny: u8) -> u64 {\n    let widened := either(tiny);\n    return widened;\n};\n",
    "const missing_use := fn(flag: b8) -> Wide {\n    return pick(flag);\n};\n",
];
const SHUFFLED_ERRORS: usize = 2;

fn program(declarations: &[&str]) -> String {
    format!("scope main;\n\n{}", declarations.join("\n"))
}

/// What a shuffle keeps of a diagnostic: its code, its severity, its primary span's text and every span's text,
/// sorted. Positions, and the order of candidates that share a name, follow the declarations' order.
fn resolution_entry(diagnostic: &Value) -> (String, String, String, Vec<String>) {
    let text = |field: &Value| field.as_str().unwrap_or_default().to_owned();
    let spans = diagnostic["spans"].as_array().cloned().unwrap_or_default();
    let primary = spans.iter().find(|span| span["primary"] == true).map(|span| text(&span["text"])).unwrap_or_default();
    let mut texts: Vec<String> = spans.iter().map(|span| text(&span["text"])).collect();
    texts.sort();
    (text(&diagnostic["code"]), text(&diagnostic["severity"]), primary, texts)
}

/// The diagnostics as a sorted list of their entries.
fn resolution_record(diagnostics: &[Value]) -> Vec<(String, String, String, Vec<String>)> {
    let mut record: Vec<_> = diagnostics.iter().map(resolution_entry).collect();
    record.sort();
    record
}

#[test]
fn r282_shuffled_declarations_resolve_alike() {
    let platform = platform_with_std(Seed(0));
    let (_, code, original) = check_run(&platform, program(SHUFFLED_DECLARATIONS).as_bytes());
    assert_eq!((code, original.len()), (1, SHUFFLED_ERRORS), "the original's two errors: {original:?}");
    let expected = resolution_record(&original);
    let test = SeededTest::new("frontend", "resolve::r282_shuffled_declarations_resolve_alike", SHUFFLE_SEEDS);
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let mut order: Vec<&str> = SHUFFLED_DECLARATIONS.to_vec();
        for index in (1..order.len()).rev() {
            let other = random.below(index as u64 + 1) as usize;
            order.swap(index, other);
        }
        let (_, code, diagnostics) = check_run(&platform, program(&order).as_bytes());
        let record = resolution_record(&diagnostics);
        if code != 1 || record != expected {
            return Err(format!("the order {order:?} exits {code} with {record:?}, the original with {expected:?}"));
        }
        Ok(())
    });
}

/// Where a niche's one error stands: its primary span's text is the use, or, where R-282 names the use or the value but
/// not the span's extent, the span covers the first byte of the text given in the caller.
enum At {
    Is(&'static str),
    Covers(&'static str),
}

/// What a niche's fixture gives: it checks, or it is one error at `at` whose message holds `message` and whose
/// secondary spans and notes name each of `naming`, every candidate as its signature in source syntax, R-140. Where the
/// error names a value instead of candidates, R-282, `naming` is empty and no signature of the fixture may stand
/// among its secondary spans and notes.
enum Golden {
    Checks,
    Error {
        at: At,
        message: &'static str,
        naming: &'static [&'static str],
    },
    /// It checks, and `nya query type -at` the first byte of `at` in the caller answers `checked`, R-340: what the
    /// diagnostics cannot show, the type an expression was checked at.
    Typed {
        at: &'static str,
        checked: &'static str,
    },
    /// It is one error at `at` whose edits, R-141, hold one whose text contains `edit`: the fix R-282 names.
    Fixed {
        at: At,
        edit: &'static str,
    },
}
/// The types the fixtures share, each a struct that converts to no other, so a `return` checks the overload chosen.
const FIXTURE_TYPES: &str = "const Wide := struct {\n    value: u64;\n};\n\nconst Narrow := struct {\n    value: u32;\n};\n\n\
const Signed := struct {\n    value: s32;\n};\n\nconst Price := struct {\n    cents: s64;\n};\n\n\
const Weight := struct {\n    grams: s64;\n};\n\n";

/// One fixture per niche of R-282 and Overload and return-type resolution, parameter overloads only, P2.
const NICHES: &[(&str, &str, Golden)] = &[
    (
        "an argument's type picks the overload with that parameter type",
        "const pick := fn(x: u64) -> Wide {\n    return .{ value = x };\n};\n\n\
const pick := fn(x: u32) -> Narrow {\n    return .{ value = x };\n};\n\n\
const caller := fn(large: u64) -> Wide {\n    let chosen := pick(large);\n    return chosen;\n};\n",
        Golden::Checks,
    ),
    (
        "an untyped literal takes its parameter's type in the one overload that fits",
        "const times := fn(count: s64, price: Price) -> Price {\n    return .{ cents = count * price.cents };\n};\n\n\
const times := fn(count: s64, weight: Weight) -> Weight {\n    return .{ grams = count * weight.grams };\n};\n\n\
const caller := fn(price: Price) -> Price {\n    let total := times(3, price);\n    return total;\n};\n",
        Golden::Checks,
    ),
    (
        "a literal that several overloads hold takes its default once, R-261",
        "const pick := fn(x: s32) -> Signed {\n    return .{ value = x };\n};\n\n\
const pick := fn(x: u64) -> Wide {\n    return .{ value = x };\n};\n\n\
const caller := fn() -> Signed {\n    let chosen := pick(3);\n    return chosen;\n};\n",
        Golden::Checks,
    ),
    (
        "a literal whose default no overload holds leaves zero candidates",
        "const pick := fn(x: u32) -> Narrow {\n    return .{ value = x };\n};\n\n\
const pick := fn(x: u64) -> Wide {\n    return .{ value = x };\n};\n\n\
const caller := fn() -> Wide {\n    let chosen := pick(3);\n    return chosen;\n};\n",
        Golden::Error { at: At::Is("pick(3)"), message: "", naming: &["fn(x: u32) -> Narrow", "fn(x: u64) -> Wide"] },
    ),
    (
        "an operator joins two known operand types into the one the other widens to, R-031",
        "const caller := fn(small: u16, large: u32) -> u32 {\n    let product := small * large;\n    return product;\n};\n",
        Golden::Checks,
    ),
    (
        "an operator over two types neither widens to is an error",
        "const caller := fn(count: u32, signed: s32) -> u32 {\n    let product := count * signed;\n    return product;\n};\n",
        Golden::Error { at: At::Is("count * signed"), message: "", naming: &["u32", "s32"] },
    ),
    (
        "widening never chooses between overloads",
        "const either := fn(x: u32) -> u32 {\n    return x;\n};\n\n\
const either := fn(x: u64) -> u64 {\n    return x;\n};\n\n\
const caller := fn(tiny: u8) -> u64 {\n    let widened := either(tiny);\n    return widened;\n};\n",
        Golden::Error { at: At::Is("either(tiny)"), message: "", naming: &["fn(x: u32) -> u32", "fn(x: u64) -> u64"] },
    ),
    (
        "a name with one declaration widens its argument in the second tier",
        "const only := fn(x: u32) -> u32 {\n    return x;\n};\n\n\
const caller := fn(tiny: u8) -> u32 {\n    return only(tiny);\n};\n",
        Golden::Checks,
    ),
    (
        "an exact fit wins before the conversion tier is tried",
        "const mixed := fn(x: u8) -> Narrow {\n    return .{ value = u32.(x) };\n};\n\n\
const mixed := fn(x: u64) -> Wide {\n    return .{ value = x };\n};\n\n\
const caller := fn(tiny: u8) -> Narrow {\n    let chosen := mixed(tiny);\n    return chosen;\n};\n",
        Golden::Checks,
    ),
    (
        "a conversion deep in one argument never changes the choice at the root",
        "const inner := fn(x: u32) -> u32 {\n    return x;\n};\n\n\
const outer := fn(x: u32) -> Narrow {\n    return .{ value = x };\n};\n\n\
const outer := fn(x: u64) -> Wide {\n    return .{ value = x };\n};\n\n\
const caller := fn(tiny: u8) -> Narrow {\n    let chosen := outer(inner(tiny));\n    return chosen;\n};\n",
        Golden::Checks,
    ),
    (
        "a call leaving out a trailing default fits both overloads it cannot tell apart, R-063",
        "const step := fn(value: u32, by: u32 = 1) -> u32 {\n    return value + by;\n};\n\n\
const step := fn(value: u32) -> u32 {\n    return value;\n};\n\n\
const caller := fn(start: u32) -> u32 {\n    return step(start);\n};\n",
        Golden::Error { at: At::Is("step(start)"), message: "", naming: &["fn(value: u32, by: u32", "fn(value: u32)"] },
    ),
    (
        "a call passing the defaulted parameter fits only the overload that has it, R-063",
        "const step := fn(value: u32, by: u32 = 1) -> u32 {\n    return value + by;\n};\n\n\
const step := fn(value: u32) -> u32 {\n    return value;\n};\n\n\
const caller := fn(start: u32) -> u32 {\n    return step(start, 2);\n};\n",
        Golden::Checks,
    ),
    (
        "a pointer read fits its pointee's parameter in the first tier, R-283",
        "const read := fn(x: u32) -> Narrow {\n    return .{ value = x };\n};\n\n\
const read := fn(x: u64) -> Wide {\n    return .{ value = x };\n};\n\n\
const caller := fn(pointer: *u32) -> Narrow {\n    let chosen := read(pointer);\n    return chosen;\n};\n",
        Golden::Checks,
    ),
    (
        "a `*mut T` passes where a `*T` is wanted in the second tier, R-283",
        "const look := fn(pointer: *u32) -> u32 {\n    return pointer;\n};\n\n\
const caller := fn(pointer: *mut u32) -> u32 {\n    return look(pointer);\n};\n",
        Golden::Checks,
    ),
    (
        "an argument no overload holds is an error naming the candidates",
        "const pick := fn(x: u32) -> Narrow {\n    return .{ value = x };\n};\n\n\
const pick := fn(x: u64) -> Wide {\n    return .{ value = x };\n};\n\n\
const caller := fn(flag: b8) -> Wide {\n    let chosen := pick(flag);\n    return chosen;\n};\n",
        Golden::Error {
            at: At::Is("pick(flag)"),
            message: "",
            naming: &["fn(x: u32) -> Narrow", "fn(x: u64) -> Wide"],
        },
    ),
    (
        "an operand whose set holds several types fits only exactly, so the `u16` overload of `half` is taken",
        "const half := fn(value: u16) -> u16 {\n    return value;\n};\n\n\
const half := fn(value: u64) -> u64 {\n    return value;\n};\n\n\
const caller := fn(x: u16) -> u16 {\n    let product := half(2) * x;\n    return product;\n};\n",
        Golden::Checks,
    ),
    (
        "ambiguity counts derivations: one candidate reached by two choices below it names both",
        "const inner := fn(x: u32) -> Narrow {\n    return .{ value = x };\n};\n\n\
const inner := fn(x: *u32) -> Narrow {\n    return .{ value = x };\n};\n\n\
const outer := fn(narrow: Narrow) -> Narrow {\n    return narrow;\n};\n\n\
const caller := fn(pointer: *u32) -> Narrow {\n    return outer(inner(pointer));\n};\n",
        Golden::Error {
            at: At::Covers("inner(pointer)"),
            message: "",
            naming: &["fn(x: u32) -> Narrow", "fn(x: *u32) -> Narrow"],
        },
    ),
    (
        "a function literal without parameter types waits until the other arguments leave one candidate, R-313",
        "const apply := fn(value: u32, action: fn(item: u32) -> u32) -> u32 {\n    return action(value);\n};\n\n\
const apply := fn(value: u64, action: fn(item: u64) -> u64) -> u64 {\n    return action(value);\n};\n\n\
const caller := fn(small: u32) -> u32 {\n    let result := apply(small, fn(item) item + 1);\n    return result;\n};\n",
        Golden::Checks,
    ),
    (
        "a name written as a value waits and is checked once against the one candidate's parameter type, R-313",
        "const twice := fn(item: u32) -> u32 {\n    return item + item;\n};\n\n\
const twice := fn(item: u64) -> u64 {\n    return item + item;\n};\n\n\
const apply := fn(value: u32, action: fn(item: u32) -> u32) -> u32 {\n    return action(value);\n};\n\n\
const apply := fn(value: u64, action: fn(item: u64) -> u64) -> u64 {\n    return action(value);\n};\n\n\
const caller := fn(small: u32) -> u32 {\n    let result := apply(small, twice);\n    return result;\n};\n",
        Golden::Checks,
    ),
    (
        "a postponed literal whose candidates differ in its function type is an error naming them, R-313",
        "const run := fn(action: fn(item: u32) -> u32) -> u32 {\n    return action(1);\n};\n\n\
const run := fn(action: fn(item: u64) -> u64) -> u64 {\n    return action(1);\n};\n\n\
const caller := fn() -> u32 {\n    let result := run(fn(item) item);\n    return result;\n};\n",
        Golden::Error {
            at: At::Covers("run(fn(item) item)"),
            message: "",
            naming: &["fn(action: fn(item: u32) -> u32)", "fn(action: fn(item: u64) -> u64)"],
        },
    ),
    (
        "a reading and a writing overload differing only in pointer mutability resolve to the reading one, R-278",
        "const Counter := struct {\n    count: u32;\n};\n\n\
const Counter.view := fn(counter: *Counter) -> *u32 {\n    return &counter.count;\n};\n\n\
const Counter.view := fn(counter: *mut Counter) -> *mut u32 {\n    return &mut counter.count;\n};\n\n\
const caller := fn(start: u32) -> u32 {\n    let mut counter := Counter.{ count = start };\n    let viewed := counter.view();\n\
    return viewed;\n};\n",
        Golden::Typed { at: "viewed :=", checked: "*u32" },
    ),
    (
        "where the only fit needs a `*mut` the value cannot give, the error names the value, R-278",
        "const Counter := struct {\n    count: u32;\n};\n\n\
const Counter.bump := fn(counter: *mut Counter) -> u32 {\n    return counter.count;\n};\n\n\
const caller := fn(start: u32) -> u32 {\n    let counter := Counter.{ count = start };\n    return counter.bump();\n};\n",
        Golden::Error { at: At::Covers("counter.bump()"), message: "`counter` must be `let mut`", naming: &[] },
    ),
    (
        "the conversion tier is per node: `f(3)` over `f(?u32)` and `f(u64)` takes `u64` exactly, R-279",
        "const f := fn(x: ?u32) -> Narrow {\n    let .some(value) := x else {\n        return .{ value = 0 };\n    };\n\
    return .{ value = value };\n};\n\n\
const f := fn(x: u64) -> Wide {\n    return .{ value = x };\n};\n\n\
const caller := fn() -> Wide {\n    let chosen := f(3);\n    return chosen;\n};\n",
        Golden::Checks,
    ),
    (
        "the conversion tier is per node: `f(3)` over `f(?u32)` alone takes `u32` and wraps, R-279",
        "const f := fn(x: ?u32) -> Narrow {\n    let .some(value) := x else {\n        return .{ value = 0 };\n    };\n\
    return .{ value = value };\n};\n\n\
const caller := fn() -> Narrow {\n    let chosen := f(3);\n    return chosen;\n};\n",
        Golden::Checks,
    ),
    (
        "an expected type in no member of a set of one type converts at the wrap site, R-120",
        "const one := fn(x: u32) -> Narrow {\n    return .{ value = x };\n};\n\n\
const caller := fn(small: u32) -> ?Narrow {\n    let wrapped: ?Narrow = one(small);\n    return wrapped;\n};\n",
        Golden::Checks,
    ),
    (
        "an expected type in no member of a set of several types is an error naming the set",
        "const pick := fn(x: u32) -> Narrow {\n    return .{ value = x };\n};\n\n\
const pick := fn(x: u64) -> Wide {\n    return .{ value = x };\n};\n\n\
const caller := fn() -> ?Signed {\n    let wrapped: ?Signed = pick(3);\n    return wrapped;\n};\n",
        Golden::Error { at: At::Is("pick(3)"), message: "", naming: &["Narrow", "Wide"] },
    ),
    (
        "the expected type does not reach through an operator: `let t: u64 = a * b` over two `u32` multiplies as `u32`",
        "const caller := fn(a: u32, b: u32) -> u64 {\n    let t: u64 = a * b;\n    return t;\n};\n",
        Golden::Typed { at: "* b", checked: "u32" },
    ),
    (
        "a parameter both members of a reading and writing pair fit is an error whose fix is a typed `let`, R-278",
        "const Counter := struct {\n    count: u32;\n};\n\n\
const Counter.slot := fn(counter: *Counter) -> *u32 {\n    return &counter.count;\n};\n\n\
const Counter.slot := fn(counter: *mut Counter) -> *mut u32 {\n    return &mut counter.count;\n};\n\n\
const take := fn(value: u32) -> Narrow {\n    return .{ value = value };\n};\n\n\
const caller := fn(start: u32) -> Narrow {\n    let mut counter := Counter.{ count = start };\n\
    let chosen := take(counter.slot());\n    return chosen;\n};\n",
        Golden::Fixed { at: At::Covers("take(counter.slot())"), edit: ": *u32 = counter.slot()" },
    ),
    (
        "an untyped literal fits a `distinct` over an integer, a member of the literal class, R-033",
        "const Cents := distinct s64;\n\n\
const scale := fn(amount: Cents) -> Cents {\n    return amount;\n};\n\n\
const scale := fn(flag: b8) -> b8 {\n    return flag;\n};\n\n\
const caller := fn() -> Cents {\n    let scaled := scale(3);\n    return scaled;\n};\n",
        Golden::Checks,
    ),
];

/// The texts a diagnostic names besides its use: every span's label, every secondary span's source text and every note.
fn named_texts(diagnostic: &Value) -> Vec<String> {
    let mut texts = Vec::new();
    for span in diagnostic["spans"].as_array().into_iter().flatten() {
        texts.extend(span["label"].as_str().map(str::to_owned));
        if span["primary"] != true {
            texts.extend(span["text"].as_str().map(str::to_owned));
        }
    }
    for note in diagnostic["notes"].as_array().into_iter().flatten() {
        texts.push(note.as_str().map_or_else(|| note.to_string(), str::to_owned));
    }
    texts
}

/// Whether `diagnostic`'s primary span stands where `at` says in `source`, whose caller is its last declaration.
fn primary_at(source: &str, diagnostic: &Value, at: &At) -> bool {
    let primary = diagnostic["spans"].as_array().and_then(|spans| spans.iter().find(|span| span["primary"] == true));
    let Some(primary) = primary else { return false };
    match at {
        At::Is(text) => primary["text"].as_str() == Some(*text),
        At::Covers(text) => {
            let Some(offset) = caller_offset(source, text) else { return false };
            let start = primary["byte_start"].as_u64().map_or(usize::MAX, |start| start as usize);
            let end = primary["byte_end"].as_u64().map_or(0, |end| end as usize);
            start <= offset && offset < end
        }
    }
}

/// The byte offset of `text`'s first occurrence in `source`'s caller, its last declaration.
fn caller_offset(source: &str, text: &str) -> Option<usize> {
    let caller = source.rfind("const caller")?;
    source[caller..].find(text).map(|offset| caller + offset)
}

/// Whether `diagnostic` is the one error `golden` describes over `source`.
fn error_matches(source: &str, diagnostic: &Value, at: &At, message: &str, naming: &[&str], every: &[&str]) -> bool {
    let message_holds = diagnostic["message"].as_str().is_some_and(|text| text.contains(message));
    let named = named_texts(diagnostic);
    let names = |signature: &&str| named.iter().any(|text| text.contains(signature));
    let candidates_named = if naming.is_empty() { !every.iter().any(names) } else { naming.iter().all(names) };
    diagnostic["severity"] == "error" && primary_at(source, diagnostic, at) && message_holds && candidates_named
}

/// Whether `diagnostic` is an error at `at` carrying an edit whose text contains `edit`, R-141.
fn fix_matches(source: &str, diagnostic: &Value, at: &At, edit: &str) -> bool {
    let edits = diagnostic["edits"].as_array().into_iter().flatten();
    let carries = edits.filter_map(|entry| entry["text"].as_str()).any(|text| text.contains(edit));
    diagnostic["severity"] == "error" && primary_at(source, diagnostic, at) && carries
}

/// `nya query type -at` the first byte of `at` in `source`'s caller, over the platform `source` was checked on: the
/// `type` field of the one answer before the summary, R-340, or what it gave instead.
fn query_type_at(platform: &Platform, source: &str, at: &str) -> Result<String, String> {
    let offset = caller_offset(source, at).ok_or(format!("{at:?} is not in the caller"))?;
    let line = source[..offset].matches('\n').count() + 1;
    let column = offset - source[..offset].rfind('\n').map_or(0, |newline| newline + 1) + 1;
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let location = format!("{SOURCE_PATH}:{line}:{column}");
    let arguments = ["query", "type", "-at", &location, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let output = String::from_utf8_lossy(&console.output()).into_owned();
    let answers: Vec<Value> = output
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["event"] != "summary")
        .collect();
    match answers.as_slice() {
        [answer] if code == 0 => answer["type"].as_str().map(str::to_owned).ok_or(format!("no type in {answer}")),
        _ => Err(format!("nya query type -at {location} exits {code} with {output}")),
    }
}

/// Every `fn(...)` signature `source` declares, up to its `{`.
fn signatures(source: &str) -> Vec<&str> {
    source
        .match_indices(":= fn(")
        .filter_map(|(start, _)| {
            let signature = &source[start + ":= ".len()..];
            signature.find(" {").map(|end| &signature[..end])
        })
        .collect()
}

#[test]
fn r282_parameter_resolution_niches_match_their_goldens() {
    let platform = platform_with_std(Seed(0));
    let mut failures = Vec::new();
    for (niche, declarations, golden) in NICHES {
        let source = format!("scope main;\n\n{FIXTURE_TYPES}{declarations}");
        let (checked_platform, code, diagnostics) = check_run(&platform, source.as_bytes());
        let failure = match golden {
            Golden::Checks if (code, diagnostics.len()) == (0, 0) => None,
            Golden::Checks => Some(format!("checks, but exits {code} with {diagnostics:?}")),
            Golden::Typed { at, checked } if (code, diagnostics.len()) == (0, 0) => {
                match query_type_at(&checked_platform, &source, at) {
                    Ok(answer) if answer == *checked => None,
                    Ok(answer) => Some(format!("{at:?} checks at {checked:?}, but nya query type answers {answer:?}")),
                    Err(error) => Some(format!("{at:?} checks at {checked:?}, but {error}")),
                }
            }
            Golden::Typed { .. } => Some(format!("checks, but exits {code} with {diagnostics:?}")),
            Golden::Fixed { at, edit } => {
                if code == 1 && diagnostics.len() == 1 && fix_matches(&source, &diagnostics[0], at, edit) {
                    None
                } else {
                    Some(format!("is one error with an edit holding {edit:?}, but exits {code} with {diagnostics:?}"))
                }
            }
            Golden::Error { at, message, naming } => {
                let every = signatures(declarations);
                let matches = |diagnostic: &Value| error_matches(&source, diagnostic, at, message, naming, &every);
                if code == 1 && diagnostics.len() == 1 && matches(&diagnostics[0]) {
                    None
                } else {
                    let at = match at {
                        At::Is(text) | At::Covers(text) => text,
                    };
                    Some(format!(
                        "is one error at {at:?} with {message:?} naming {naming:?}, but exits {code} with {diagnostics:?}"
                    ))
                }
            }
        };
        if let Some(failure) = failure {
            failures.push(format!("{niche}: {failure}"));
        }
    }
    assert!(failures.is_empty(), "niches off their goldens:\n{}", failures.join("\n"));
}

/// `row`, building the array `s32[3]` of its three arguments, and `grid`, the `s32[2][3]` of rows 1, 2, 3 and 4, 5, 6,
/// both through `meta.storage_literal`, R-280.
const GRID: &str = "const row := fn(first: s32, second: s32, third: s32) -> s32[3] {
    return meta.storage_literal(s32[3], .{ items = meta.storage_literal(meta.storage(s32, 3), .{ first, second, third }) });
};

const grid := fn() -> s32[2][3] {
    return meta.storage_literal(s32[2][3], .{ items = meta.storage_literal(meta.storage(s32[3], 2), .{ row(1, 2, 3), row(4, 5, 6) }) });
};

";

/// Asserts `nya check` over `source` gives exactly one error, on the line holding `needle`, whose message is R-278's
/// "`<local>` must be `let mut`", never a list of candidates.
fn assert_let_mut_error(source: &str, needle: &str, local: &str, what: &str) {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "{what} is one error: {diagnostics:?}");
    let line = line_containing(source, needle);
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(line), "{what}: the error is on line {line}");
    let message = format!("`{local}` must be `let mut`");
    assert_eq!(diagnostics[0]["message"].as_str(), Some(message.as_str()), "{what}: the message names the fix");
}

#[test]
fn r278_a_write_through_a_let_array_is_one_error_naming_let_mut() {
    let platform = platform_with_std(Seed(0));
    let written = with_meta(&format!(
        "{NUMBERS}{GRID}const clear := fn(values: Slice(*mut s32)) {{
    values[0] = 0;
}};

const main := fn() {{
    let mut values: s32[4] = numbers();
    values[1] = 7;
    clear(values[..]);
    let mut tiles: s32[2][3] = grid();
    tiles[0][1] = 9;
}};
"
    ));
    assert_checks(
        &platform,
        written.as_bytes(),
        "a `let mut` array writes by index, nested too, and passes a writing slice",
    );
    let assigned = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let values: s32[4] = numbers();
    values[1] = 7;
}};
"
    ));
    assert_let_mut_error(&assigned, "values[1] = 7;", "values", "a write through a `let` array");
    let passed = with_meta(&format!(
        "{NUMBERS}const clear := fn(values: Slice(*mut s32)) {{
    values[0] = 0;
}};

const main := fn() {{
    let values: s32[4] = numbers();
    clear(values[..]);
}};
"
    ));
    assert_let_mut_error(&passed, "clear(values[..]);", "values", "a writing slice of a `let` array");
    let nested = with_meta(&format!(
        "{GRID}const main := fn() {{
    let tiles: s32[2][3] = grid();
    tiles[0][1] = 9;
}};
"
    ));
    assert_let_mut_error(&nested, "tiles[0][1] = 9;", "tiles", "a nested write through a `let` array of arrays");
}

#[test]
fn r278_an_index_reads_unless_its_place_writes() {
    let platform = platform_with_std(Seed(0));
    let reading = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let mut values: s32[4] = numbers();
    let view := values[..];
    let reader: Slice(*s32) = view;
    let element := &values[0];
    let held: *s32 = element;
}};
"
    ));
    assert_checks(
        &platform,
        reading.as_bytes(),
        "a slice and an address of a `let mut` array read where nothing writes",
    );
    let slice_writer = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let mut values: s32[4] = numbers();
    let view := values[..];
    let writer: Slice(*mut s32) = view;
}};
"
    ));
    assert_one_error_at(
        &platform,
        slice_writer.as_bytes(),
        line_containing(&slice_writer, "let writer"),
        "`values[..]` is a `Slice(*s32)` even on `let mut`",
    );
    let element_writer = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let mut values: s32[4] = numbers();
    let element := &values[0];
    let writer: *mut s32 = element;
}};
"
    ));
    assert_one_error_at(
        &platform,
        element_writer.as_bytes(),
        line_containing(&element_writer, "let writer"),
        "`&values[0]` is a `*s32` even on `let mut`",
    );
}

/// A `Board` whose index returns a `u32` by value, with or without the assignment shape.
fn board(assignment: &str) -> String {
    with_meta(&format!(
        "const Board := struct {{
    first: u32;
    second: u32;
}};

const Board.(_[_]) := fn(board: *Board, index: u64) -> u32 {{
    return switch index {{
        case 0: {{ board.first }};
        case _: {{ board.second }};
    }};
}};
{assignment}
const main := fn() {{
    let mut board: Board = meta.storage_literal(Board, .{{ first = 1, second = 2 }});
    let read: u32 = board[1];
    board[0] = 3;
}};
"
    ))
}

#[test]
fn r278_an_index_returning_a_value_is_no_place() {
    let platform = platform_with_std(Seed(0));
    let shape = "
const Board.(_[_] = _) := fn(board: *mut Board, index: u64, value: u32) {
    switch index {
        case 0: { board.first = value; };
        case _: { board.second = value; };
    }
};
";
    let shaped = board(shape);
    assert_checks(&platform, shaped.as_bytes(), "a value index writes through its assignment shape");
    let unshaped = board("");
    let line = line_containing(&unshaped, "board[0] = 3;");
    assert_one_error_at(&platform, unshaped.as_bytes(), line, "a value index without the assignment shape");
    let address = board(shape).replace("let read: u32 = board[1];", "let read: *u32 = &board[1];");
    assert_one_error_at(
        &platform,
        address.as_bytes(),
        line_containing(&address, "&board[1]"),
        "`&` takes only places, and a value index is none",
    );
}

#[test]
fn r278_an_index_takes_any_integer_type() {
    let platform = platform_with_std(Seed(0));
    let integers = with_meta(&format!(
        "{NUMBERS}{GRID}const main := fn() {{
    let tiles: s32[2][3] = grid();
    let y: s32 = 1;
    let x: s32 = 2;
    let tile: s32 = tiles[y][x];
    let values: s32[4] = numbers();
    let small: u8 = 1;
    let signed: s32 = 2;
    let wide: s64 = 3;
    let unsigned: u64 = 0;
    let total := values[small] + values[signed] + values[wide] + values[unsigned];
    for index in 0..4 {{
        let element: s32 = values[index];
    }}
}};
"
    ));
    assert_checks(
        &platform,
        integers.as_bytes(),
        "`u8`, `s32`, `s64` and `u64` index, `grid[y][x]` over `s32` too, with no conversion",
    );
    let boolean = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let values: s32[4] = numbers();
    let flag: b8 = true;
    let element := values[flag];
}};
"
    ));
    assert_one_error_at(
        &platform,
        boolean.as_bytes(),
        line_containing(&boolean, "values[flag]"),
        "a `b8` is no integer index",
    );
}

#[test]
fn r278_range_literals_take_one_type_from_their_operands() {
    let platform = platform_with_std(Seed(0));
    let ranges = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let values: s32[4] = numbers();
    let counted := 0..values.count;
    let over_count: Range(u64) = counted;
    let bare := 0..4;
    let over_s32: Range(s32) = bare;
    let bytes: RangeInclusive(u8) = 0..=255;
    let all: RangeFull = ..;
    let unit: Range(f32) = 0.0..1.0;
}};
"
    ));
    let any_type = with_meta(
        "const Tick := struct {
    at: u32;
};

const span := fn(ticks: Range(Tick), closed: RangeInclusive(Tick)) -> Range(Tick) {
    return ticks;
};
",
    );
    assert_checks(&platform, any_type.as_bytes(), "`Range(T)` and `RangeInclusive(T)` take any `T`");
    assert_checks(
        &platform,
        ranges.as_bytes(),
        "a range's type is its operands' one type, bare literals `s32`, floats too",
    );
    let float_slice = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let values: s32[4] = numbers();
    let part := values[0.0..1.0];
}};
"
    ));
    let line = line_containing(&float_slice, "values[0.0..1.0]");
    assert_one_error_at(&platform, float_slice.as_bytes(), line, "slicing takes a range of an integer type only");
    let bare = with_meta(
        "const main := fn() {
    let bare := 0..4;
    let wide: Range(u64) = bare;
};
",
    );
    assert_one_error_at(
        &platform,
        bare.as_bytes(),
        line_containing(&bare, "let wide"),
        "`0..4` alone is a `Range(s32)`",
    );
    let past_u8 = with_meta(
        "const main := fn() {
    let bytes: RangeInclusive(u8) = 0..=256;
};
",
    );
    assert_one_error_at(&platform, past_u8.as_bytes(), line_containing(&past_u8, "0..=256"), "`256` fits no `u8`");
}
