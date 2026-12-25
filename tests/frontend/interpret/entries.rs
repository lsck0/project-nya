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
