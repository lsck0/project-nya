//! What a checked program answers about itself, R-340: the type of an expression and the overload it chose, the
//! definition of a name, every use of a declaration, and the declarations whose names hold a text. `nya query` and the
//! language server call these functions alike, R-351, over the salsa queries of `database.rs`.
//!
//! `declaration_names` is the one query of this stage: the checker run again over a declaration with a recording at
//! each place it resolves a name, `Seen`, so an answer is what the checker decided and `nya check` keeps none of it.
//! Its spans are positions in the declaration's copy, R-381, which an answer moves to the file.
//!
//! A place in a file that did not read or parse has no answer, the file's own diagnostics saying why.
//!
//! An answer stops short of `nya check`: only the declarations a question reaches are checked, and one of those that
//! the checker does not support yet ends the run as there. It leaves out the errors of a name a scope binds twice,
//! R-210, and of a duplicated function, R-186, so a program refused there still answers, a use meaning the first of the
//! declarations it cannot tell apart; and it leaves out the lowering, with the size of a function's frame. A checker's
//! error is no part of an answer.

use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;

use harness::log::Level;
use serde_json::{Map, Value, json};

use crate::check::{self, SignatureKind, Type};
use crate::database::{
    Database, Declaration, DeclarationKind, FileSummary, SourceFile, alias_target, body_summary, declaration_name,
    is_template, name_text, supported,
};
use crate::diagnostic::{Diagnostic, FileId, LineIndex, SourceView, Span, span_json};
use crate::loader::{Loaded, SOURCE_EXTENSION};

/// What a name, an operator or an import's path means.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Target {
    Declaration(Declaration),
    /// A struct's field by its index.
    Field {
        owner: Declaration,
        index: u32,
    },
    /// A parameter or `let` of a function, by its index in the function's `CheckedBody::locals`.
    Local {
        function: Declaration,
        local: u32,
    },
    /// The scope a file is, R-026, which an import's path names.
    Scope(SourceFile),
}

/// A name's bytes in a declaration's copy and what it means.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Name {
    pub start: u32,
    pub end: u32,
    pub target: Target,
    /// Whether the name stands where its target is declared, else it is a use.
    pub declares: bool,
}

/// An expression's, a type's or a declared name's bytes in a declaration's copy and its type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Typed {
    pub start: u32,
    pub end: u32,
    pub written: Type,
}

const _: () = assert!(size_of::<Target>() == 12);
const _: () = assert!(size_of::<Name>() == 24);
const _: () = assert!(size_of::<Typed>() == 12);

/// Every name a declaration writes and every expression it types, each list by position and an outer span before the
/// spans inside it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DeclarationNames {
    pub names: Vec<Name>,
    pub types: Vec<Typed>,
}

impl DeclarationNames {
    /// The innermost name at `offset` of the copy.
    fn name_at(&self, offset: u32) -> Option<&Name> {
        self.names
            .iter()
            .filter(|name| (name.start..name.end).contains(&offset))
            .min_by_key(|name| name.end - name.start)
    }

    /// The innermost typed span at `offset` of the copy.
    fn typed_at(&self, offset: u32) -> Option<&Typed> {
        self.types
            .iter()
            .filter(|typed| (typed.start..typed.end).contains(&offset))
            .min_by_key(|typed| typed.end - typed.start)
    }

    fn declared(&self, target: Target) -> Option<&Name> {
        self.names.iter().find(|name| name.declares && name.target == target)
    }
}

/// A declaration's recording while the checker runs over it.
struct Recording {
    declaration: Declaration,
    names: DeclarationNames,
}

/// The checker's hooks: what it resolves goes into a recording, or on the checking path nowhere, one branch each.
#[derive(Clone, Copy)]
pub(crate) struct Seen<'seen>(Option<&'seen RefCell<Recording>>);

impl Seen<'_> {
    /// `nya check`'s, which records nothing.
    pub(crate) const NOTHING: Seen<'static> = Seen(None);

    /// Whether anything is recorded, asked before work only a recording needs.
    pub(crate) fn is_recording(self) -> bool {
        self.0.is_some()
    }

    fn push(self, name: impl FnOnce(Declaration) -> Name) {
        if let Some(recording) = self.0 {
            let mut recording = recording.borrow_mut();
            let name = name(recording.declaration);
            recording.names.names.push(name);
        }
    }

    /// A use of `target` at `span`.
    pub(crate) fn uses(self, span: Span, target: Target) {
        self.push(|_| Name { start: span.start, end: span.end, target, declares: false });
    }

    /// The recorded declaration's own name.
    pub(crate) fn declares(self, span: Span) {
        self.push(|own| Name { start: span.start, end: span.end, target: Target::Declaration(own), declares: true });
    }

    /// The declared name of a field of the recorded struct.
    pub(crate) fn field(self, span: Span, index: u32, written: Type) {
        self.push(|owner| Name {
            start: span.start,
            end: span.end,
            target: Target::Field { owner, index },
            declares: true,
        });
        self.typed(|| span, written);
    }

    /// A name of a parameter or `let` of the recorded function, where it is declared or used.
    pub(crate) fn local(self, span: Span, local: u32, written: Type, declares: bool) {
        self.push(|function| Name {
            start: span.start,
            end: span.end,
            target: Target::Local { function, local },
            declares,
        });
        self.typed(|| span, written);
    }

    /// The type of what stands at a span; the error type is the type of nothing.
    pub(crate) fn typed(self, span: impl FnOnce() -> Span, written: Type) {
        if let Some(recording) = self.0
            && !written.is_error()
        {
            let span = span();
            recording.borrow_mut().names.types.push(Typed { start: span.start, end: span.end, written });
        }
    }
}

/// `declaration_names`'s body. The checker reads some nodes more than once, so an entry recorded twice is kept once.
pub(crate) fn names_build(db: check::Db<'_>, declaration: Declaration) -> DeclarationNames {
    // A template has no code of its own: the checker reads no quote, only what a use of it became, R-268.
    if check::file_broken(db, declaration.file(db)) || is_template(db, declaration) {
        return DeclarationNames::default();
    }
    let recording = RefCell::new(Recording { declaration, names: DeclarationNames::default() });
    check::declaration_read(db, declaration, Seen(Some(&recording)));
    let mut names = recording.into_inner().names;
    names.names.sort_by_key(|name| (name.start, std::cmp::Reverse(name.end)));
    // What an alias names comes before the alias itself, both used where the alias is written.
    let is_alias = |name: &Name| {
        matches!(name.target, Target::Declaration(named)
            if check::declaration_kind(db, named) == Some(DeclarationKind::Alias))
    };
    for of_span in names.names.chunk_by_mut(|left, right| (left.start, left.end) == (right.start, right.end)) {
        if of_span.iter().any(|name| name.target != of_span[0].target) {
            of_span.sort_by_key(is_alias);
        }
    }
    names.names.dedup();
    names.types.sort_by_key(|typed| (typed.start, std::cmp::Reverse(typed.end)));
    names.types.dedup();
    harness::counter!("query.names", names.names.len() as u64);
    harness::counter!("query.types", names.types.len() as u64);
    names
}

// ---------------------------------------------------------------------------------------------------------- answers

/// The bytes `start..end` of a file.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Location {
    pub file: SourceFile,
    pub start: u32,
    pub end: u32,
}

const _: () = assert!(size_of::<Location>() == 16);

impl Location {
    fn moved(file: SourceFile, by: u32, start: u32, end: u32) -> Self {
        Self { file, start: start + by, end: end + by }
    }
}

/// What stands at a place: the checked type, where, and the function a call, an operator or a conversion there chose,
/// whose result the type then is; a function's declared name names the function itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TypeAnswer {
    pub written: Type,
    pub location: Location,
    pub overload: Option<Declaration>,
}

/// A declaration of a file or of a function's body in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Placed {
    declaration: Declaration,
    /// Where its copy starts in the file.
    start: u32,
    kind: DeclarationKind,
    /// Whether it is an alias whose path starts from an import, `scope "std".io`.
    imports: bool,
    has_constants: bool,
}

const _: () = assert!(size_of::<Placed>() == 12);

impl Placed {
    /// The declaration at `index` of a summary whose copy starts at `base` of the file.
    fn of(summary: &FileSummary, index: usize, base: u32) -> Self {
        let entry = &summary.entries[index];
        Self {
            declaration: summary.declarations[index],
            start: base + entry.start,
            kind: entry.kind,
            imports: summary.text_of(entry.target).starts_with('"'),
            has_constants: entry.has_constants,
        }
    }
}

/// Every declaration of a file in source order, a function's before those of its body, R-050.
fn declarations(database: &Database, file: SourceFile) -> Vec<Placed> {
    let summary = database.file_summary(file);
    let mut found = Vec::with_capacity(summary.entries.len());
    let mut open: Vec<Placed> = Vec::new();
    for index in 0..summary.entries.len() {
        open.push(Placed::of(&summary, index, 0));
        while let Some(placed) = open.pop() {
            found.push(placed);
            if placed.has_constants {
                let body = body_summary(database, placed.declaration);
                let inner = (0..body.names.entries.len()).rev();
                open.extend(inner.map(|index| Placed::of(&body.names, index, placed.start)));
            }
        }
    }
    found
}

/// The innermost declaration whose bytes hold `offset` of a file, with where its copy starts.
fn declaration_at(database: &Database, file: SourceFile, offset: u32) -> Option<(Declaration, u32)> {
    let mut found = placed_before(database, &database.file_summary(file), 0, offset)?;
    while found.has_constants {
        let body = body_summary(database, found.declaration);
        let Some(inner) = placed_before(database, &body.names, found.start, offset) else { break };
        let length = database.declaration_syntax(inner.declaration)?.source.len() as u32;
        if offset >= inner.start + length {
            break;
        }
        found = inner;
    }
    Some((found.declaration, found.start))
}

/// The last declaration of a summary that starts at or before `offset`; of a scope pattern's, which share one copy, the
/// one with a name there.
fn placed_before(database: &Database, summary: &FileSummary, base: u32, offset: u32) -> Option<Placed> {
    let within = offset.checked_sub(base)?;
    let after = summary.entries.partition_point(|entry| entry.start <= within);
    let last = after.checked_sub(1)?;
    let start = summary.entries[last].start;
    let first = summary.entries.partition_point(|entry| entry.start < start);
    let names_offset = |&index: &usize| {
        let names = database.declaration_names(summary.declarations[index]);
        names.name_at(within - start).is_some()
    };
    let named = if first == last { None } else { (first..after).find(names_offset) };
    Some(Placed::of(summary, named.unwrap_or(last), base))
}

/// What the name at `offset` of a file means, and the name's bytes.
pub fn target_at(database: &Database, file: SourceFile, offset: u32) -> Option<(Target, Location)> {
    let _span = harness::probe!("query.target");
    let (declaration, start) = declaration_at(database, file, offset)?;
    let names = database.declaration_names(declaration);
    let name = names.name_at(offset - start)?;
    Some((name.target, Location::moved(file, start, name.start, name.end)))
}

/// The checked type of what stands at `offset` of a file, R-340: of a name, else of the innermost expression there.
/// `None` for an import, an untyped constant's declaration, a mark, punctuation outside every expression and space.
pub fn type_at(database: &Database, file: SourceFile, offset: u32) -> Option<TypeAnswer> {
    let _span = harness::probe!("query.type");
    let (declaration, start) = declaration_at(database, file, offset)?;
    let names = database.declaration_names(declaration);
    let offset = offset - start;
    if let Some(name) = names.name_at(offset) {
        let location = Location::moved(file, start, name.start, name.end);
        match name.target {
            Target::Scope(_) => return None,
            Target::Declaration(named) => {
                let signature = database.declaration_signature(named);
                if let Some(function) = signature.function() {
                    return Some(TypeAnswer { written: function.result, location, overload: Some(named) });
                }
                match signature.kind {
                    SignatureKind::Import(_) => return None,
                    SignatureKind::Integer { declared: Some(written), .. }
                    | SignatureKind::Float { declared: Some(written), .. }
                        if name.declares =>
                    {
                        return Some(TypeAnswer { written, location, overload: None });
                    }
                    SignatureKind::Struct(_) | SignatureKind::Union(_) if name.declares => {
                        return Some(TypeAnswer { written: Type::named(database, named), location, overload: None });
                    }
                    _ => {}
                }
            }
            Target::Field { .. } | Target::Local { .. } => {}
        }
    }
    let typed = names.typed_at(offset)?;
    let location = Location::moved(file, start, typed.start, typed.end);
    Some(TypeAnswer { written: typed.written, location, overload: None })
}

/// Where a target is declared: its name there, or the start of the file a scope is.
pub fn definition(database: &Database, target: Target) -> Option<Location> {
    let _span = harness::probe!("query.definition");
    let holder = match target {
        Target::Scope(file) => return Some(Location { file, start: 0, end: 0 }),
        // From its syntax alone, so a declaration whose body does not check yet still has a place.
        Target::Declaration(declaration) => {
            let span = check::declaration_name_span(database, declaration)?;
            let start = database.declaration_start(declaration)?;
            return Some(Location::moved(declaration.file(database), start, span.start, span.end));
        }
        Target::Field { owner, .. } => owner,
        Target::Local { function, .. } => function,
    };
    let names = database.declaration_names(holder);
    let name = names.declared(target)?;
    Some(Location::moved(holder.file(database), database.declaration_start(holder)?, name.start, name.end))
}

/// Every use of a target in the program, its declaration left out, by file and position. A declaration that writes
/// neither the target's name nor that of an alias of it is not checked, since no use can stand in it.
pub fn references(database: &Database, target: Target) -> Vec<Location> {
    let _span = harness::probe!("query.references");
    let mut found = Vec::new();
    let mut searched: u64 = 0;
    let mut in_file: Vec<Location> = Vec::new();
    let written = match target {
        Target::Local { function, .. } => {
            declaration_uses(database, function, target, &mut found);
            return found;
        }
        Target::Declaration(declaration) => written_names(database, declaration),
        Target::Field { .. } => vec![target_name(database, target)],
        Target::Scope(_) => Vec::new(),
    };
    for &file in database.files() {
        for placed in declarations(database, file) {
            let may_use = match target {
                Target::Scope(_) => placed.kind == DeclarationKind::Import || placed.imports,
                _ => database
                    .declaration_syntax(placed.declaration)
                    .is_some_and(|syntax| written.iter().any(|name| holds(&syntax.source, name))),
            };
            if may_use {
                searched += 1;
                declaration_uses(database, placed.declaration, target, &mut in_file);
            }
        }
        // A body's declarations stand among the uses of their function, and a scope pattern's share their import.
        in_file.sort_unstable_by_key(|location| (location.start, location.end));
        in_file.dedup();
        found.append(&mut in_file);
    }
    harness::counter!("query.searched", searched);
    harness::log!(Level::Debug, "query.references", searched, found.len() as u64);
    found
}

/// The names a use of a declaration may be written by: its own and those of the aliases that name it.
fn written_names(database: &Database, declaration: Declaration) -> Vec<String> {
    let mut written = vec![check::written_as(database, declaration)];
    for &file in database.files() {
        let aliases = declarations(database, file).into_iter().filter(|placed| placed.kind == DeclarationKind::Alias);
        for alias in aliases.map(|placed| placed.declaration) {
            if alias_target(database, alias).holds(declaration) {
                written.push(check::written_as(database, alias));
            }
        }
    }
    written.sort_unstable();
    written.dedup();
    written
}

fn declaration_uses(database: &Database, declaration: Declaration, target: Target, found: &mut Vec<Location>) {
    let Some(start) = database.declaration_start(declaration) else { return };
    let file = declaration.file(database);
    let names = database.declaration_names(declaration);
    let uses = names.names.iter().filter(|name| !name.declares && name.target == target);
    found.extend(uses.map(|name| Location::moved(file, start, name.start, name.end)));
}

/// Whether `source` holds `written`, compared only where its first byte stands.
fn holds(source: &[u8], written: &str) -> bool {
    let Some((first, rest)) = written.as_bytes().split_first() else { return true };
    let mut unread = source;
    while let Some(place) = unread.iter().position(|byte| byte == first) {
        unread = &unread[place + 1..];
        if unread.starts_with(rest) {
            return true;
        }
    }
    false
}

/// The declarations whose scope path and name, `main.pick`, hold `pattern`, by file and source order, R-340; an
/// attachment's name is its type's and its own, so `Point.` finds each of `Point`'s, R-222. A signature is no part of
/// what is matched, so a type's name finds the type and not every function over it.
pub fn symbols(database: &Database, pattern: &str) -> Vec<Declaration> {
    let _span = harness::probe!("query.symbols");
    let mut found = Vec::new();
    for &file in database.files().iter().filter(|&&file| !check::file_broken(database, file)) {
        let scope = database.scope_path(file);
        let is_named = |declaration: &Declaration| {
            check::declaration_path_within(database, &scope, *declaration).contains(pattern)
        };
        let named = declarations(database, file).into_iter().map(|placed| placed.declaration);
        found.extend(named.filter(is_named));
    }
    harness::log!(Level::Debug, "query.symbols", found.len() as u64, 0);
    found
}

/// Everything whose stable symbol, R-025, is `symbol`: declarations, a struct's field as `<type>.<field>` or a file's
/// scope. Several only for two declarations of one C function.
pub fn symbol_find(database: &Database, symbol: &str) -> Vec<Target> {
    let _span = harness::probe!("query.symbol_find");
    let mut found = Vec::new();
    let field = symbol.rsplit_once('.');
    for &file in database.files().iter().filter(|&&file| !check::file_broken(database, file)) {
        if database.scope_path(file) == symbol {
            found.push(Target::Scope(file));
        }
        for placed in declarations(database, file) {
            let declaration = placed.declaration;
            // A name `symbol` does not hold is no part of it, unless `symbol` is a C function's, R-057, which its
            // `symbol = "..."` may state.
            let c_symbol = placed.kind == DeclarationKind::Function && !symbol.contains(['.', '(']);
            // An operator has no name; its symbol holds its form, `(_ + _)` or `(_)`, or nothing where it is in error.
            // A member's symbol holds its type's own name, where its declaration may write an alias of the type.
            let is_held = match check::name_last(declaration_name(database, declaration)) {
                "" => symbol.contains("(_") || symbol.ends_with('.'),
                name => symbol.contains(name),
            };
            if !c_symbol && !is_held {
                continue;
            }
            let own = database.function_symbol(declaration);
            if own == symbol {
                found.push(Target::Declaration(declaration));
            }
            if let Some((_, name)) = field.filter(|(owner, _)| own == *owner)
                && let SignatureKind::Struct(fields) = &database.declaration_signature(declaration).kind
                && let Some(index) = fields.iter().position(|field| name_text(database, field.name) == name)
            {
                found.push(Target::Field { owner: declaration, index: index as u32 });
            }
        }
    }
    found
}

/// A target's stable symbol, R-025; `None` for a local, which has none.
pub fn target_symbol(database: &Database, target: Target) -> Option<String> {
    match target {
        Target::Declaration(declaration) => Some(database.function_symbol(declaration)),
        Target::Field { owner, .. } => {
            Some(format!("{}.{}", database.function_symbol(owner), target_name(database, target)))
        }
        Target::Scope(file) => Some(database.scope_path(file)),
        Target::Local { .. } => None,
    }
}

/// A target's name as its declaration writes it.
pub fn target_name(database: &Database, target: Target) -> String {
    match target {
        Target::Field { owner, index } => match &database.declaration_signature(owner).kind {
            SignatureKind::Struct(fields) => {
                fields.get(index as usize).map_or(String::new(), |field| name_text(database, field.name).to_owned())
            }
            _ => String::new(),
        },
        Target::Scope(file) => database.scope_path(file),
        Target::Declaration(_) | Target::Local { .. } => {
            definition(database, target).map_or(String::new(), |location| {
                let bytes = database.text(location.file).bytes();
                let name = bytes.get(location.start as usize..location.end as usize).unwrap_or_default();
                String::from_utf8_lossy(name).into_owned()
            })
        }
    }
}

/// The byte offset of a 1-based line and byte column, as a diagnostic counts them, R-140; `None` past the line's end.
pub fn offset_of(lines: &LineIndex, line: u32, column: u32) -> Option<u32> {
    if line == 0 || column == 0 || line > lines.line_count() {
        return None;
    }
    let (start, end) = lines.line_range(line);
    start.checked_add(column - 1).filter(|&offset| offset <= end)
}

// ------------------------------------------------------------------------------------------------------------- JSON

/// An answer as `nya query -format json` and the server's `nya/<query>` requests give it, and its located lines, R-336.
#[derive(Clone, PartialEq, Debug)]
pub struct Answer {
    pub value: Value,
    pub lines: Vec<String>,
}

/// The files an answer's spans lie in, each with its line index, made once.
#[derive(Default)]
struct Places {
    lines: Vec<(SourceFile, Arc<LineIndex>)>,
}

impl Places {
    fn index(&mut self, database: &Database, file: SourceFile) -> Arc<LineIndex> {
        if let Some((_, lines)) = self.lines.iter().find(|(known, _)| *known == file) {
            return lines.clone();
        }
        let lines = Arc::new(LineIndex::new(database.text(file).bytes()));
        self.lines.push((file, lines.clone()));
        lines
    }

    /// A location as R-336 writes a span, and as `file:line:column`.
    fn show(&mut self, database: &Database, location: Location) -> (Value, String) {
        let lines = self.index(database, location.file);
        let path = database.path(location.file).to_string_lossy();
        let view = SourceView { path: &path, source: database.text(location.file).bytes(), lines: &lines };
        let position = lines.position(location.start);
        let span = Span::new(FileId(0), location.start, location.end);
        (Value::Object(span_json(&[view], span)), format!("{path}:{}:{}", position.line, position.column))
    }
}

/// `type`: `{type, span, overload}`, `overload` the symbol of the function chosen or `null`; `null` for no type.
pub fn type_answer(database: &Database, file: SourceFile, offset: u32) -> Answer {
    let Some(found) = type_at(database, file, offset) else { return Answer { value: Value::Null, lines: Vec::new() } };
    let (span, place) = Places::default().show(database, found.location);
    let written = check::type_symbol(database, found.written);
    let overload = found.overload.map(|declaration| database.function_symbol(declaration));
    let line = match &overload {
        Some(overload) => format!("{place}: {written}, {overload}"),
        None => format!("{place}: {written}"),
    };
    Answer { value: json!({ "type": written, "span": span, "overload": overload }), lines: vec![line] }
}

/// `definition`: `{symbol, name, span}`, `symbol` `null` for a local; `null` where no name stands.
pub fn definition_answer(database: &Database, file: SourceFile, offset: u32) -> Answer {
    let found = target_at(database, file, offset)
        .and_then(|(target, _)| definition(database, target).map(|location| (target, location)));
    let Some((target, location)) = found else { return Answer { value: Value::Null, lines: Vec::new() } };
    let (span, place) = Places::default().show(database, location);
    let (symbol, name) = (target_symbol(database, target), target_name(database, target));
    let line = format!("{place}: {}", symbol.as_ref().unwrap_or(&name));
    Answer { value: json!({ "symbol": symbol, "name": name, "span": span }), lines: vec![line] }
}

/// `references`: `{symbol, declarations, uses}`, two lists of spans, each use by file and position.
pub fn references_answer(database: &Database, symbol: &str, targets: &[Target]) -> Answer {
    let mut places = Places::default();
    let mut lines = Vec::new();
    let mut shown = |locations: Vec<Location>, label: &str| -> Vec<Value> {
        let mut spans = Vec::with_capacity(locations.len());
        for location in locations {
            let (span, place) = places.show(database, location);
            lines.push(format!("{place}: {label} {symbol}"));
            spans.push(span);
        }
        spans
    };
    let declarations = shown(targets.iter().filter_map(|&target| definition(database, target)).collect(), "declares");
    let mut uses: Vec<Location> = targets.iter().flat_map(|&target| references(database, target)).collect();
    uses.sort_by(|left, right| {
        let key = |location: &Location| (location.start, location.end);
        database.path(left.file).cmp(database.path(right.file)).then(key(left).cmp(&key(right)))
    });
    let uses = shown(uses, "uses");
    Answer { value: json!({ "symbol": symbol, "declarations": declarations, "uses": uses }), lines }
}

/// `symbols`: `{pattern, symbols}`, each `{symbol, kind, span}`, by file and source order.
pub fn symbols_answer(database: &Database, pattern: &str) -> Answer {
    let mut places = Places::default();
    let mut lines = Vec::new();
    let mut found = Vec::new();
    for declaration in symbols(database, pattern) {
        let Some(location) = definition(database, Target::Declaration(declaration)) else { continue };
        let (span, place) = places.show(database, location);
        let symbol = database.function_symbol(declaration);
        let kind = check::declaration_kind(database, declaration).map(DeclarationKind::name);
        lines.push(format!("{place}: {symbol}"));
        found.push(json!({ "symbol": symbol, "kind": kind, "span": span }));
    }
    Answer { value: json!({ "pattern": pattern, "symbols": found }), lines }
}

/// `-compiler_dump names`: each name and each type of every declaration, in load order, as fields and one line, but for
/// a declaration that holds a form of a later phase.
pub fn names_dump(loaded: &Loaded) -> Vec<(Map<String, Value>, String)> {
    let database = &loaded.database;
    let mut items = Vec::new();
    for loaded_file in &loaded.files {
        let file = loaded_file.file;
        let path = database.path(file).to_string_lossy();
        for Placed { declaration, start, .. } in declarations(database, file) {
            let Ok(names) = supported(|| database.declaration_names(declaration)) else { continue };
            let mut push = |what: &str, from: u32, to: u32, text: String| {
                let (from, to) = (from + start, to + start);
                let line = format!("{path} {from}..{to} {what} {text}");
                let fields = [
                    ("path", path.as_ref().into()),
                    ("byte_start", from.into()),
                    ("byte_end", to.into()),
                    ("what", what.into()),
                    ("text", text.into()),
                ];
                items.push((fields.into_iter().map(|(name, value)| (name.to_owned(), value)).collect(), line));
            };
            for name in &names.names {
                let text = target_symbol(database, name.target).unwrap_or_else(|| target_name(database, name.target));
                push(if name.declares { "declares" } else { "uses" }, name.start, name.end, text);
            }
            for typed in &names.types {
                push("type", typed.start, typed.end, check::type_symbol(database, typed.written));
            }
        }
    }
    items
}

/// The diagnostics that keep a file from answering: that it did not read or parse; none for a file that did.
pub fn unanswered(database: &Database, file: SourceFile) -> Arc<Vec<Diagnostic>> {
    if check::file_broken(database, file) { database.file_diagnostics(file) } else { Arc::default() }
}

/// The errors of a file's imports whose path literal does not decode: it names no file to load, R-106, so the load
/// reports none.
pub fn import_errors(database: &Database, file: SourceFile) -> Vec<Diagnostic> {
    let errors = database.declarations(file).into_iter().filter_map(|declaration| database.import_error(declaration));
    let mut errors: Vec<Diagnostic> = errors.collect();
    // Each name a scope pattern binds reads the one import.
    errors.dedup();
    errors
}

/// The path, line and column of `file.nl:line:column`, read from the right, since a path may hold a `:`.
pub fn location_parse(text: &str) -> Option<(&Path, u32, u32)> {
    let mut parts = text.rsplitn(3, ':');
    let column = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    let path = Path::new(parts.next()?);
    let source = path.extension().is_some_and(|extension| extension == SOURCE_EXTENSION);
    (source && line > 0 && column > 0).then_some((path, line, column))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_reads_from_the_right() {
        assert_eq!(location_parse("a:b/main.nl:13:22"), Some((Path::new("a:b/main.nl"), 13, 22)));
        for text in ["main.nl", "main.nl:3", "main.nl:0:1", "main.nl:1:0", "main.nl:a:1", "main.c:1:1", ":1:1", ""] {
            assert_eq!(location_parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_source_holds_a_name_wherever_it_starts() {
        for (written, held) in [("", true), ("aab", true), ("ab", true), ("bc", true), ("c", true), ("ca", false)] {
            assert_eq!(holds(b"aaabc", written), held, "{written:?}");
        }
        assert!(!holds(b"", "a"));
    }

    #[test]
    fn offset_counts_bytes_from_one_up_to_the_line_break() {
        let lines = LineIndex::new("ab\n\u{e9}c\n".as_bytes());
        assert_eq!(offset_of(&lines, 1, 1), Some(0));
        assert_eq!(offset_of(&lines, 1, 3), Some(2), "the line break itself is a place");
        assert_eq!(offset_of(&lines, 1, 4), None);
        assert_eq!(offset_of(&lines, 2, 3), Some(5), "a column is a byte, as a diagnostic's is");
        assert_eq!(offset_of(&lines, 3, 1), Some(7), "the end of the file");
        assert_eq!((offset_of(&lines, 4, 1), offset_of(&lines, 0, 1), offset_of(&lines, 1, 0)), (None, None, None));
    }
}
