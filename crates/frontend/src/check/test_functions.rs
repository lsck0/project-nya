//! The functions a program tags with the prelude's `#test`, R-009, as `meta.tagged` will list them, R-175.
//!
//! 1. `test_functions_find` goes through the files read whole, takes the functions with a tag of the item `test_tag`
//!    and orders them by name.
//! 2. `test_result` says of each what its return tells of it, or why it does not run.
//! 3. `unnamed_hash` gives the hash that finds a test again under another name, R-443.
//!
//! `test_misuse` is what the check of the tag itself asks, so every build reports a `#test` that is no test.

use super::tags::declaration_tags;
use super::types::type_symbol;
use super::{Db, Implementation, Signature, Type, declaration_name_span, function_symbol};
use crate::database::{self as queries, Database, Declaration, DeclarationKind, Instance, declaration_name};
use crate::syntax::TokenIndex;

/// A function `nya test` runs: its `name` is its stable symbol without the return type, `main.adds()`, and its `hash`
/// that of its tokens without its name.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TestFunction {
    pub declaration: Declaration,
    pub name: String,
    pub hash: u64,
    pub result: TestResult,
}

const _: () = assert!(size_of::<TestFunction>() == 48);

/// What a test's return tells of it: nothing, or a failure that the instance held here finds in the returned value. One
/// that takes arguments waits for the phase that draws them, R-166, and any other return is
/// wrong, which `test_misuse` reports.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TestResult {
    Nothing,
    MayFail(Instance),
    TakesArguments,
    Wrong,
}

/// The tests of a program that checked, by name.
pub(crate) fn test_functions_find(database: &Database) -> Vec<TestFunction> {
    let Some(tag) = queries::language_item(database, "test_tag") else { return Vec::new() };
    let tag = Type::named(database, tag);
    let mut tests = Vec::new();
    for file in database.scopes_lowered().into_iter().filter(|&file| !database.is_outlined(file)) {
        let summary = database.file_summary(file);
        for (entry, &declaration) in summary.entries.iter().zip(&summary.declarations) {
            if entry.kind == DeclarationKind::Function && has_tag(database, declaration, tag) {
                tests.push(test_function(database, declaration));
            }
        }
    }
    tests.sort_by(|left, right| left.name.cmp(&right.name));
    tests
}

fn has_tag(db: Db<'_>, declaration: Declaration, wanted: Type) -> bool {
    declaration_tags(db, declaration)
        .any(|tag| queries::declaration_signature(db, tag).constant().is_some_and(|written| written == wanted))
}

fn test_function(db: Db<'_>, declaration: Declaration) -> TestFunction {
    let signature = queries::declaration_signature(db, declaration);
    let mut name = function_symbol(db, declaration);
    if let Some(function) = signature.function() {
        let returned_bytes = " -> ".len() + type_symbol(db, function.result).len();
        name.truncate(name.len() - returned_bytes);
    }
    TestFunction { declaration, name, hash: unnamed_hash(db, declaration), result: test_result(db, &signature) }
}

fn test_result(db: Db<'_>, signature: &Signature) -> TestResult {
    let Some(function) = signature.function() else { return TestResult::Wrong };
    if function.implementation != Implementation::Body {
        return TestResult::Wrong;
    }
    if !function.parameters.is_empty() || !signature.parameters.is_empty() {
        return TestResult::TakesArguments;
    }
    if is_nothing(db, function.result) {
        return TestResult::Nothing;
    }
    let Some((returned, arguments)) = function.result.as_declared(db) else { return TestResult::Wrong };
    let arguments = arguments.to_vec(db);
    let succeeds_with_nothing = arguments.first().is_some_and(|&value| is_nothing(db, value));
    if queries::language_item(db, "result") != Some(returned) || !succeeds_with_nothing {
        return TestResult::Wrong;
    }
    let asked = queries::language_item(db, "fallible").and_then(|item| {
        let written = declaration_name(db, item);
        let name = written.rsplit_once('.').map_or(written, |(_, name)| name);
        super::attached_anywhere(db, returned, name)
    });
    asked.map_or(TestResult::Wrong, |asked| TestResult::MayFail(Instance::new(db, asked, arguments)))
}

fn is_nothing(db: Db<'_>, written: Type) -> bool {
    written.as_named(db).is_some_and(|declaration| queries::language_item(db, "void") == Some(declaration))
}

/// The xxh3-64 of a declaration's significant tokens without its name.
fn unnamed_hash(db: Db<'_>, declaration: Declaration) -> u64 {
    let syntax = queries::declaration_syntax(db, declaration).expect("a function that checked has its syntax");
    let name = declaration_name_span(db, declaration).expect("a function that checked has its name");
    let tokens = &syntax.tree.tokens;
    let mut significant: Vec<u8> = Vec::with_capacity(syntax.source.len());
    for token in (0..tokens.count()).map(TokenIndex) {
        let range = tokens.range(token);
        let is_of_name = name.start <= range.start && range.end <= name.end;
        if is_of_name || tokens.kind(token).is_trivia() {
            continue;
        }
        significant.extend_from_slice(tokens.text(token, &syntax.source));
        significant.push(0);
    }
    xxhash_rust::xxh3::xxh3_64(&significant)
}

/// Why a tagged declaration is no test, `None` for one that is or whose signature is in error.
pub(super) fn test_misuse(db: Db<'_>, declaration: Declaration) -> Option<String> {
    let signature = queries::declaration_signature(db, declaration);
    let Some(function) = signature.function().filter(|function| function.implementation == Implementation::Body) else {
        return Some("a `#test` stands on a function with a body".to_owned());
    };
    if function.result.is_error() || test_result(db, &signature) != TestResult::Wrong {
        return None;
    }
    let returned = super::type_name(db, function.result);
    Some(format!("a `#test` returns nothing or `Result(void, E)`, and this one returns `{returned}`"))
}
