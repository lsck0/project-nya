//! The diagnostics of evaluations that gave no value. In: what failed, free of positions. Out: a diagnostic and the
//! file it is in.
//!
//! `failure_diagnostic` reports one failed evaluation, R-143: `failure_report` says what went wrong, `call_place` finds
//! where each call of its stack stands. `cycle_diagnostic` reports constants that need themselves, R-198, from the
//! reads around their cycle.

use super::{Budget, CallSite, Cause, Failure, Limits, Need};
use crate::database::{Database, Declaration, Instance, SourceFile, declaration_name, file_id, name_text};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::lang::TrapKind;

/// A diagnostic and the file it is in.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FileDiagnostic {
    pub file: SourceFile,
    pub diagnostic: Diagnostic,
}

impl FileDiagnostic {
    /// The diagnostic as one of `reporter`'s, whose own id is `FileId(0)`.
    pub fn reported_by(self, reporter: SourceFile) -> Diagnostic {
        let Self { file, mut diagnostic } = self;
        if file == reporter {
            return diagnostic;
        }
        diagnostic.spans_map(|span| match span.file {
            FileId(0) => Span { file: file_id(file), ..span },
            named if named == file_id(reporter) => Span { file: FileId(0), ..span },
            _ => span,
        });
        diagnostic
    }
}

/// Where a call site lies.
struct Place {
    file: SourceFile,
    span: Span,
}

/// Which of a failure's call sites its error points at.
enum Primary {
    /// The innermost in the program's own files, where an operation of the program went wrong.
    InnermostOwn,
    /// The evaluation's own, where the evaluation as a whole did.
    Evaluation,
}

/// What an error says and where.
struct Report {
    primary: Primary,
    message: String,
    label: String,
}

/// The diagnostic of a failed evaluation under the caller's code: a trap at the innermost operation of the program's
/// own files, a budget or a function that cannot run at the evaluation's own call, R-143, every other call site of that
/// file a label and of another a note. `None` for a call of a function in error or a read of a constant without a
/// value, which their own diagnostics report, R-380, and for a constant that needs itself, `cycle_diagnostic`'s.
pub fn failure_diagnostic(
    database: &Database,
    evaluated: Instance,
    failure: &Failure,
    code: Code,
) -> Option<FileDiagnostic> {
    let report = failure_report(database, evaluated, failure)?;
    let calls = &failure.calls;
    let primary = match report.primary {
        Primary::InnermostOwn => program_call_innermost(database, calls),
        Primary::Evaluation => calls.len().checked_sub(1),
    };
    // An evaluation that ended before any frame ran is placed at its declaration.
    let primary_call = primary.map_or(CallSite { instance: evaluated, site: 0, count: 1 }, |index| calls[index]);
    let Place { file, span } = call_place(database, &primary_call);
    let mut diagnostic = Diagnostic::error(code, report.message).with_primary(span, report.label);
    for (index, call) in calls.iter().enumerate() {
        if Some(index) == primary {
            continue;
        }
        let action = if index == 0 { "stops here" } else { "calls here" };
        let times = if call.count > 1 { format!(" {} times", call.count) } else { String::new() };
        let label = format!("`{}` {action}{times}", instance_name(database, call.instance));
        let place = call_place(database, call);
        diagnostic = if place.file == file {
            diagnostic.with_secondary(place.span, label)
        } else {
            diagnostic.with_note(format!("{label}, in {}", database.path(place.file).display()))
        };
    }
    Some(FileDiagnostic { file, diagnostic })
}

fn failure_report(database: &Database, evaluated: Instance, failure: &Failure) -> Option<Report> {
    let callers = callers_text(database, evaluated, &failure.calls);
    let report = match failure.cause {
        Cause::Trap(kind) => {
            if let Some(operator) = failed_operator(database, kind, &failure.calls) {
                return Some(Report {
                    primary: Primary::InnermostOwn,
                    message: format!("`{operator}` met a failure in {callers}"),
                    label: "no function returns this failure, so the build fails".to_owned(),
                });
            }
            let kind = kind.name();
            let lane = failure.lane.map_or(String::new(), |lane| format!(" at lane {lane}"));
            Report {
                primary: Primary::InnermostOwn,
                message: format!("compile time code traps with `{kind}`{lane} in {callers}"),
                label: format!("traps with `{kind}`{lane}"),
            }
        }
        Cause::Exceeded(budget) => {
            let limit = match budget {
                Budget::Steps => format!("{} steps", Limits::BUILD.steps),
                Budget::Bytes => format!("{} bytes", Limits::BUILD.bytes),
            };
            Report {
                primary: Primary::Evaluation,
                message: format!("compile time code passes the {limit} one evaluation may take, in {callers}"),
                label: "never ends within them".to_owned(),
            }
        }
        Cause::Unreachable(function) => {
            let function = instance_name(database, function);
            Report {
                primary: Primary::Evaluation,
                message: format!("`{function}` cannot run at compile time, called by {callers}"),
                label: format!("reaches `{function}`"),
            }
        }
        Cause::Dangling(None) => Report {
            primary: Primary::Evaluation,
            message: format!("the value of {callers} points into storage that ended"),
            label: "gives a pointer to storage that ended".to_owned(),
        },
        Cause::Dangling(Some(path)) => {
            let part = format!("{}{}", instance_name(database, evaluated), name_text(database, path));
            Report {
                primary: Primary::Evaluation,
                message: format!("`{part}` points into storage that ended or to none, which no constant keeps"),
                label: "its value points to nothing".to_owned(),
            }
        }
        Cause::Writable(path) => {
            let part = format!("{}{}", instance_name(database, evaluated), name_text(database, path));
            Report {
                primary: Primary::Evaluation,
                message: format!("`{part}` is a `*mut`, through which nothing may write a constant"),
                label: "its value holds a `*mut`".to_owned(),
            }
        }
        Cause::Broken(_) | Cause::Awaits(_) | Cause::NeedsItself | Cause::Unevaluated(_) => return None,
    };
    Some(report)
}

/// The `!` or `?` of a constant's value that met a failure, R-036: the one trap of its kind that stands at such a token,
/// `BodyChecker::build_failing_arm`.
fn failed_operator(database: &Database, kind: TrapKind, calls: &[CallSite]) -> Option<String> {
    if kind != TrapKind::Assert {
        return None;
    }
    let innermost = calls.first()?;
    let token = token_text(database, innermost.instance.declaration(database), innermost.site)?;
    matches!(token.as_str(), "!" | "?").then_some(token)
}

/// The names of the call stack, innermost first and each once, or the evaluated declaration's where no frame ran.
fn callers_text(database: &Database, evaluated: Instance, calls: &[CallSite]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for call in calls {
        let name = instance_name(database, call.instance);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    if names.is_empty() {
        names.push(instance_name(database, evaluated));
    }
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    quoted.join(", called by ")
}

/// The error of constants that need themselves, R-198, from the reads around their cycle: its primary span is the first
/// constant's read of the next one, wherever a function the evaluation called makes it, and each other constant's read
/// is a secondary one.
pub fn cycle_diagnostic(database: &Database, needs: &[Need]) -> Option<FileDiagnostic> {
    let need_texts: Vec<String> = needs.iter().map(|need| need_text(database, need)).collect();
    let first = constant_text(database, needs.first()?.constant);
    let message = format!("{first} needs itself to be computed: {}", need_texts.join(", "));
    let mut diagnostic = Diagnostic::error(Code::NeedsItself, message);
    let mut primary_file = None;
    for (need, need_text) in needs.iter().zip(&need_texts) {
        let read = need.calls[program_call_innermost(database, &need.calls).expect("a read stands in a call")];
        let label = if need.calls.len() == 1 {
            format!("{need_text} here")
        } else {
            format!("{need_text} here, in `{}`", instance_name(database, read.instance))
        };
        let Place { file, span } = call_place(database, &read);
        diagnostic = match primary_file {
            None => diagnostic.with_primary(span, label),
            Some(primary_file) if primary_file == file => diagnostic.with_secondary(span, label),
            Some(_) => diagnostic.with_secondary(Span { file: file_id(file), ..span }, label),
        };
        primary_file.get_or_insert(file);
    }
    primary_file.map(|file| FileDiagnostic { file, diagnostic })
}

fn need_text(database: &Database, need: &Need) -> String {
    let constant = constant_text(database, need.constant);
    let needed = constant_text(database, need.needed);
    format!("{constant} needs {needed}")
}

/// A constant's name, and that of the function it stands in, which tells it from one of another function.
fn constant_text(database: &Database, constant: Instance) -> String {
    let declaration = constant.declaration(database);
    let name = declaration_name(database, declaration);
    match declaration.owner(database) {
        Some(owner) => format!("`{name}` in `{}`", declaration_name(database, owner)),
        None => format!("`{name}`"),
    }
}

fn instance_name(database: &Database, instance: Instance) -> &str {
    declaration_name(database, instance.declaration(database))
}

/// The innermost call of the program's own files, or the outermost where there is none.
fn program_call_innermost(database: &Database, calls: &[CallSite]) -> Option<usize> {
    let is_own = |call: &CallSite| {
        let file = call.instance.declaration(database).file(database);
        !crate::check::file_is_std(database, file)
    };
    calls.iter().position(is_own).or(calls.len().checked_sub(1))
}

/// The token a call site begins, in its file.
fn call_place(database: &Database, call: &CallSite) -> Place {
    let declaration = call.instance.declaration(database);
    let start = database.declaration_start(declaration).unwrap_or(0) + call.site;
    let length = token_text(database, declaration, call.site).map_or(0, |token| token.len() as u32);
    Place { file: declaration.file(database), span: Span::new(FileId(0), start, start + length) }
}

/// The token at a byte of a declaration's copy, without the space behind it.
fn token_text(database: &Database, declaration: Declaration, site: u32) -> Option<String> {
    let syntax = database.declaration_syntax(declaration)?;
    let token_starts = &syntax.tree.tokens.starts;
    let next_token = token_starts.partition_point(|&start| start <= site).max(1);
    let &end = token_starts.get(next_token)?;
    let text = syntax.source.get(site as usize..end as usize)?;
    String::from_utf8(text.trim_ascii_end().to_vec()).ok()
}
