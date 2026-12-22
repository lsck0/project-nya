//! The standard library's sources: lexed under their scope lines, their language items, operators, conversions and
//! precedence groups held to R-031, R-044, R-116, R-269 and R-401 until the checker reads them.

use std::path::Path;

use frontend::diagnostic::FileId;
use frontend::syntax::{TokenKind, lex, scope_line_missing};
use harness::sim::{FileSystem, RealFileSystem};

const STD_DIRECTORY: &str = "std";
const COMPILER_SPEC_PATH: &str = "docs/COMPILER_SPEC.md";
const STD_FILES_REQUIRED: &[&str] = &["core", "io", "meta"];

/// The integer scalars of R-030 and R-199, as signedness and width.
const INTEGER_TYPES: &[(char, u32)] =
    &[('u', 8), ('u', 16), ('u', 32), ('u', 64), ('u', 128), ('s', 8), ('s', 16), ('s', 32), ('s', 64), ('s', 128)];

/// The operators on every integer scalar and on the unsigned ones alone, R-116: symbol, opcode, precedence group.
const OPERATORS_EVERY_INTEGER: &[(&str, &str, &str)] =
    &[("+", "add", "add"), ("-", "sub", "add"), ("*", "mul", "multiply")];
const OPERATORS_UNSIGNED: &[(&str, &str, &str)] = &[
    ("/", "div", "multiply"),
    ("%", "rem", "multiply"),
    ("&", "and", "bit_and"),
    ("^", "xor", "bit_xor"),
    ("|", "or", "bit_or"),
];
const COMPARISONS: &[(&str, &str, &str)] = &[
    ("==", "compare_eq", "equal"),
    ("!=", "compare_ne", "equal"),
    ("<", "compare_lt", "compare"),
    ("<=", "compare_le", "compare"),
    (">", "compare_gt", "compare"),
    (">=", "compare_ge", "compare"),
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

/// Every `std` file's stem and bytes.
fn std_sources() -> Vec<(String, Vec<u8>)> {
    let files = RealFileSystem::new();
    let mut sources: Vec<(String, Vec<u8>)> = files
        .read_dir(Path::new(STD_DIRECTORY))
        .expect("std/ lists")
        .into_iter()
        .map(|path| {
            let stem = path.file_stem().expect("a std file has a name").to_string_lossy().into_owned();
            (stem, files.read(&path).expect("a std file reads"))
        })
        .collect();
    sources.sort();
    sources
}

fn std_source(stem: &str) -> Vec<u8> {
    let path = Path::new(STD_DIRECTORY).join(format!("{stem}.nl"));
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
    let sources = std_sources();
    for required in STD_FILES_REQUIRED {
        assert!(sources.iter().any(|(stem, _)| stem == required), "std/{required}.nl exists");
    }
    for (stem, source) in &sources {
        let tokens = lex(source);
        let errors: Vec<&str> = tokens.kinds.iter().filter(|kind| kind.is_error()).map(|kind| kind.name()).collect();
        assert!(errors.is_empty(), "std/{stem}.nl lexes without error tokens: {errors:?}");
        assert!(scope_line_missing(&tokens, source, FileId(0), stem).is_none(), "std/{stem}.nl opens with its scope");
        let first = declarations(source).into_iter().next();
        assert_eq!(first, Some(format!("scope {stem}")), "std/{stem}.nl's first declaration is its scope line");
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
    for (stem, source) in std_sources() {
        for declaration in declarations(&source) {
            let mut rest = declaration.as_str();
            while let Some((_, after)) = rest.split_once("@ lang ( . ") {
                let name = after.split_once(' ').map_or(after, |(name, _)| name);
                assert!(
                    language_item_row_names(&rows, name),
                    "std/{stem}.nl's mark `{name}` names a Language items row"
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
        "@ lang ( . noreturn ) pub const noreturn := union { }",
        "@ lang ( . string ) pub const String := struct { start : * u8 ; count : u64 ; }",
    ];
    for item in expected {
        assert_eq!(marked.iter().filter(|text| *text == item).count(), 1, "std/core.nl declares `{item}` once");
    }
    let precedence: Vec<&String> =
        marked.iter().filter(|text| text.starts_with("@ lang ( . precedence ) pub const PRECEDENCE :=")).collect();
    assert_eq!(precedence.len(), 1, "one precedence item");
    assert!(precedence[0].contains(":= meta . precedence_groups ( . {"), "its value is the groups literal");
    assert_eq!(marked.len(), expected.len() + 1, "no other item: {marked:?}");
}

#[test]
fn std_core_declares_integer_operators_and_widening_conversions_exactly() {
    let mut expected = Vec::new();
    for integer in INTEGER_TYPES {
        let name = integer_name(integer);
        let unsigned = if integer.0 == 'u' { OPERATORS_UNSIGNED } else { &[] };
        for &operator in OPERATORS_EVERY_INTEGER.iter().chain(unsigned) {
            expected.push(operator_declaration(&name, operator, &name));
        }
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
    for &equality in &COMPARISONS[..2] {
        expected.push(operator_declaration("b8", equality, "b8"));
    }
    let mut declared: Vec<String> = declarations(&std_source("core"))
        .into_iter()
        .filter(|text| text.starts_with("@ precedence") || text.starts_with("@ intrinsic"))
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

/// R-101's lazy boolean operators in `std/core`: each group, and each declaration's name through its signature with the
/// spaces dropped, the left operand eager and the right lazy, `$right: meta.Code`. A name is free or attached to `b8`.
const BOOLEAN_TEMPLATES: &[(&str, &str)] = &[
    ("@precedence(.and)", "(_and_):=fn(left:b8,$right:meta.Code)->meta.Code{"),
    ("@precedence(.or)", "(_or_):=fn(left:b8,$right:meta.Code)->meta.Code{"),
];
const NOT_GROUP: &str = "@precedence(.not)";
const NOT_NAME: &str = "(not_):=fn(";
const BOOLEAN_DECLARED_AS: &[&str] = &["pubconst", "pubconstb8."];

/// The one declaration of `std/core` whose spaceless text holds `name` right after `pub const` or `pub const b8.`, split
/// there into what comes before the name and what follows it.
fn boolean_declaration<'a>(declarations: &'a [String], name: &str) -> (&'a str, &'a str) {
    let declared: Vec<(&str, &str)> = declarations
        .iter()
        .filter_map(|text| text.split_once(name))
        .filter(|(before, _)| BOOLEAN_DECLARED_AS.iter().any(|form| before.ends_with(form)))
        .collect();
    assert_eq!(declared.len(), 1, "std/core.nl declares `{name}` once, free or on `b8`: {declared:?}");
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
        assert!(declared >= 1, "std/core.nl declares `{name}`");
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
