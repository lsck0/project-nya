//! `crates/frontend/src/interpret/entries.rs`: entries of clauses that need one another, R-084, R-311.

use std::path::Path;

use frontend::database::SourceText;

use super::super::check::depth::{checked, program};
use super::super::query;

/// `q0` to `q<count>`, each of which but the last has a clause that calls the next one in the statement `call_in`
/// writes.
fn row_of_clauses(count: usize, call_in: &dyn Fn(String) -> String) -> String {
    let step = |index: usize| {
        let call = call_in(format!("q{}(1);", index + 1));
        format!(
            "const q{index} := fn(value: $T) requires g{index}(T) {{}};\n\
             const g{index} := fn(T: type) -> b8 {{ {call} return true; }};\n"
        )
    };
    (0..count).map(step).collect::<String>() + &format!("const q{count} := fn(value: $T) {{ }};\n")
}

/// Entries of clauses that need one another take no stack, however many they are, however deep the call stands in the
/// body of each and wherever the row is met first, R-084.
#[test]
fn a_long_row_of_clauses_is_accepted_wherever_it_is_met() {
    let starts = ["const long := fn() { q0(1); };", "const short := fn() { q400(1); };"];
    for order in [[0, 1], [1, 0]] {
        let row = row_of_clauses(900, &|call| call);
        let declarations = format!("{row}{}\n{}", starts[order[0]], starts[order[1]]);
        assert_eq!(checked(&program(&declarations, "")).messages, Vec::<String>::new());
    }
    let within = |statement: &str, count: usize, call: String| {
        format!("{}{call}{}", format!("{statement} {{ ").repeat(count), " }".repeat(count))
    };
    for (row, statement, blocks) in [(780, "if true", 15), (300, "while false", 40)] {
        let declarations = row_of_clauses(row, &|call| within(statement, blocks, call));
        assert_eq!(checked(&program(&declarations, "q0(1);")).messages, Vec::<String>::new(), "{statement}");
    }
}

/// A clause that calls the function before it takes no stack either, generic or not, whichever end is written first.
#[test]
fn a_long_row_of_functions_whose_clauses_call_the_one_before_is_accepted() {
    for (parameter, result) in [("u8", "u8"), ("$T", "T")] {
        let first = format!("const w0 := fn(value: {parameter}) -> {result} {{ return value; }};\n");
        let step = |index: usize| {
            format!(
                "const w{} := fn(value: {parameter}) -> {result} requires w{index}(1) > 0 {{ return value; }};\n",
                index + 1
            )
        };
        let steps: Vec<String> = (0..4_000).map(step).collect();
        let reversed: String = steps.iter().rev().map(String::as_str).collect();
        for declarations in [format!("{first}{}", steps.concat()), format!("{reversed}{first}")] {
            let row = checked(&program(&declarations, "let last := w4000(1);"));
            assert_eq!(row.messages, Vec::<String>::new(), "{parameter}");
        }
    }
}

/// Clauses that need one another in a ring have no answer: that is one error at the call, which names the depth where
/// the types grow, R-311, and else that the entry needs itself, R-198.
#[test]
fn a_ring_of_clauses_is_one_error_at_the_call() {
    let ring = |count: usize, last: &str| {
        let step = |index: usize| {
            let held = if index + 1 == count { last } else { "?T" };
            format!(
                "const q{index} := fn(value: ?$T) requires g{index}(T) {{}};\n\
                 const g{index} := fn(T: type) -> b8 {{ let held: {held} = .none; q{}(held); return true; }};\n",
                (index + 1) % count
            )
        };
        (0..count).map(step).collect::<String>()
    };
    let two_ways = "const q0 := fn(value: ?$T) requires g(T) {};\n\
                    const g := fn(T: type) -> b8 { let a: ??T = .none; q0(a); let b: ?*T = .none; q0(b); return true; };";
    let grows = "needs itself over ever larger types, and instances nest at most 128 deep";
    let circular = "which is in error: it needs itself";
    for (declarations, reason) in [
        (ring(4, "??T"), grows),
        (ring(40, "??T"), grows),
        (two_ways.to_owned(), grows),
        (ring(1, "?T"), circular),
        (ring(400, "?T"), circular),
    ] {
        let refused = checked(&program(&declarations, "let one: ?u8 = .none; q0(one);"));
        assert_eq!(refused.errors, [("N0012".to_owned(), "q0".to_owned())], "{:?}", refused.messages);
        assert!(refused.messages[0].ends_with(reason), "{:?}", refused.messages);
    }
}

/// Entries of clauses that double at each level are refused past the bound that the instances of functions have, R-311.
#[test]
fn clauses_that_double_too_often_are_one_error() {
    let doubling = |levels: usize| {
        let level = |index: usize| {
            let next = index + 1;
            format!(
                "const q{index} := fn(value: ?$T) requires g{index}(T) {{}};\nconst g{index} := fn(T: type) -> b8 {{ \
                 let a: ??T = .none; q{next}(a); let b: ?*T = .none; q{next}(b); return true; }};\n"
            )
        };
        (0..levels).map(level).collect::<String>() + &format!("const q{levels} := fn(value: ?$T) {{}};\n")
    };
    let call = "let one: ?u8 = .none; q0(one);";
    assert_eq!(checked(&program(&doubling(8), call)).errors, []);
    let refused = checked(&program(&doubling(14), call));
    let reason = "needs others over more than 4096 lists of arguments, each written over the one before";
    assert_eq!(refused.errors, [("N0012".to_owned(), "q0".to_owned())], "{:?}", refused.messages);
    assert!(refused.messages[0].ends_with(reason), "{:?}", refused.messages);
}

/// After an edit too an entry is evaluated after those it needs, whichever end of the row the edit changed, and what
/// was known of the entries before it counts for nothing.
#[test]
fn a_long_row_of_clauses_is_checked_again_after_an_edit() {
    let row = row_of_clauses(3_000, &|call| call);
    let edited = |source: &str| SourceText::read(source.as_bytes().to_vec());
    let last = "const q3000 := fn(value: $T) { };\n";
    let held = program(&row, "q0(1);");
    let refused = held.replace(last, "const q3000 := fn(value: $T) requires false {};\n");
    let path = Path::new("/project/main.nl");
    let mut database = query::program(&[("/project/main.nl", &held)]).database;
    let file = database.file(path).expect("the file is loaded");
    assert_eq!(database.file_check_diagnostics(file), []);
    for (source, errors) in [(held.replace("q0(1);", "q0(2);"), 0), (refused, 1), (held.clone(), 0)] {
        database.apply_edit(&[path.to_path_buf()], vec![edited(&source)]);
        assert_eq!(database.file_check_diagnostics(file).len(), errors);
    }
}

/// How `S<index>` of a mixed row holds a count, a clause or both, each of which needs `S<index + 1>` in `body`.
fn mixed_link(index: usize, body: &str) -> Vec<String> {
    let counted = format!("const S{index} := struct {{ v: u8[N{index}]; }};");
    let count = |value: &str| format!("const N{index}: u64 = {value};");
    let gives_count = |name: &str| format!("const {name}{index} := fn() -> u64 {{ {body}return 1; }};");
    let holds = |head: &str| format!("const k{index} := fn({head}) -> b8 {{ {body}return true; }};");
    let called = |clause: &str| format!("const h{index} := fn(v: $T) -> u64 requires {clause} {{ return 1; }};");
    match index % 6 {
        0 => vec![counted, count(&format!("h{index}(true)")), called(&format!("k{index}(T)")), holds("T: type")],
        1 => vec![counted, count(&format!("g{index}()")), gives_count("g")],
        2 => vec![
            counted,
            format!("const N{index} := B{index} + 1;"),
            format!("const B{index}: u64 = g{index}();"),
            gives_count("g"),
        ],
        3 => vec![
            format!("const S{index} := struct {{ v: V{index}(u8); }};"),
            format!("const V{index} := struct(T: type) {{ v: ?T; }} requires k{index}(T);"),
            holds("T: type"),
        ],
        4 => vec![
            counted,
            count(&format!("h{index}(true)")),
            called(&format!("C{index}")),
            format!("const C{index}: b8 = k{index}();"),
            holds(""),
        ],
        _ => vec![
            format!("const S{index} := struct {{ v: E{index}; }};"),
            format!("const E{index} := enum u32 {{ a = B{index}; }};"),
            format!("const B{index}: u32 = g{index}();"),
            format!("const g{index} := fn() -> u32 {{ {body}return 1; }};"),
        ],
    }
}

/// `S0` to `S<count>` in the order written, each of which needs the next one through counts, constants and clauses.
/// `body_of` writes the body that needs a type, by its link and the type's name.
fn mixed_row(count: usize, body_of: &dyn Fn(usize, &str) -> String) -> Vec<String> {
    let mut declarations = vec![format!("const S{count} := struct {{ v: ?u8; }};")];
    let link = |index: usize| mixed_link(index, &body_of(index, &format!("S{}", index + 1)));
    declarations.extend((0..count).flat_map(link));
    declarations
}

/// Shuffles by a fixed generator, whose state `seed` is.
fn shuffled(mut declarations: Vec<String>, seed: u64) -> Vec<String> {
    let mut state = seed;
    for last in (1..declarations.len()).rev() {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        declarations.swap(last, (state >> 33) as usize % (last + 1));
    }
    declarations
}

/// The errors of a row in the order written, reversed and in two random ones.
fn errors_in_any_order(declarations: &[String]) -> [Vec<(String, String)>; 4] {
    let reversed = declarations.iter().rev().cloned().collect();
    [declarations.to_vec(), reversed, shuffled(declarations.to_vec(), 1), shuffled(declarations.to_vec(), 2)]
        .map(|ordered| checked(&program(&ordered.join("\n"), "let first: ?S0 = .none;")).errors)
}

const NO_ERRORS: [Vec<(String, String)>; 4] = [const { Vec::new() }; 4];

/// Counts, constants, clauses and bodies that need one another in any mixture take no stack, however many they are, in
/// whichever order they stand and however deep in its body each stands, R-084, R-198. A type that a body only points
/// to needs nothing, also one before it in the row.
#[test]
fn a_mixed_row_is_accepted_in_any_order_at_any_length() {
    let needs = |_: usize, held: &str| format!("let held: ?{held} = .none; ");
    let within =
        |_: usize, held: &str| format!("{}let held: ?{held} = .none; {}", "if true { ".repeat(60), "} ".repeat(60));
    for (count, body_of) in [(1_000, &needs as &dyn Fn(usize, &str) -> String), (300, &within)] {
        assert_eq!(errors_in_any_order(&mixed_row(count, body_of)), NO_ERRORS, "{count} links");
    }
    let pointed_to = [
        "const F := fn(at: *S) -> u8 { return 1; }; ",
        "let at: ?*S = .none; ",
        "let at: ?Slice(*S) = .none; ",
        "let at: ?*A = .none; ",
        "let at: ?*G(S) = .none; ",
        "let at: ?P = .none; ",
        "let at := null_of(); ",
    ];
    let around = |index: usize, held: &str| {
        let pointing = pointed_to[index % pointed_to.len()];
        let before = |name: &str| format!("{name}{}", index.saturating_sub(3) / 5 * 5);
        let pointing = pointing.replace("null_of", &before("null_of")).replace("*A", &format!("*{}", before("A")));
        let pointing = pointing.replace("?P", &format!("?{}", before("P"))).replace("*S", &format!("*{}", before("S")));
        let pointing = pointing.replace("G(S)", &format!("G({})", before("S")));
        if index.is_multiple_of(2) {
            format!("{pointing}let held: ?{held} = .none; ")
        } else {
            format!("let held: ?{held} = .none; {pointing}")
        }
    };
    for count in [7, 8, 9, 15, 16, 17, 18, 40, 200] {
        let mut row = mixed_row(count, &around);
        row.push("const G := struct(T: type) { v: ?*T; };".to_owned());
        for named in (0..count).step_by(5) {
            row.push(format!("const A{named} := S{named};"));
            row.push(format!("const P{named} := struct {{ own: *S{named}; }};"));
            row.push(format!("const null_of{named} := fn() -> ?*S{named} {{ return .none; }};"));
        }
        assert_eq!(errors_in_any_order(&row), NO_ERRORS, "{count} links");
    }
}

/// A circle over counts and clauses is one error in any order, R-198, also where it closes far from where it began.
#[test]
fn a_mixed_circle_is_one_error_in_any_order() {
    for count in [1, 6, 7, 8, 9, 40, 100] {
        let link = |index: usize| {
            let held = format!("let held: ?S{} = .none; ", (index + 1) % count);
            let clause = format!("k{index}(T)");
            vec![
                format!("const S{index} := struct {{ v: u8[N{index}]; }};"),
                format!("const N{index}: u64 = g{index}();"),
                format!("const g{index} := fn() -> u64 {{ h{index}(true); return 1; }};"),
                format!("const h{index} := fn(v: $T) requires {clause} {{ }};"),
                format!("const k{index} := fn(T: type) -> b8 {{ {held}return true; }};"),
            ]
        };
        let ring: Vec<String> = (0..count).flat_map(link).collect();
        for errors in errors_in_any_order(&ring) {
            let codes: Vec<&str> = errors.iter().map(|(code, _)| code.as_str()).collect();
            assert_eq!(codes.iter().filter(|&&code| code == "N0041").count(), 1, "{count} links: {codes:?}");
        }
    }
}
