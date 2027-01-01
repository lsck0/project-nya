//! The standard library's sources: lexed under their scope lines, their language items, operators, conversions and
//! precedence groups held to R-031, R-044, R-116, R-269 and R-401 until the checker reads them, and the prelude's
//! declarations to R-258.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use frontend::diagnostic::FileId;
use frontend::loader::{self, Layout, Library};
use frontend::syntax::{TokenKind, lex, scope_line_missing};
use fuzz::checkout::{library_path, std_sources};
use harness::jobs::SimulatedExecutor;
use harness::sim::{FileSystem, RealFileSystem, Seed};

use super::check::{LIBRARY_PATH, STD_PATH, platform_with_std};

const STD_UNCHECKED_HEADING: &str = "\n## Files of `std/` with mistakes\n";
const COMPILER_SPEC_PATH: &str = "docs/COMPILER_SPEC.md";
const STD_FILES_REQUIRED: &[&str] = &["core", "io", "meta"];

/// The integer scalars of R-030 and R-199, as signedness and width.
const INTEGER_TYPES: &[(char, u32)] =
    &[('u', 8), ('u', 16), ('u', 32), ('u', 64), ('u', 128), ('s', 8), ('s', 16), ('s', 32), ('s', 64), ('s', 128)];

/// The operators on every integer scalar and on the unsigned ones alone, R-116: symbol, opcode, precedence group.
const OPERATORS_EVERY_INTEGER: &[(&str, &str, &str)] = &[
    ("+", "add", "add"),
    ("-", "subtract", "add"),
    ("*", "multiply", "multiply"),
    ("+%", "add_wrap", "add"),
    ("-%", "subtract_wrap", "add"),
    ("*%", "multiply_wrap", "multiply"),
];
const OPERATORS_UNSIGNED: &[(&str, &str, &str)] = &[
    ("/", "divide", "multiply"),
    ("%", "remainder", "multiply"),
    ("&", "bit_and", "bit_and"),
    ("^", "bit_xor", "bit_xor"),
    ("|", "bit_or", "bit_or"),
];
const OPERATORS_EVERY_FLOAT: &[(&str, &str, &str)] = &[
    ("+", "float_add", "add"),
    ("-", "float_subtract", "add"),
    ("*", "float_multiply", "multiply"),
    ("/", "float_divide", "multiply"),
];
/// Each float type and the numbers that widen into it, R-031.
const FLOAT_TYPES: &[(&str, &[&str])] =
    &[("f32", &["u8", "u16", "s8", "s16"]), ("f64", &["u8", "u16", "u32", "s8", "s16", "s32", "f32"])];
const COMPARISONS: &[(&str, &str, &str)] = &[
    ("==", "equal", "equal"),
    ("!=", "not_equal", "equal"),
    ("<", "compare_less", "compare"),
    ("<=", "compare_less_equal", "compare"),
    (">", "compare_greater", "compare"),
    (">=", "compare_greater_equal", "compare"),
];

/// R-269's order, each group tighter than the next.
const PRECEDENCE_CHAINS: &[&[&str]] = &[
    &["multiply", "add", "shift", "range", "annotation", "pipe", "compare", "equal", "test", "not", "and"],
    &["bit_and", "bit_xor", "bit_or", "not", "or"],
];
/// R-269's groups no path joins: `and` and `or`, and every comparison against every bitwise group, `a & m == 0`.
const PRECEDENCE_UNRELATED_SINGLE: &[(&str, &str)] = &[("and", "or")];
const PRECEDENCE_COMPARISON_GROUPS: &[&str] = &["compare", "equal"];
const PRECEDENCE_BITWISE_GROUPS: &[&str] = &["bit_and", "bit_xor", "bit_or"];
/// R-269's literal: `..` and `< > <= >= == !=` do not chain, and every other group is `.left`, the default.
const PRECEDENCE_NONE_ASSOCIATIVE: &[&str] = &["range", "compare", "equal"];

/// The name the scope line of a `std` file states, its directory's for an `index.nl`, R-021.
fn scope_name(path: &Path) -> String {
    let named = if path.ends_with("index.nl") { path.parent().expect("a file stands in a directory") } else { path };
    named.file_stem().expect("a std file has a name").to_string_lossy().into_owned()
}

fn std_source(stem: &str) -> Vec<u8> {
    let path = Path::new("lib").join(library_path(&format!("{stem}.nl")));
    RealFileSystem::new().read(&path).expect("the std file reads")
}

/// A file's declarations, each its significant token texts up to a `;` outside brackets, joined by spaces.
fn declarations(source: &[u8]) -> Vec<String> {
    let tokens = lex(source);
    let mut declarations = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let mut depth: u32 = 0;
    for item in tokens.items(source).filter(|item| !item.kind.is_trivia() && item.kind != TokenKind::Eof) {
        match item.kind {
            TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen => depth += 1,
            TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose => depth -= 1,
            TokenKind::Semicolon if depth == 0 => {
                declarations.push(current.join(" "));
                current.clear();
                continue;
            }
            _ => {}
        }
        current.push(std::str::from_utf8(item.text).expect("std is UTF-8"));
    }
    assert!(current.is_empty(), "the file ends after a `;`: {current:?}");
    declarations
}

fn integer_name(&(signedness, width): &(char, u32)) -> String {
    format!("{signedness}{width}")
}

/// R-031: a wider type of the same signedness, or an unsigned type into a wider signed one.
fn integer_widens(from: (char, u32), to: (char, u32)) -> bool {
    to.1 > from.1 && (from.0 == to.0 || (from.0 == 'u' && to.0 == 's'))
}

fn operator_declaration(type_name: &str, (symbol, opcode, group): (&str, &str, &str), result: &str) -> String {
    format!(
        "@ precedence ( . {group} ) @ intrinsic ( \"{type_name}.{opcode}\" ) pub const {type_name} . ( _ {symbol} _ ) \
         : fn ( left : {type_name} , right : {type_name} ) -> {result}"
    )
}

#[test]
fn std_files_lex_without_error_tokens_under_their_scope_line() {
    for required in STD_FILES_REQUIRED {
        let first = declarations(&std_source(required)).into_iter().next();
        assert_eq!(first, Some(format!("scope {required}")), "{required}.nl's scope line takes no parameters");
    }
    for (path, source) in std_sources() {
        let (stem, path) = (scope_name(path), path.display());
        let tokens = lex(source);
        let errors: Vec<&str> = tokens.kinds.iter().filter(|kind| kind.is_error()).map(|kind| kind.name()).collect();
        assert!(errors.is_empty(), "{path} lexes without error tokens: {errors:?}");
        assert!(scope_line_missing(&tokens, source, FileId(0), &stem).is_none(), "{path} opens with its scope");
        let first = declarations(source).into_iter().next();
        let first = first.unwrap_or_default();
        // A scope that takes parameters states them after its name.
        let stated = first.split_once(" (").map_or(first.as_str(), |(stated, _)| stated);
        assert_eq!(stated, format!("scope {stem}"), "{path}'s first declaration is its scope line");
    }
}

/// The names of COMPILER_SPEC's Language items rows, a trailing `*` standing for a family, `gpu_*`.
fn language_item_rows() -> Vec<String> {
    let spec = RealFileSystem::new().read(Path::new(COMPILER_SPEC_PATH)).expect("COMPILER_SPEC reads");
    let spec = String::from_utf8(spec).expect("COMPILER_SPEC is UTF-8");
    let section = spec.split("\n## Language items\n").nth(1).expect("COMPILER_SPEC has a Language items section");
    let section = section.split("\n#").next().unwrap_or(section);
    section
        .lines()
        .filter_map(|line| line.strip_prefix("| `"))
        .filter_map(|cell| cell.split_once('`').map(|(name, _)| name.to_owned()))
        .collect()
}

fn language_item_row_names(rows: &[String], name: &str) -> bool {
    rows.iter().any(|row| match row.strip_suffix('*') {
        Some(family) => name.starts_with(family),
        None => row == name,
    })
}

#[test]
fn std_lang_marks_name_language_item_rows() {
    let rows = language_item_rows();
    assert!(language_item_row_names(&rows, "string"), "the rows hold `string`: {rows:?}");
    for (path, source) in std_sources() {
        for declaration in declarations(source) {
            let mut rest = declaration.as_str();
            while let Some((_, after)) = rest.split_once("@ lang ( . ") {
                let name = after.split_once(' ').map_or(after, |(name, _)| name);
                assert!(
                    language_item_row_names(&rows, name),
                    "{}'s mark `{name}` names a Language items row",
                    path.display()
                );
                rest = after;
            }
        }
    }
}

#[test]
fn std_core_marks_each_language_item_once() {
    let marked: Vec<String> =
        declarations(&std_source("core")).into_iter().filter(|text| text.starts_with("@ lang (")).collect();
    let expected = [
        "@ lang ( . void ) pub const void := struct { }",
        "@ lang ( . char ) @ niche ( 0x110000 ) @ opaque pub const char := struct { scalar : u32 ; }",
        "@ lang ( . noreturn ) pub const noreturn := union { }",
        "@ lang ( . string ) pub const String := struct { start : * u8 ; count : meta . Count ; }",
        "@ lang ( . c_longdouble ) @ opaque pub const c_longdouble := struct { bytes : c_type ( \"long double\" ) ; }",
        "@ lang ( . option ) pub const Option := union ( T : type ) { @ implicit some : T ; none ; }",
        "@ lang ( . result ) pub const Result := union ( T : type , E : type ) { @ implicit value : T ; error : E ; }",
        "@ lang ( . branch ) pub const Branch := union ( T : type , R : type ) { proceed : T ; stop : R ; }",
        "@ lang ( . slice ) pub const Slice := struct ( P : type ) { start : P = meta . dangling ( P ) ; \
         count : meta . Count = 0 ; } requires meta . kind ( P ) is . pointer",
        "@ lang ( . fallible ) const Fallible . is_failure : fn ( value : * Self ) -> b8",
        "@ lang ( . literal_struct ) pub const type . ( . { _ } ) := fn ( T : type , literal : meta . Literal ) -> \
         meta . Code { return meta . storage_literal ( T , literal ) ; }",
        "@ lang ( . test_tag ) pub const test := struct { }",
    ];
    for item in expected {
        assert_eq!(marked.iter().filter(|text| *text == item).count(), 1, "language/core.nl declares `{item}` once");
    }
    let precedence: Vec<&String> =
        marked.iter().filter(|text| text.starts_with("@ lang ( . precedence ) pub const PRECEDENCE :=")).collect();
    assert_eq!(precedence.len(), 1, "one precedence item");
    let lookup = "@ lang ( . string_switch ) const string_case_find := fn ( text : String , cases : String , \
                  longest : u64 , table : Slice ( * u32 ) ) -> u32 {";
    assert_eq!(marked.iter().filter(|text| text.starts_with(lookup)).count(), 1, "one lookup of a string `switch`");
    assert!(precedence[0].contains(":= meta . precedence_groups ( . {"), "its value is the groups literal");
    assert_eq!(marked.len(), expected.len() + 2, "no other item: {marked:?}");
}

#[test]
fn std_core_declares_scalar_operators_and_widening_conversions_exactly() {
    let mut expected = Vec::new();
    for integer in INTEGER_TYPES {
        let name = integer_name(integer);
        let unsigned = if integer.0 == 'u' { OPERATORS_UNSIGNED } else { &[] };
        for &operator in OPERATORS_EVERY_INTEGER.iter().chain(unsigned) {
            expected.push(operator_declaration(&name, operator, &name));
        }
        let (prefix, operation) = if integer.0 == 'u' { ("~", "bit_not") } else { ("-", "negate") };
        expected.push(format!(
            "@ intrinsic ( \"{name}.{operation}\" ) pub const {name} . ( {prefix} _ ) : fn ( value : {name} ) -> {name}"
        ));
        for &comparison in COMPARISONS {
            expected.push(operator_declaration(&name, comparison, "b8"));
        }
        for &from in INTEGER_TYPES.iter().filter(|&&from| integer_widens(from, *integer)) {
            let source = integer_name(&from);
            expected.push(format!(
                "@ intrinsic ( \"{source}.convert.{name}\" ) pub const {name} . ( _ ) : \
                 fn ( value : {source} ) -> {name}"
            ));
        }
    }
    for (float, sources) in FLOAT_TYPES {
        for &operator in OPERATORS_EVERY_FLOAT {
            expected.push(operator_declaration(float, operator, float));
        }
        for &comparison in COMPARISONS {
            expected.push(operator_declaration(float, comparison, "b8"));
        }
        expected.push(format!(
            "@ intrinsic ( \"{float}.float_negate\" ) pub const {float} . ( - _ ) : fn ( value : {float} ) -> {float}"
        ));
        for source in *sources {
            expected.push(format!(
                "@ intrinsic ( \"{source}.convert.{float}\" ) pub const {float} . ( _ ) : \
                 fn ( value : {source} ) -> {float}"
            ));
        }
    }
    for &equality in &COMPARISONS[..2] {
        expected.push(operator_declaration("b8", equality, "b8"));
    }
    // The shifts of the unsigned types count by any unsigned type, R-116.
    for name in ["u8", "u16", "u32", "u64", "u128"] {
        for (symbol, operation) in [("<<", "shift_left"), (">>", "shift_right")] {
            expected.push(format!(
                "@ precedence ( . shift ) @ intrinsic ( \"{name}.{operation}\" ) pub const {name} . ( _ {symbol} _ ) : \
                 fn ( value : {name} , count : $ U ) -> {name} requires U : Unsigned"
            ));
        }
    }
    // What an index reads as a `u64` through, R-278.
    for source in ["u8", "u16", "u32"] {
        expected.push(format!(
            "@ intrinsic ( \"{source}.convert.u64\" ) pub const {source} . offset : fn ( value : {source} ) -> u64"
        ));
    }
    expected
        .push("@ intrinsic ( \"s64.convert_wrap.u64\" ) pub const s64 . offset : fn ( value : s64 ) -> u64".to_owned());
    for (name, source) in [("s64_bits", "s64"), ("u128_low", "u128"), ("s128_low", "s128")] {
        expected.push(format!(
            "@ intrinsic ( \"{source}.convert_wrap.u64\" ) const {name} : fn ( value : {source} ) -> u64"
        ));
    }
    // What a string's hash keeps of its product, R-111.
    expected.push("@ intrinsic ( \"u64.convert_wrap.u32\" ) const u64_low : fn ( value : u64 ) -> u32".to_owned());
    // What each of C's number types is on the target, R-304, and the type of a C function's address, R-201.
    expected.push("@ intrinsic ( \"meta.c_type\" ) const c_type : fn ( name : String ) -> type".to_owned());
    expected.push("@ intrinsic ( \"meta.c_fn\" ) pub const c_fn : fn ( F : type ) -> type".to_owned());
    let mut declared: Vec<String> = declarations(&std_source("core"))
        .into_iter()
        .filter(|text| text.starts_with("@ precedence") || text.starts_with("@ intrinsic"))
        // A parameter list broken one per line, R-004, ends in a comma the same list on one line lacks.
        .map(|text| text.replace(" , )", " )"))
        // `and`, `or` and `not` are templates over `b8`, R-101.
        .filter(|text| !text.contains("-> meta . Code"))
        // The comparisons of characters and strings are nya, R-108, R-110.
        .filter(|text| !["char", "String"].iter().any(|owner| text.contains(&format!("pub const {owner} . ("))))
        // The ranges are nya, not intrinsics, R-278.
        .filter(|text| !text.starts_with("@ precedence ( . range )"))
        .collect();
    expected.sort();
    declared.sort();
    let missing: Vec<&String> = expected.iter().filter(|text| !declared.contains(text)).collect();
    let extra: Vec<&String> = declared.iter().filter(|text| !expected.contains(text)).collect();
    assert!(missing.is_empty() && extra.is_empty(), "missing {missing:?}, beyond R-031 and R-116 {extra:?}");
    assert_eq!(declared, expected, "each declared once");
}

#[test]
fn std_core_precedence_groups_order_by_r269_and_hold_every_operator_group() {
    let core = std_source("core");
    let declarations = declarations(&core);
    let literal = declarations.iter().find(|text| text.contains("pub const PRECEDENCE")).expect("PRECEDENCE");
    let texts: Vec<&str> = literal.split(' ').collect();
    let start = texts.windows(3).position(|window| window == ["(", ".", "{"]).expect("the groups literal") + 3;
    let mut groups: Vec<&str> = Vec::new();
    let mut associativity: Vec<(&str, &str)> = Vec::new();
    let mut tighter: Vec<(&str, &str)> = Vec::new();
    let mut depth: u32 = 0;
    let mut index = start;
    while index < texts.len() && !(depth == 0 && texts[index] == "}") {
        match texts[index] {
            "{" => depth += 1,
            "}" => depth -= 1,
            "." if texts[index - 1] == "=" && texts[index - 2] == "associativity" => {
                associativity.push((*groups.last().expect("an entry"), texts[index + 1]));
            }
            "." if texts[index - 1] == "=" => {}
            "." if depth == 0 => groups.push(texts[index + 1]),
            "." if depth == 2 => {
                let edge = (*groups.last().expect("an entry"), texts[index + 1]);
                let relation = texts[..index].iter().rev().find(|text| text.ends_with("_than")).expect("a relation");
                tighter.push(if *relation == "higher_than" { edge } else { (edge.1, edge.0) });
            }
            _ => {}
        }
        index += 1;
    }
    let reaches = |from: &str, to: &str| {
        let mut frontier = vec![from];
        let mut seen: Vec<&str> = Vec::new();
        while let Some(group) = frontier.pop() {
            for &(_, next) in tighter.iter().filter(|(source, _)| *source == group) {
                if next == to {
                    return true;
                }
                if !seen.contains(&next) {
                    seen.push(next);
                    frontier.push(next);
                }
            }
        }
        false
    };
    for group in &groups {
        assert!(!reaches(group, group), "the group graph is acyclic at `{group}`");
    }
    for chain in PRECEDENCE_CHAINS {
        for pair in chain.windows(2) {
            assert!(reaches(pair[0], pair[1]), "`{}` binds tighter than `{}`", pair[0], pair[1]);
        }
    }
    let comparison_bitwise = PRECEDENCE_COMPARISON_GROUPS
        .iter()
        .flat_map(|&comparison| PRECEDENCE_BITWISE_GROUPS.iter().map(move |&bitwise| (comparison, bitwise)));
    for (left, right) in PRECEDENCE_UNRELATED_SINGLE.iter().copied().chain(comparison_bitwise) {
        assert!(!reaches(left, right) && !reaches(right, left), "`{left}` and `{right}` are unrelated");
    }
    let none_associative: Vec<&str> =
        associativity.iter().filter(|(_, value)| *value == "none").map(|(group, _)| *group).collect();
    assert_eq!(none_associative, PRECEDENCE_NONE_ASSOCIATIVE, "only the range and the comparisons do not chain");
    assert!(
        associativity.iter().all(|(_, value)| ["none", "left"].contains(value)),
        "every other group is `.left`: {associativity:?}"
    );
    for declaration in declarations.iter().filter(|text| text.starts_with("@ precedence ( .")) {
        let group = declaration.split(' ').nth(4).expect("a group name");
        assert!(groups.contains(&group), "`{group}` of `{declaration}` is declared");
    }
}

/// The prelude's names P6 brings, R-258, as declared after `pub const`, spaces dropped: `Result`, the attachments that
/// give `?` and `!` with the `from_residual` each early return calls, R-036, the free `(_ |> _)` macro, R-218, and the
/// `f` macro behind `f"..."`, R-281.
const PRELUDE_NAMES_P6: &[&str] = &[
    "Result",
    "Option.(_?)",
    "Result.(_?)",
    "Result.(_!)",
    "Option.from_residual",
    "Result.from_residual",
    "(_|>_)",
    "f",
];

#[test]
fn r258_std_core_declares_result_propagation_unwrap_pipe_and_format() {
    let declared: Vec<String> = declarations(&std_source("core"))
        .into_iter()
        .map(|text| text.split_whitespace().collect::<String>())
        .filter_map(|text| text.split_once("pubconst").map(|(_, rest)| rest.to_owned()))
        .collect();
    for name in PRELUDE_NAMES_P6 {
        let count =
            declared.iter().filter(|rest| rest.strip_prefix(name).is_some_and(|after| after.starts_with(':'))).count();
        assert_eq!(count, 1, "language/core.nl declares `pub const {name}` once");
    }
}

/// R-101's lazy boolean operators in `language/core`: each group, and each declaration's name through its signature
/// with the spaces dropped, the left operand eager and the right lazy, `$right: meta.Code`. A name is free or attached
/// to `b8`.
const BOOLEAN_TEMPLATES: &[(&str, &str)] = &[
    ("@precedence(.and)", "(_and_):=fn(left:b8,$right:meta.Code)->meta.Code{"),
    ("@precedence(.or)", "(_or_):=fn(left:b8,$right:meta.Code)->meta.Code{"),
];
const NOT_GROUP: &str = "@precedence(.not)";
const NOT_NAME: &str = "(not_):=fn(";
const BOOLEAN_DECLARED_AS: &[&str] = &["pubconst", "pubconstb8."];

/// The one declaration of `language/core` whose spaceless text holds `name` right after `pub const` or `pub const b8.`,
/// split there into what comes before the name and what follows it.
fn boolean_declaration<'a>(declarations: &'a [String], name: &str) -> (&'a str, &'a str) {
    let declared: Vec<(&str, &str)> = declarations
        .iter()
        .filter_map(|text| text.split_once(name))
        .filter(|(before, _)| BOOLEAN_DECLARED_AS.iter().any(|form| before.ends_with(form)))
        .collect();
    assert_eq!(declared.len(), 1, "language/core.nl declares `{name}` once, free or on `b8`: {declared:?}");
    declared[0]
}

#[test]
fn r101_std_core_declares_and_or_as_lazy_templates_and_not_over_b8() {
    let declarations: Vec<String> =
        declarations(&std_source("core")).into_iter().map(|text| text.replace(' ', "")).collect();
    for (group, signature) in BOOLEAN_TEMPLATES {
        let (attributes, body) = boolean_declaration(&declarations, signature);
        assert!(attributes.contains(group), "`{signature}` joins `{group}`: {attributes}");
        assert!(body.starts_with("returnquote{"), "`{signature}` is a template, its body one `quote`: {body}");
    }
    let (attributes, parameters) = boolean_declaration(&declarations, NOT_NAME);
    assert!(attributes.contains(NOT_GROUP), "`(not _)` joins `{NOT_GROUP}`: {attributes}");
    let (parameter, _) = parameters.split_once(')').expect("one parameter list");
    assert!(parameter.ends_with(":b8") && !parameter.contains(','), "`not` takes one `b8`: {parameters}");
}

/// R-257's open ranges, R-278: each name with the spaces dropped, its operand placeholder on the side the fixity rule
/// reads, postfix `(_ ..)`, prefix `(.. _)` and nullary `(..)`, with the infix forms beside them.
const RANGE_NAMES: &[&str] = &["(_..):=", "(.._):=", "(..):=", "(_.._):=", "(_..=_):="];

#[test]
fn r257_std_core_names_the_open_ranges_by_the_fixity_rule() {
    let declarations: Vec<String> =
        declarations(&std_source("core")).into_iter().map(|text| text.replace(' ', "")).collect();
    for name in RANGE_NAMES {
        let declared = declarations.iter().filter(|text| text.contains(name)).count();
        assert!(declared >= 1, "language/core.nl declares `{name}`");
    }
}

/// A program reaching `std/hot` through its one public call.
const HOT_CALLER: &[u8] =
    b"scope main;\n\nconst hot := scope \"std/hot\";\n\nconst main := fn() {\n    hot.safe_point();\n};\n";

/// The functions of `std/hot`'s nya side, COMPILER_SPEC, Hot reload (compiler side): the safe point of R-019, its slot
/// table swap and R-353's token check, each defined in nya with its body.
const HOT_FUNCTIONS: &[&str] = &["safe_point", "slots_swap", "token_check"];

#[test]
fn r019_std_hot_declares_the_safe_point_slot_swap_and_token_check_in_nya() {
    let source = std_source("hot");
    let declarations = declarations(&source);
    assert_eq!(declarations.first().map(String::as_str), Some("scope hot"), "std/hot.nl opens with its scope line");
    for name in HOT_FUNCTIONS {
        let defined = declarations
            .iter()
            .filter(|declaration| {
                let signature = declaration.strip_prefix("pub ").unwrap_or(declaration);
                signature.starts_with(&format!("const {name} := fn (")) && declaration.ends_with('}')
            })
            .count();
        assert_eq!(defined, 1, "std/hot.nl defines `{name}` once, in nya, with its body");
    }
    let safe_points =
        declarations.iter().filter(|declaration| declaration.starts_with("pub const safe_point := fn ( ) {"));
    assert_eq!(safe_points.count(), 1, "`hot.safe_point()` is public and takes no argument");
    let platform = crate::check::platform_with_std(harness::sim::Seed(0));
    let (_, code, diagnostics) = crate::check::check_run(&platform, HOT_CALLER);
    assert_eq!((code, diagnostics.len()), (0, 0), "std/hot checks through its caller: {diagnostics:?}");
}

/// The backticked `meta.` names of the `meta` row named `family` of COMPILER_SPEC's Intrinsics table, its second cell.
fn intrinsic_meta_names(family: &str) -> Vec<String> {
    let spec = RealFileSystem::new().read(Path::new(COMPILER_SPEC_PATH)).expect("COMPILER_SPEC reads");
    let spec = String::from_utf8(spec).expect("COMPILER_SPEC is UTF-8");
    let section = spec.split("\n### Intrinsics\n").nth(1).expect("COMPILER_SPEC has an Intrinsics section");
    let row = section
        .lines()
        .find(|line| line.starts_with(&format!("| `meta` {family} ")))
        .unwrap_or_else(|| panic!("the Intrinsics table has the `meta` {family} row"));
    let names = row.split('|').nth(2).expect("the row has a names cell");
    names.split('`').skip(1).step_by(2).filter(|name| name.starts_with("meta.")).map(str::to_owned).collect()
}

/// The one declaration of `std/meta.nl` carrying the mark `@intrinsic("<name>"`, with or without options.
fn intrinsic_declaration(declarations: &[String], name: &str) -> String {
    let mark = format!("@ intrinsic ( \"{name}\"");
    let found: Vec<&String> = declarations
        .iter()
        .filter(|text| text.split(&mark).nth(1).is_some_and(|rest| rest.starts_with(" )") || rest.starts_with(" ,")))
        .collect();
    assert_eq!(found.len(), 1, "std/meta.nl declares `{name}` once as an intrinsic: {found:?}");
    found[0].clone()
}

/// The `meta` primitives P5's gate fixtures call beyond those the Intrinsics table names, each one `std/meta` declares,
/// since it lists the whole primitive set, R-247.
const META_PRIMITIVES_CALLED: &[&str] = &[
    "meta.marks",
    "meta.parameters",
    "meta.result",
    "meta.tags",
    "meta.tag_find",
    "meta.tagged_in",
    "meta.scope_make",
    "meta.type_info",
    "meta.any",
    "meta.cast",
    "meta.body",
    "meta.uses",
    "meta.files",
    "meta.imports",
    "meta.clause",
    "meta.source",
    "meta.value",
    "meta.fail_at",
    "meta.fail_at_value",
    "meta.declaration",
    "meta.size_of",
    "meta.arena",
    "meta.field_get",
];

#[test]
fn r247_std_meta_declares_every_meta_primitive_and_type_as_a_bodiless_intrinsic() {
    let declarations = declarations(&std_source("meta"));
    let primitives = intrinsic_meta_names("primitives");
    let types = intrinsic_meta_names("types");
    assert!(primitives.len() >= 15 && types.len() >= 15, "the rows list the primitives {primitives:?} and {types:?}");
    let called = META_PRIMITIVES_CALLED.iter().map(|name| (*name).to_owned());
    let mut names: Vec<String> = primitives.iter().chain(&types).cloned().chain(called).collect();
    names.sort();
    names.dedup();
    for name in &names {
        let declaration = intrinsic_declaration(&declarations, name);
        let short = name.strip_prefix("meta.").expect("a meta name");
        assert!(declaration.contains(&format!(") pub const {short} :")), "`{name}` is declared `pub const {short}:`");
        assert!(!declaration.contains(":="), "`{name}` has no body: {declaration}");
    }
    for name in ["meta.trap", "meta.check"] {
        let declaration = intrinsic_declaration(&declarations, name);
        let effect = format!("@ intrinsic ( \"{name}\" , . {{ effect = true }} )");
        assert!(declaration.contains(&effect), "`{name}` has an effect: {declaration}");
    }
    for name in ["meta.fields", "meta.tagged", "meta.same", "meta.element"] {
        let declaration = intrinsic_declaration(&declarations, name);
        assert!(declaration.contains(&format!("@ intrinsic ( \"{name}\" )")), "`{name}` is pure: {declaration}");
    }
}

#[test]
fn r248_std_declares_the_executable_root_as_a_language_item_by_mode() {
    let roots: Vec<String> = std_sources()
        .flat_map(|(_, source)| declarations(source))
        .filter(|text| text.contains("@ lang ( . root )"))
        .collect();
    assert_eq!(roots.len(), 1, "one std declaration is the root item: {roots:?}");
    assert!(roots[0].contains(":= fn ( mode : build . Mode )"), "the root takes the build mode: {}", roots[0]);
}

#[test]
fn r248_std_core_declares_slice_as_the_slice_language_item() {
    let slices: Vec<String> =
        declarations(&std_source("core")).into_iter().filter(|text| text.contains("@ lang ( . slice )")).collect();
    assert_eq!(slices.len(), 1, "one language/core declaration is the slice item: {slices:?}");
    let slice = &slices[0];
    for part in ["pub const Slice := struct ( P", "start :", "count :"] {
        assert!(
            slice.contains(part),
            "the slice item is `Slice(P)` with `start` and `count`, holding `{part}`: {slice}"
        );
    }
}

/// What a check says of each file of `std/` and `language/`, all read whole in one program as `nya check` over a file
/// reads that one: the first diagnostic of a file with mistakes. A form of a later phase is none. No target takes part
/// in a check before `build.target` does, so this one stands for all.
fn std_mistakes() -> BTreeMap<String, String> {
    let platform = platform_with_std(Seed(0));
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let roots: Vec<PathBuf> = std_sources().map(|(path, _)| Path::new(LIBRARY_PATH).join(path)).collect();
    let loaded =
        loader::load_roots(&platform, &SimulatedExecutor::new(Seed(0)), layout, &roots, backend::lower::spirv_compile);
    let database = &loaded.database;
    assert_eq!(database.files().len(), roots.len(), "every file of them is one of the program's");
    let mut mistakes = BTreeMap::new();
    for &file in database.files() {
        assert!(database.file_outline(file).is_none(), "{} is read whole", database.path(file).display());
        let path = database.path(file);
        let path = path.strip_prefix(STD_PATH).or_else(|_| path.strip_prefix(LIBRARY_PATH)).expect("a file of lib/");
        let (diagnostics, _) = loaded.file_check(file);
        if let Some(first) = diagnostics.first() {
            mistakes.insert(path.display().to_string(), format!("{} {}", first.code, first.message));
        }
    }
    mistakes
}

/// A build leaves out what a program does not reach of `std/`, so every file is held to the rules here, whole. Those
/// written ahead of the compiler stand in `docs/TODO.md`, which loses each one that checks clean.
#[test]
fn every_file_of_std_checks_clean_whole_or_is_named_in_the_to_do_list() {
    let to_do = String::from_utf8(RealFileSystem::new().read(Path::new("docs/TODO.md")).expect("docs/TODO.md reads"));
    let to_do = to_do.expect("TODO.md is UTF-8");
    let section = to_do.split(STD_UNCHECKED_HEADING).nth(1).expect("TODO.md has the section of unchecked files");
    let section = section.split("\n## ").next().unwrap_or_default();
    let named: BTreeSet<&str> = section.split('`').skip(1).step_by(2).filter(|name| name.ends_with(".nl")).collect();
    let mistakes = std_mistakes();
    let unnamed: Vec<_> = mistakes.iter().filter(|(path, _)| !named.contains(path.as_str())).collect();
    assert!(unnamed.is_empty(), "files of std/ with mistakes: {unnamed:#?}");
    let clean: Vec<_> = named.iter().filter(|path| !mistakes.contains_key(**path)).collect();
    assert!(clean.is_empty(), "TODO.md names files that check clean or are gone, take them out: {clean:?}");
}
