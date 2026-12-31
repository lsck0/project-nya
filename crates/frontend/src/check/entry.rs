//! The function a program starts with: its root file's `main`, of a type of R-242.
//!
//! 1. `entry_error` refuses a `main` of any other type, in every file that a program may start with.
//! 2. `entry_find` says of a root file what `nya build` and `nya run` start, or gives the one error that nothing does.

use super::signatures::names_function_type;
use super::{
    Db, FunctionSignature, Implementation, Signature, Type, declaration_name, declaration_name_span, layout, type_name,
};
use crate::database::{self as queries, Declaration, SourceFile};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::project::BUILD_FILE;

/// The name a program's root file gives the function it starts with, R-008, until the `root` item lands at P5.
pub const ENTRY_NAME: &str = "main";
/// The phase that starts a `main` whose return is its exit code, R-242.
const RESULT_PHASE: &str = "P6";

/// The type of `std/process` that a `main` gives its exit code in.
const EXIT_NAME: &str = "Exit";
const PROCESS_FILE: &str = "process.nl";

/// What `nya build` and `nya run` start: a `main`, now or from a later phase on, or the error that nothing does, in the
/// copy of the declaration that was meant to, `None` where none was.
pub enum Entry {
    Starts(Declaration),
    WaitsFor(&'static str, Declaration),
    Missing(Diagnostic, Option<Declaration>),
}

/// Whether a function's type is one that a program starts with.
enum EntryType {
    Starts,
    WaitsFor(&'static str),
    Wrong,
}

fn entry_type(db: Db<'_>, signature: &Signature, function: &FunctionSignature) -> EntryType {
    if !function.parameters.is_empty() || !signature.parameters.is_empty() {
        return EntryType::Wrong;
    }
    let is_item = |written: Type, name| {
        written.as_named(db).is_some_and(|declaration| queries::language_item(db, name) == Some(declaration))
    };
    if is_item(function.result, "void") {
        return EntryType::Starts;
    }
    if is_item(function.result, "noreturn") {
        return EntryType::WaitsFor(RESULT_PHASE);
    }
    let Some((declaration, arguments)) = function.result.as_declared(db) else { return EntryType::Wrong };
    if queries::language_item(db, "result") != Some(declaration) {
        return EntryType::Wrong;
    }
    let is_ended = arguments.types(db).next().is_some_and(|value| is_item(value, "void") || is_exit_code(db, value));
    if is_ended { EntryType::WaitsFor(RESULT_PHASE) } else { EntryType::Wrong }
}

/// Whether a type is `Exit` of `std/process`.
fn is_exit_code(db: Db<'_>, written: Type) -> bool {
    let Some(declaration) = written.as_named(db) else { return false };
    declaration_name(db, declaration) == EXIT_NAME
        && *declaration.file(db).path(db) == layout(db).library.std().join(PROCESS_FILE)
}

/// A declaration's name in its own copy.
fn name_span(db: Db<'_>, declaration: Declaration) -> Option<Span> {
    declaration_name_span(db, declaration).map(|span| Span { file: FileId(0), ..span })
}

/// N0021, R-242: a `main` that no program starts with, at its name. A file of the toolchain starts none, and the `main`
/// of a `build.nl` has a type of its own, R-008.
pub(crate) fn entry_error(db: Db<'_>, declaration: Declaration, signature: &Signature) -> Option<Diagnostic> {
    if declaration_name(db, declaration) != ENTRY_NAME || declaration.owner(db).is_some() {
        return None;
    }
    let function = signature.function().filter(|function| function.implementation == Implementation::Body)?;
    let path = declaration.file(db).path(db);
    let is_exempt = path.ends_with(BUILD_FILE) || path.starts_with(&layout(db).library.root);
    if is_exempt || signature.shader.is_some() || !signature.diagnostics.is_empty() {
        return None;
    }
    let written = Type::function(db, &function.parameters, function.result);
    // A type of a file that did not read is told there.
    if written.holds_error(db) || !matches!(entry_type(db, signature, function), EntryType::Wrong) {
        return None;
    }
    let written = type_name(db, written);
    let message = match signature.parameters.is_empty() {
        true => format!("`main` takes no parameters and returns nothing, and this one is `{written}`"),
        false => "`main` takes no parameters, and this one takes some at compile time".to_owned(),
    };
    let error = Diagnostic::error(Code::EntryMissing, message)
        .with_primary(name_span(db, declaration)?, "no program starts with this");
    let takes_none = function.parameters.is_empty() && signature.parameters.is_empty();
    Some(if takes_none {
        error.with_help("a `main` that ends with a status of its own returns `Result(process.Exit, E)`")
    } else {
        error.with_help("a program reads its command line from `context.environment.arguments`")
    })
}

/// What starts the program of `root`, a file without an error.
pub(crate) fn entry_find(db: Db<'_>, root: SourceFile) -> Entry {
    let declarations = &queries::file_summary(db, root).declarations;
    let is_of_file = |declaration: &&Declaration| declaration.owner(db).is_none();
    let named = declarations.iter().filter(is_of_file).find(|&&found| declaration_name(db, found) == ENTRY_NAME);
    if let Some(&main) = named {
        return main_judge(db, main);
    }
    let is_near = |found: &&Declaration| declaration_name(db, **found).eq_ignore_ascii_case(ENTRY_NAME);
    let near = declarations.iter().filter(is_of_file).find(is_near).copied();
    let missing = format!("`{}` declares no `main := fn()` to run", root.path(db).display());
    let error = Diagnostic::error(Code::EntryMissing, missing);
    let Some((near, span)) = near.and_then(|near| Some((near, name_span(db, near)?))) else {
        return Entry::Missing(error.with_help("declare `const main := fn() { ... };` in this file"), None);
    };
    let error =
        error.with_primary(span, "a program starts with the name `main` alone").with_help("rename it to `main`");
    Entry::Missing(error, Some(near))
}

/// What a declaration named `main` starts.
fn main_judge(db: Db<'_>, main: Declaration) -> Entry {
    let signature = queries::declaration_signature(db, main);
    let function = signature.function().filter(|function| function.implementation == Implementation::Body);
    let entry_type = function.map(|function| entry_type(db, &signature, function));
    match entry_type {
        Some(EntryType::Starts) => return Entry::Starts(main),
        Some(EntryType::WaitsFor(phase)) => return Entry::WaitsFor(phase, main),
        Some(EntryType::Wrong) | None => {}
    }
    let path = main.file(db).path(db).display();
    let [message, label] = if names_function_type(db, main) {
        [format!("`main` of `{path}` has no body to run"), "a function type, without a body".to_owned()]
    } else {
        [format!("`main` of `{path}` is no function to run"), "a program starts with a function".to_owned()]
    };
    let error = Diagnostic::error(Code::EntryMissing, message).with_help("write `const main := fn() { ... };`");
    let Some(span) = name_span(db, main) else { return Entry::Missing(error, None) };
    Entry::Missing(error.with_primary(span, label), Some(main))
}
