//! The frontend's live invariants, COMPILER_SPEC, Live invariants, read by `harness::invariant::Invariants` at the
//! quiet points of a load, a check and an edit.

use harness::invariant::{Broken, Law, LawCheck, Sample};

use crate::database::{self, Database, Instance, SourceFile};
use crate::diagnostic::Diagnostic;
use crate::syntax::NodeIndex;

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

    fn shown(&self, file: SourceFile) -> String {
        self.database.path(file).display().to_string()
    }
}

/// What one label breaks of `Diagnostic`'s spans over `length` bytes, `None` for one that stands inside them.
pub fn label_outside(diagnostic: &Diagnostic, index: usize, length: Option<usize>) -> Option<String> {
    let span = diagnostic.labels[index].span;
    let is_inside = length.is_some_and(|length| span.start <= span.end && span.end as usize <= length);
    (!is_inside).then(|| {
        let length = length.map_or_else(|| "no file".to_owned(), |length| format!("{length} bytes"));
        format!("label {index} of {} at {}..{} of {length}", diagnostic.code, span.start, span.end)
    })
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
        let starts = &parsed.tree().tokens.starts;
        let length = state.database.text(file).bytes().len();
        if starts.first() != Some(&0) || starts.last().map(|&end| end as usize) != Some(length) {
            broken.item(|| {
                format!("{}: tokens from {:?} to {:?} of {length}", state.shown(file), starts.first(), starts.last())
            });
        }
        for token in sample.indices(starts.len().saturating_sub(1)) {
            if starts[token] > starts[token + 1] {
                broken.item(|| format!("{}: token {token} ends before it starts", state.shown(file)));
            }
        }
    }
}

fn nodes_inside(state: &FrontendState<'_>, sample: &Sample, broken: &mut Broken) {
    for file in state.files_whole() {
        let parsed = database::file_parse(state.database, file);
        let tree = parsed.tree();
        let tokens = tree.tokens.count();
        for index in sample.indices(tree.kinds.len()) {
            let node = NodeIndex(u32::try_from(index).expect("a tree counts its nodes in 32 bits"));
            let (main, last) = (tree.main_token(node).0, tree.last_token(node).0);
            if main >= tokens || last >= tokens {
                broken.item(|| format!("{}: node {index} at tokens {main} and {last} of {tokens}", state.shown(file)));
            }
        }
    }
}

fn names_below(state: &FrontendState<'_>, sample: &Sample, broken: &mut Broken) {
    let count = database::name_interner(state.database).name_count();
    for file in state.files_whole() {
        let summary = database::file_summary(state.database, file);
        for index in sample.indices(summary.declarations.len()) {
            let name = summary.declarations[index].name(state.database).0;
            if u64::from(name) >= count {
                broken.item(|| format!("{}: declaration {index} has the name {name} of {count}", state.shown(file)));
            }
        }
    }
}

fn types_below(state: &FrontendState<'_>, sample: &Sample, broken: &mut Broken) {
    let count = database::type_pool(state.database).type_count();
    for index in sample.indices(state.instances.len()) {
        let (file, instance) = state.instances[index];
        let body = database::body_check(state.database, instance);
        for held in body.types.iter().chain(&body.converted).chain(&body.place_types).chain(&body.pattern_types) {
            if u64::from(held.index()) >= count {
                broken.item(|| {
                    let type_index = held.index();
                    format!("{}: body {index} has the type {type_index} of {count}", state.shown(file))
                });
            }
        }
    }
}

fn diagnostics_inside(state: &FrontendState<'_>, _: &Sample, broken: &mut Broken) {
    for file in state.files_whole() {
        let length = state.database.text(file).bytes().len();
        for diagnostic in &*database::file_diagnostics(state.database, file) {
            for index in 0..diagnostic.labels.len() {
                if let Some(outside) = label_outside(diagnostic, index, Some(length)) {
                    broken.item(|| format!("{}: {outside}", state.shown(file)));
                }
            }
        }
    }
}

fn file_has_a_tree(state: &FrontendState<'_>) -> bool {
    state.files_whole().next().is_some()
}

fn file_has_an_outline(state: &FrontendState<'_>) -> bool {
    state.files.iter().any(|&file| state.database.is_outlined(file))
}
