//! The query table, COMPILER_SPEC, LSP and the tool surface: each query of R-340 declared once, with its arguments,
//! the queries of the database it reads, the fields of its answer and the function that answers, `frontend::query`'s,
//! which the language server calls too. `nya query` is generated from it here.
//!
//! A query of a place reads the program `nya check` reads for its file. One of the whole program, which names no file,
//! reads every source file of the project the current directory is in, R-442, in one database, and outside a project
//! those below the current directory.

use std::io;
use std::path::{Path, PathBuf};

use backend::{codegen_llvm, lower};
use frontend::database::{Database, SourceFile};
use frontend::diagnostic::{Diagnostic, Event, LineIndex};
use frontend::loader::{self, Layout, Loaded};
use frontend::project::{Projects, SourcesUnread};
use frontend::query::{self, Answer};
use harness::jobs::Executor;
use harness::log::Level;
use harness::sim::Platform;
use serde_json::Map;

use crate::commands::Invocation;
use crate::{
    EXIT_ENVIRONMENT, EXIT_SUCCESS, EXIT_USAGE, Output, Target, libraries_shipped, library, library_directory,
    program_report,
};

/// How a query is asked and answered; `Err` names what an argument that means nothing named.
#[derive(Clone, Copy)]
pub enum Ask {
    /// Of a place, `-at file:line:column`.
    Place(fn(&Database, SourceFile, u32) -> Answer),
    /// Of the whole program, with one argument.
    Program(fn(&Database, &str) -> Result<Answer, String>),
    /// Not before its phase.
    Later(&'static str),
}

/// One row of the table.
pub struct Query {
    pub name: &'static str,
    /// Its arguments as a usage message writes them.
    pub arguments: &'static str,
    /// The database's queries its answer reads.
    pub reads: &'static [&'static str],
    /// The fields of its answer, none before its phase.
    pub answer: &'static [&'static str],
    pub ask: Ask,
}

const AT: &str = "-at <file:line:column>";

/// A row a later phase answers, whose reads and answer land with it.
const fn later(name: &'static str, arguments: &'static str, phase: &'static str) -> Query {
    Query { name, arguments, reads: &[], answer: &[], ask: Ask::Later(phase) }
}

/// The queries of R-340 in its order, then R-378's `compiler-stats`.
pub const QUERIES: &[Query] = &[
    Query {
        name: "type",
        arguments: AT,
        reads: &["file_summary", "declaration_names", "declaration_signature"],
        answer: &["type", "span", "overload"],
        ask: Ask::Place(query::type_answer),
    },
    Query {
        name: "definition",
        arguments: AT,
        reads: &["file_summary", "declaration_names", "signature_syntax", "declaration_signature"],
        answer: &["symbol", "name", "span"],
        ask: Ask::Place(query::definition_answer),
    },
    Query {
        name: "references",
        arguments: "<symbol>",
        reads: &["file_summary", "declaration_syntax", "declaration_names", "declaration_signature"],
        answer: &["symbol", "declarations", "uses"],
        ask: Ask::Program(references_ask),
    },
    later("callers", "<symbol>", "P5"),
    later("callees", "<symbol>", "P5"),
    later("tests", "<symbol>", "P7"),
    Query {
        name: "symbols",
        arguments: "<pattern>",
        reads: &["file_summary", "signature_syntax", "declaration_signature"],
        answer: &["pattern", "symbols"],
        ask: Ask::Program(|database, pattern| Ok(query::symbols_answer(database, pattern))),
    },
    later("layout", "<type>", "P5"),
    later("effects", "<symbol or module>", "P5"),
    later("context", "[symbol]", "P5"),
    later("tagged", "<Tag>", "P5"),
    later("expand", AT, "P5"),
    later("instances", "[symbol]", "P5"),
    later("holes", "[path]", "P7"),
    later("compiler-stats", "", "P2"),
];

fn references_ask(database: &Database, symbol: &str) -> Result<Answer, String> {
    let targets = query::symbol_find(database, symbol);
    if targets.is_empty() {
        return Err(format!(
            "nothing in the program has the symbol `{symbol}`; `nya query symbols` finds one by its name"
        ));
    }
    Ok(query::references_answer(database, symbol, &targets))
}

/// The file `-at` names, which the run's crash context and program are found by.
pub(crate) fn file_asked(invocation: &Invocation) -> Option<&Path> {
    invocation.text("at").and_then(query::location_parse).map(|(path, _, _)| path)
}

/// `nya query <kind>`, R-340: one `query` event with the answer, `null` where nothing at a place has one. A file that
/// did not read or parse is reported and fails the run, exit 1, its declarations missing from a whole program's answer,
/// and so is an import that names no file, the uses behind it missing, or in a whole program two files, which then has
/// no answer, since it could take one for the other.
pub(crate) fn query(
    invocation: &Invocation,
    target: &Target,
    platform: &Platform,
    executor: &dyn Executor,
    output: &Output<'_>,
) -> u8 {
    let _span = harness::probe!("query");
    let usage = |message: String| {
        output.error(&format!("nya query: {message}"));
        EXIT_USAGE
    };
    let kind = invocation.positionals.first().map_or("", String::as_str);
    let arguments = invocation.positionals.get(1..).unwrap_or_default();
    let Some(row) = QUERIES.iter().find(|row| row.name == kind) else {
        let names: Vec<&str> = QUERIES.iter().map(|row| row.name).collect();
        return usage(format!("`{kind}` is no query; the queries are {}", names.join(", ")));
    };
    let at = invocation.text("at");
    // Imports of a path that names two files, asked of a whole program only.
    let mut ambiguous = Vec::new();
    let (loaded, answer) = match (row.ask, at, arguments) {
        (Ask::Later(phase), _, _) => harness::not_supported(phase),
        (Ask::Place(ask), Some(at), []) => {
            let Some((path, line, column)) = query::location_parse(at) else {
                return usage(format!("`{at}` is no `file.nl:line:column`"));
            };
            let Target::File { project, root, .. } = target else {
                return usage(format!("`{}` is no file", path.display()));
            };
            let loaded = program_load(platform, executor, project.clone(), std::slice::from_ref(root));
            let database = &loaded.database;
            let file = database.file(root).expect("the root file is loaded");
            if query::unanswered(database, file).is_empty() {
                let Some(offset) = query::offset_of(&LineIndex::new(database.text(file).bytes()), line, column) else {
                    return usage(format!("`{}` has no line {line} with a column {column}", path.display()));
                };
                let answer = ask(database, file, offset);
                if answer.value.is_null() {
                    output.error(&format!("nya query: no {kind} at {at}"));
                }
                (loaded, Some(answer))
            } else {
                (loaded, None)
            }
        }
        (Ask::Program(ask), None, [argument]) => {
            let asked = match sources_find(platform, output) {
                Ok(asked) => asked,
                Err(exit_code) => return exit_code,
            };
            let loaded = program_load(platform, executor, asked.directory, &asked.sources);
            // In a project every import resolves from its root, whatever command reads it.
            if !asked.is_project {
                ambiguous = loaded.imports_ambiguous(platform.files.as_ref());
            }
            let answer = ambiguous.is_empty().then(|| ask(&loaded.database, argument));
            match answer.transpose() {
                Ok(answer) => (loaded, answer),
                // The missing symbol may stand in a broken file or behind an import, whose diagnostics then say so.
                Err(message) => {
                    let exit_code = files_report(&loaded, &ambiguous, output);
                    if exit_code == EXIT_SUCCESS {
                        return usage(message);
                    }
                    output.counts.database_set("cold");
                    return exit_code;
                }
            }
        }
        _ => return usage(format!("usage: nya query {kind} {}", row.arguments)),
    };
    output.counts.name(&["errors", "answers"]);
    output.counts.database_set("cold");
    let exit_code = files_report(&loaded, &ambiguous, output);
    let mut answers = 0;
    if let Some(answer) = answer {
        answers = answer.lines.len() as u64;
        output.event(&query_event(kind, answer));
    }
    output.counts.add("answers", answers);
    harness::log!(Level::Debug, "query.answered", answers, output.counts.of("errors"));
    exit_code
}

/// The program of `roots`, on a database of its own: no server publishes one before R-351's sockets.
fn program_load(platform: &Platform, executor: &dyn Executor, project: PathBuf, roots: &[PathBuf]) -> Loaded {
    let layout = Layout { library: library(platform), project };
    let mut loaded = loader::load_roots(platform, executor, layout, roots, lower::spirv_compile);
    loaded.database.libraries_install(libraries_shipped(platform, codegen_llvm::Target::host()));
    loaded
}

/// The files a query of the whole program reads, and the directory their imports resolve from.
struct ProgramAsked {
    directory: PathBuf,
    is_project: bool,
    sources: Vec<PathBuf>,
}

/// The project of the current directory, R-442, and outside any the source files below that directory; an exit code
/// after its message when it does not list.
fn sources_find(platform: &Platform, output: &Output<'_>) -> Result<ProgramAsked, u8> {
    let unread = |path: &Path, error: io::Error| {
        output.error(&format!("nya query: `{}` cannot be read: {error}", path.display()));
        EXIT_ENVIRONMENT
    };
    let current = platform.environment.current_directory().and_then(|current| platform.files.canonicalize(&current));
    let current = current.map_err(|error| unread(Path::new("."), error))?;
    let library = library_directory(platform);
    let projects = Projects::new(platform.files.as_ref(), &library);
    let project = projects.project_above(&current);
    let is_project = project.is_some();
    let found = match &project {
        Some(directory) => projects.sources(directory, &current),
        None => projects.sources_below(&current),
    };
    let sources = found.map_err(|reason| match reason {
        SourcesUnread::Unlisted(path, error) => unread(&path, error),
        SourcesUnread::Later(_, phase) => harness::not_supported(phase),
    })?;
    let directory = project.unwrap_or(current);
    if sources.is_empty() {
        output.error(&format!("nya query: no source file stands under `{}`", directory.display()));
        return Err(EXIT_USAGE);
    }
    Ok(ProgramAsked { directory, is_project, sources })
}

/// Reports each file that did not read or parse, each import in error and each of `ambiguous`, in path order, and
/// returns the exit code they give.
fn files_report(loaded: &Loaded, ambiguous: &[(SourceFile, Diagnostic)], output: &Output<'_>) -> u8 {
    let read = |file| {
        let mut diagnostics = query::unanswered(&loaded.database, file).to_vec();
        diagnostics.extend(loaded.imports_unresolved(file));
        let of_file = ambiguous.iter().filter(|(importer, _)| *importer == file);
        diagnostics.extend(of_file.map(|(_, diagnostic)| diagnostic.clone()));
        diagnostics.extend(query::import_errors(&loaded.database, file));
        diagnostics
    };
    program_report(loaded, read, output)
}

/// The `query` event of R-336: its `kind` and its `answer`, one located line for each place under `short` and `human`.
fn query_event(kind: &str, answer: Answer) -> Event {
    let mut fields = Map::new();
    fields.insert("kind".to_owned(), kind.into());
    fields.insert("answer".to_owned(), answer.value);
    Event::new("query", fields, &answer.lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_query_is_declared_once_with_its_answer_or_its_phase() {
        for (index, row) in QUERIES.iter().enumerate() {
            assert!(
                QUERIES[..index].iter().all(|earlier| earlier.name != row.name),
                "`{}` is declared twice",
                row.name
            );
            let later = matches!(row.ask, Ask::Later(_));
            assert_eq!(row.answer.is_empty(), later, "`{}` states its answer once it has one", row.name);
            assert_eq!(row.reads.is_empty(), later, "`{}` states what it reads once it reads", row.name);
        }
    }
}
