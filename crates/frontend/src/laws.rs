//! The frontend's live invariants, COMPILER_SPEC, Live invariants, read by `harness::invariant::Invariants` at the
//! quiet points of a load, a check and an edit.

use std::fmt::Display;

use harness::invariant::{Broken, Law, LawCheck, Sample};

use crate::database::{self, Database, Instance, SourceFile};
use crate::diagnostic::{Diagnostic, FileId};
use crate::syntax::SyntaxTree;

/// What the laws read between two changes of the database: `files` are those read or edited last, whose trees and
/// summaries are still held, `trees_before` the most trees held when their reads began, and `instances` the bodies
/// checked last.
pub struct FrontendState<'run> {
    pub database: &'run Database,
    pub files: &'run [SourceFile],
    pub trees_before: u64,
    pub instances: &'run [(SourceFile, Instance)],
}

impl<'run> FrontendState<'run> {
    pub const LAWS: &'run [Law<Self>] = &[
        Law { name: "frontend.trees_held_within_the_cap", check: LawCheck::Always(trees_held) },
        Law { name: "frontend.tokens_cover_the_file", check: LawCheck::Always(tokens_cover) },
        Law { name: "frontend.nodes_inside_the_tokens", check: LawCheck::Always(nodes_inside) },
        Law { name: "frontend.names_below_the_pool", check: LawCheck::Always(names_below) },
        Law { name: "frontend.types_below_the_pool", check: LawCheck::Always(types_below) },
        Law { name: "frontend.diagnostics_inside_the_file", check: LawCheck::Always(diagnostics_inside) },
        Law { name: "frontend.file_has_a_tree", check: LawCheck::Sometimes(file_has_a_tree) },
        Law { name: "frontend.file_has_an_outline", check: LawCheck::Sometimes(file_has_an_outline) },
    ];

    /// The files whose tree the program reads whole.
    fn files_whole(&self) -> impl Iterator<Item = SourceFile> {
        self.files.iter().copied().filter(|&file| !self.database.is_outlined(file))
    }

    fn shown(&self, file: SourceFile) -> std::path::Display<'run> {
        self.database.path(file).display()
    }
}

/// One read of a law: the items it takes of what `shown` names, and where it notes the broken ones.
pub struct LawRead<'read> {
    pub shown: &'read dyn Display,
    pub sample: &'read Sample,
    pub broken: &'read mut Broken,
}

/// Names each label of `diagnostics` that breaks `Diagnostic`'s spans: `length_of` gives the bytes of the file it
/// indexes, `None` for one that is not known.
pub fn labels_check<LengthOf>(diagnostics: &[Diagnostic], length_of: LengthOf, read: LawRead<'_>)
where
    LengthOf: Fn(FileId) -> Option<usize>,
{
    let LawRead { shown, sample, broken } = read;
    sample.each(diagnostics, |_, diagnostic| {
        for (index, label) in diagnostic.labels.iter().enumerate() {
            let (span, length) = (label.span, length_of(label.span.file));
            if length.is_some_and(|length| span.start <= span.end && span.end as usize <= length) {
                continue;
            }
            broken.item(|| {
                let length = length.map_or_else(|| "no file".to_owned(), |length| format!("{length} bytes"));
                format!("{shown}: label {index} of {} at {}..{} of {length}", diagnostic.code, span.start, span.end)
            });
        }
    });
}

/// An eviction leaves `Database::trees_cap` at most, and the files read since add one each. A check reads the trees it
/// likes until the next change evicts them, so its point, which names no files, has no bound.
fn trees_held(state: &FrontendState<'_>, _: &Sample, broken: &mut Broken) {
    let (held, before) = (state.database.trees_held().trees, state.trees_before);
    let read = state.files.len() as u64;
    if read > 0 && held > before + read {
        broken.item(|| format!("{held} trees held, {before} kept and {read} read"));
    }
}

fn tokens_cover(state: &FrontendState<'_>, sample: &Sample, broken: &mut Broken) {
    for file in state.files_whole() {
        let parsed = database::file_parse(state.database, file);
        let length = state.database.text(file).bytes().len();
        tokens_check(&parsed.tree().tokens.starts, length, LawRead { shown: &state.shown(file), sample, broken });
    }
}

/// `starts` begins at 0, ends at the file's `length` and never falls.
fn tokens_check(starts: &[u32], length: usize, read: LawRead<'_>) {
    let LawRead { shown, sample, broken } = read;
    if starts.first() != Some(&0) || starts.last().map(|&end| end as usize) != Some(length) {
        broken.item(|| format!("{shown}: tokens from {:?} to {:?} of {length}", starts.first(), starts.last()));
    }
    sample.each(starts, |token, start| {
        if starts.get(token + 1).is_some_and(|end| start > end) {
            broken.item(|| format!("{shown}: token {token} ends before it starts"));
        }
    });
}

fn nodes_inside(state: &FrontendState<'_>, sample: &Sample, broken: &mut Broken) {
    for file in state.files_whole() {
        let parsed = database::file_parse(state.database, file);
        nodes_check(parsed.tree(), LawRead { shown: &state.shown(file), sample, broken });
    }
}

/// Each node's tokens are among the file's.
fn nodes_check(tree: &SyntaxTree, read: LawRead<'_>) {
    let LawRead { shown, sample, broken } = read;
    let tokens = tree.tokens.count();
    sample.each(&tree.main_token, |index, &main| {
        let last = tree.last_token[index];
        if main >= tokens || last >= tokens {
            broken.item(|| format!("{shown}: node {index} at tokens {main} and {last} of {tokens}"));
        }
    });
}

fn names_below(state: &FrontendState<'_>, sample: &Sample, broken: &mut Broken) {
    for file in state.files_whole() {
        let summary = database::file_summary(state.database, file);
        let count = database::name_interner(state.database).name_count();
        let mut read = LawRead { shown: &state.shown(file), sample, broken };
        sample.each(&summary.declarations, |_, declaration| {
            id_check(declaration.name(state.database).0, count, &mut read);
        });
    }
}

/// An id a table holds is below the `count` of the pool it indexes.
fn id_check(id: u32, count: u64, read: &mut LawRead<'_>) {
    if u64::from(id) >= count {
        let shown = read.shown;
        read.broken.item(|| format!("{shown}: the id {id} of {count}"));
    }
}

fn types_below(state: &FrontendState<'_>, sample: &Sample, broken: &mut Broken) {
    sample.each(state.instances, |_, &(file, instance)| {
        let body = database::body_check(state.database, instance);
        // After the body, whose check may add types where none was kept.
        let count = database::type_pool(state.database).type_count();
        let held = body.types.iter().chain(&body.converted).chain(&body.place_types).chain(&body.pattern_types);
        let mut read = LawRead { shown: &state.shown(file), sample, broken };
        for held in held {
            id_check(held.index(), count, &mut read);
        }
    });
}

fn diagnostics_inside(state: &FrontendState<'_>, sample: &Sample, broken: &mut Broken) {
    for file in state.files_whole() {
        let length = state.database.text(file).bytes().len();
        let diagnostics = database::file_diagnostics(state.database, file);
        labels_check(&diagnostics, |_| Some(length), LawRead { shown: &state.shown(file), sample, broken });
    }
}

fn file_has_a_tree(state: &FrontendState<'_>) -> bool {
    state.files_whole().next().is_some()
}

fn file_has_an_outline(state: &FrontendState<'_>) -> bool {
    state.files.iter().any(|&file| state.database.is_outlined(file))
}

#[cfg(test)]
mod tests {
    use crate::diagnostic::{Code, Span};
    use crate::syntax::parse;

    use super::*;

    const TEXT: &[u8] = b"scope main;\n\nconst one := 1;\n";

    fn read_whole(broken: &mut Broken) -> LawRead<'_> {
        LawRead { shown: &"main.nl", sample: &Sample::WHOLE, broken }
    }

    fn diagnostic(start: u32, end: u32) -> Diagnostic {
        Diagnostic::error(Code::EnvironmentFailed, "a message".to_owned())
            .with_primary(Span { file: FileId(0), start, end }, "a label")
    }

    /// One row for each fault a law of the files names: the check over sound arrays, then over the same with that fault
    /// alone.
    #[test]
    fn each_law_of_a_file_names_what_breaks_it() {
        let sound = parse(TEXT, FileId(0), "main");
        let starts = &sound.tokens.starts;
        let tokens = sound.tokens.count();
        let tokens_of = |change: fn(&mut Vec<u32>)| {
            let mut changed = starts.clone();
            change(&mut changed);
            move |broken: &mut Broken| tokens_check(&changed, TEXT.len(), read_whole(broken))
        };
        let nodes_of = |change: fn(&mut SyntaxTree, u32)| {
            let mut changed = parse(TEXT, FileId(0), "main");
            change(&mut changed, tokens);
            move |broken: &mut Broken| nodes_check(&changed, read_whole(broken))
        };
        let ids_of = |ids: [u32; 3]| {
            move |broken: &mut Broken| {
                for id in ids {
                    id_check(id, 3, &mut read_whole(broken));
                }
            }
        };
        let labels_of = |start, end, length: Option<usize>| {
            move |broken: &mut Broken| {
                labels_check(&[diagnostic(start, end)], |_| length, read_whole(broken));
            }
        };
        type Check = Box<dyn Fn(&mut Broken)>;
        let rows: [(&str, Check, u64); 14] = [
            ("the tokens as parsed", Box::new(tokens_of(|_| {})), 0),
            ("a first token past the start", Box::new(tokens_of(|starts| starts[0] = 1)), 1),
            ("a last token before the end", Box::new(tokens_of(|starts| *starts.last_mut().unwrap() -= 1)), 1),
            ("a token that starts past the next", Box::new(tokens_of(|starts| starts.swap(1, 2))), 1),
            ("no token", Box::new(tokens_of(Vec::clear)), 1),
            ("the nodes as parsed", Box::new(nodes_of(|_, _| {})), 0),
            ("a main token past the last", Box::new(nodes_of(|tree, tokens| tree.main_token[1] = tokens)), 1),
            ("a last token past the last", Box::new(nodes_of(|tree, tokens| tree.last_token[1] = tokens)), 1),
            ("ids below the pool's count", Box::new(ids_of([0, 1, 2])), 0),
            ("an id at the pool's count", Box::new(ids_of([0, 3, 2])), 1),
            ("a label to the file's end", Box::new(labels_of(4, 9, Some(9))), 0),
            ("a label past the file's end", Box::new(labels_of(4, 9, Some(8))), 1),
            ("a label that ends before it starts", Box::new(labels_of(5, 4, Some(9))), 1),
            ("a label of no file", Box::new(labels_of(4, 9, None)), 1),
        ];
        for (fault, check, count) in rows {
            let mut broken = Broken::default();
            check(&mut broken);
            assert_eq!(broken.count, count, "{fault}: {broken:?}");
        }
    }
}
