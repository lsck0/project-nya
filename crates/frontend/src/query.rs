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
//! the checker does not support yet ends the run as there, unless what the checker resolved before it stopped holds the
//! answer. It leaves out the errors of a name a scope binds twice,
//! R-210, and of a duplicated function, R-186, so a program refused there still answers, a use meaning the first of the
//! declarations it cannot tell apart; and it leaves out the lowering, with the size of a function's frame. A checker's
//! error is no part of an answer.

use std::borrow::Cow;
use std::cell::{RefCell, RefMut};
use std::path::Path;
use std::sync::Arc;

use harness::crash::NotSupported;
use harness::log::Level;
use serde_json::{Map, Value, json};

use crate::check::{self, SignatureKind, Type};
use crate::database::{
    Database, Declaration, DeclarationKind, EditedDeclaration, FileSummary, Instance, PlacedDeclaration, ScopeTarget,
    SourceFile, alias_target, body_summary, declaration_edited, declaration_name, declarations_placed, is_template,
    name_text, outline_declaration, supported,
};
use crate::diagnostic::{Diagnostic, FileId, LineIndex, SourceView, Span, span_json};
use crate::editor::shown_place;
use crate::loader::{Loaded, SOURCE_EXTENSION};
use crate::outline::OutlineEntry;
use crate::syntax::{
    TokenIndex, TokenKind, Tokens, is_identifier_continue, may_hold_padding, name_joined, tokens_scan,
    tokens_scan_into, written_name_end,
};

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

impl Target {
    /// The same in the file as written: a file under other arguments has its declarations at the same places, R-229.
    pub fn written(self, database: &Database) -> Self {
        match self {
            Self::Scope(file) => Self::Scope(file.written(database)),
            Self::Declaration(declaration) => Self::Declaration(declaration.written(database)),
            Self::Field { owner, index } => Self::Field { owner: owner.written(database), index },
            Self::Local { function, local } => Self::Local { function: function.written(database), local },
        }
    }
}

const _: () = assert!(size_of::<Target>() == 12);
const _: () = assert!(size_of::<Name>() == 24);
const _: () = assert!(size_of::<Typed>() == 12);

/// Every name a declaration writes and every expression it types, each list by position and an outer span before the
/// spans inside it. Where the checker reached what a later phase brings, `waits_for` names the phase and the lists hold
/// what it resolved before: true each, but not all there is.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DeclarationNames {
    pub names: Vec<Name>,
    pub types: Vec<Typed>,
    pub waits_for: Option<&'static str>,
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

    /// Ends the run at the phase the lists wait for, for an answer that needs all of them or did not find its place.
    pub(crate) fn whole_require(&self) {
        if let Some(phase) = self.waits_for {
            harness::not_supported(phase);
        }
    }

    /// `found`, or the phase that may bring it.
    fn found_require<Found>(&self, found: Option<Found>) -> Option<Found> {
        if found.is_none() {
            self.whole_require();
        }
        found
    }
}

/// A declaration's recording while the checker runs over it. A form is a type, value or statement: `form` is the
/// innermost being checked, which stays the one that stopped the check, and `form_waiting` the first value that waits
/// for a later phase while the rest is checked.
pub(crate) struct Recording {
    declaration: Declaration,
    names: DeclarationNames,
    placeholder: PlaceholderChecked,
    pub form: Option<Span>,
    pub form_waiting: Option<Span>,
}

/// What the checker knows where a value is being written.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PlaceholderChecked {
    /// The type the place wants, when it wants one.
    pub wanted: Option<Type>,
    /// The parameters and `let`s in scope, the innermost first.
    pub locals: Vec<LocalInScope>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LocalInScope {
    pub name: String,
    pub written: Type,
}

const _: () = assert!(size_of::<LocalInScope>() == 32);

/// The checker's hooks: what it resolves goes into a recording, or on the checking path nowhere, one branch each.
#[derive(Clone, Copy)]
pub(crate) struct Seen<'seen>(Option<&'seen RefCell<Recording>>);

impl<'seen> Seen<'seen> {
    /// `nya check`'s, which records nothing.
    pub(crate) const NOTHING: Seen<'static> = Seen(None);

    /// Whether anything is recorded, asked before work only a recording needs.
    pub(crate) fn is_recording(self) -> bool {
        self.0.is_some()
    }

    pub(crate) fn recording(self) -> Option<RefMut<'seen, Recording>> {
        self.0.map(RefCell::borrow_mut)
    }

    fn push(self, name: impl FnOnce(Declaration) -> Name) {
        if let Some(mut recording) = self.recording() {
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

    /// That `name` is checked where `wanted` is, with `locals` in scope. Only the placeholder of `placeholder_check` is
    /// recorded, and of several checks of it the first that wants a type.
    pub(crate) fn wanted(self, name: &str, wanted: Option<Type>, locals: impl FnOnce() -> Vec<LocalInScope>) {
        if let Some(recording) = self.0
            && name == PLACEHOLDER
        {
            let mut recording = recording.borrow_mut();
            if recording.placeholder.wanted.is_none() {
                recording.placeholder = PlaceholderChecked { wanted, locals: locals() };
            }
        }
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

/// What `read` records of a declaration, up to what a later phase brings; `read` returns the phase of a value it left
/// out on the way.
pub(crate) fn declaration_record(
    declaration: Declaration,
    read: impl FnOnce(Seen<'_>) -> Option<&'static str>,
) -> Recording {
    let recording = RefCell::new(Recording {
        declaration,
        names: DeclarationNames::default(),
        placeholder: PlaceholderChecked::default(),
        form: None,
        form_waiting: None,
    });
    let ran = supported(|| read(Seen(Some(&recording))));
    let mut recording = recording.into_inner();
    recording.names.waits_for = match ran {
        Ok(phase) => phase,
        Err(NotSupported(phase)) => Some(phase),
    };
    recording
}

/// `declaration_names`'s body. The checker reads some nodes more than once, so an entry recorded twice is kept once.
pub(crate) fn names_build(db: check::Db<'_>, declaration: Declaration) -> DeclarationNames {
    // A template has no code of its own: the checker reads no quote, only what a use of it became, R-268.
    if check::file_broken(db, declaration.file(db)) || is_template(db, declaration) {
        return DeclarationNames::default();
    }
    let mut names =
        declaration_record(declaration, |seen| check::instance_read(db, Instance::of(db, declaration), seen)).names;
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

/// What stands at a place: the checked type, where, and the function a call, an operator or a conversion there chose,
/// whose result the type then is; a function's declared name names the function itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TypeAnswer {
    pub written: Type,
    pub location: Location,
    pub overload: Option<Declaration>,
}

/// The last declaration of a summary that starts at or before `offset`; of a scope pattern's, which share one copy, the
/// one with a name there.
fn placed_before(database: &Database, summary: &FileSummary, base: u32, offset: u32) -> Option<PlacedDeclaration> {
    let within = offset.checked_sub(base)?;
    let after = summary.entries.partition_point(|entry| entry.start <= within);
    let last = after.checked_sub(1)?;
    let start = summary.entries[last].start;
    let first = summary.entries.partition_point(|entry| entry.start < start);
    let names_offset =
        |&index: &usize| database.declaration_names(summary.declarations[index]).name_at(within - start).is_some();
    let named = if first == last { None } else { (first..after).find(names_offset) };
    Some(PlacedDeclaration::of(summary, named.unwrap_or(last), base))
}

/// A declaration and where its copy starts in its file.
#[derive(Clone, Copy)]
pub(crate) struct Holder {
    pub declaration: Declaration,
    pub file: SourceFile,
    pub start: u32,
}

impl Holder {
    /// The innermost declaration whose bytes hold `offset` of a file.
    fn at(database: &Database, file: SourceFile, offset: u32) -> Option<Self> {
        let mut found = match database.file_outline(file) {
            Some(outline) => {
                let after = outline.entries.partition_point(|entry| entry.span[0] <= offset);
                let last = &outline.entries[after.checked_sub(1)?];
                let first = outline.entries.partition_point(|entry| entry.span[0] < last.span[0]);
                let shared = outline.entries[first..after].iter().filter(|_| last.in_pattern);
                let names_offset = |entry: &&OutlineEntry| {
                    let names = database.declaration_names(outline_declaration(database, file, entry));
                    names.name_at(offset - entry.span[0]).is_some()
                };
                let named = shared.into_iter().find(names_offset).unwrap_or(last);
                PlacedDeclaration::outlined(database, file, file.text(database).text(), named)
            }
            None => placed_before(database, &database.file_summary(file), 0, offset)?,
        };
        while found.holds_declarations {
            let body = body_summary(database, found.declaration);
            let Some(inner) = placed_before(database, &body.names, found.start, offset) else { break };
            let length = database.declaration_syntax(inner.declaration)?.source.len() as u32;
            if offset >= inner.start + length {
                break;
            }
            found = inner;
        }
        Some(Self { declaration: found.declaration, file, start: found.start })
    }

    /// Where the bytes `start..end` of the copy stand in the file.
    pub fn location(self, start: u32, end: u32) -> Location {
        Location { file: self.file, start: self.start + start, end: self.start + end }
    }
}

/// The scope a declaration names, an import or an alias of one; `None` for any other declaration.
pub(crate) fn scope_named(database: &Database, declaration: Declaration) -> Option<ScopeTarget> {
    match database.declaration_signature(declaration).kind {
        SignatureKind::Import(scope) => scope,
        SignatureKind::Alias(_) => alias_target(database, declaration).scope(database).flatten(),
        _ => None,
    }
}

/// A name's meaning and the name's bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TargetAnswer {
    pub target: Target,
    pub location: Location,
}

/// What the name at `offset` of a file means, which a later phase may be the first to say.
pub fn target_at(database: &Database, file: SourceFile, offset: u32) -> Option<TargetAnswer> {
    let _span = harness::probe!("query.target");
    let found = name_at(database, file, offset);
    if found.is_none() {
        let holder = Holder::at(database, file, offset)?;
        database.declaration_names(holder.declaration).whole_require();
    }
    found.map(|found| TargetAnswer { target: found.target.written(database), ..found })
}

/// What the name at `offset` of a file means, as far as the checker resolved it, in the scope under the arguments
/// that the name leads into.
pub fn name_at(database: &Database, file: SourceFile, offset: u32) -> Option<TargetAnswer> {
    let holder = Holder::at(database, file, offset)?;
    let names = database.declaration_names(holder.declaration);
    let name = names.name_at(offset - holder.start)?;
    Some(TargetAnswer { target: name.target, location: holder.location(name.start, name.end) })
}

/// Every name recorded at the bytes of a location: an alias and what it names, or the field and the value of a short
/// form.
pub(crate) fn names_at(database: &Database, location: Location) -> impl Iterator<Item = Name> {
    let holder = Holder::at(database, location.file, location.start);
    let recorded = holder.map(|holder| (database.declaration_names(holder.declaration), holder));
    recorded.into_iter().flat_map(move |(recorded, holder)| {
        let stands_there = move |name: &Name| holder.location(name.start, name.end) == location;
        // The names are sorted by where they start, `names_build`.
        let first = recorded.names.partition_point(|name| holder.start + name.start < location.start);
        let read = first..recorded.names.len();
        let names = read.map(move |index| recorded.names[index]).filter(stands_there);
        names.map(|name| Name { target: name.target.written(database), ..name })
    })
}

/// What a name alone says about its type.
enum NameType {
    /// It has none: a scope's name.
    Nothing,
    /// The type of what it names, and the function when it names one.
    Known { written: Type, overload: Option<Declaration> },
    /// What the checker recorded where it stands.
    Recorded { overload: Option<Declaration> },
}

fn name_type(database: &Database, name: &Name) -> NameType {
    let named = match name.target {
        Target::Scope(_) => return NameType::Nothing,
        Target::Field { .. } | Target::Local { .. } => return NameType::Recorded { overload: None },
        Target::Declaration(named) => named,
    };
    let signature = database.declaration_signature(named);
    if let Some(function) = signature.function() {
        // Each instance has a result of its own.
        if !signature.parameters.is_empty() && !name.declares {
            return NameType::Recorded { overload: Some(named) };
        }
        return NameType::Known { written: function.result, overload: Some(named) };
    }
    match signature.kind {
        SignatureKind::Import(_) => NameType::Nothing,
        SignatureKind::Integer { declared: Some(written), .. }
        | SignatureKind::Float { declared: Some(written), .. }
            if name.declares =>
        {
            NameType::Known { written, overload: None }
        }
        SignatureKind::Struct(_)
        | SignatureKind::Union(_)
        | SignatureKind::Enum(_)
        | SignatureKind::CUnion(_)
        | SignatureKind::Distinct { .. }
            if name.declares =>
        {
            NameType::Known { written: Type::named(database, named), overload: None }
        }
        _ => NameType::Recorded { overload: None },
    }
}

/// The checked type of what stands at `offset` of a file, R-340: of a name, else of the innermost expression there.
/// `None` for an import, an untyped constant's declaration, a mark, punctuation outside every expression and space.
pub fn type_at(database: &Database, file: SourceFile, offset: u32) -> Option<TypeAnswer> {
    let _span = harness::probe!("query.type");
    let holder = Holder::at(database, file, offset)?;
    let names = database.declaration_names(holder.declaration);
    let offset = offset - holder.start;
    let mut chosen = None;
    if let Some(name) = names.name_at(offset) {
        match name_type(database, name) {
            NameType::Nothing => return None,
            NameType::Known { written, overload } => {
                return Some(TypeAnswer { written, location: holder.location(name.start, name.end), overload });
            }
            NameType::Recorded { overload } => chosen = overload,
        }
    }
    let typed = names.found_require(names.typed_at(offset))?;
    Some(TypeAnswer { written: typed.written, location: holder.location(typed.start, typed.end), overload: chosen })
}

/// The type `type_at` found, as a stable symbol writes it and with the names of the parameters it holds.
pub(crate) fn type_answer_text(database: &Database, typed: &TypeAnswer) -> String {
    let text = check::type_symbol(database, typed.written);
    match Holder::at(database, typed.location.file, typed.location.start) {
        Some(holder) => check::declared_parameters_named(database, text, holder.declaration),
        None => text,
    }
}

/// A member of a value: what its name means and its type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Member {
    pub target: Target,
    pub written: Type,
}

const _: () = assert!(size_of::<Member>() == 16);

/// The name a place is checked with, since the one being written there is incomplete or missing.
const PLACEHOLDER: &str = "completion_placeholder";

/// The start of the run of name bytes that ends a text.
fn name_part_start(text: &[u8]) -> usize {
    text.len() - text.iter().rev().take_while(|&&byte| is_identifier_continue(byte)).count()
}

/// The text before the padding that ends it, behind a part of a name, R-122; a `\` alone is one being written.
fn padding_strip(text: &[u8]) -> Option<&[u8]> {
    let spaces = text.iter().rev().take_while(|&&byte| byte == b' ').count();
    let part = text[..text.len() - spaces].strip_suffix(b"\\")?;
    part.last().is_some_and(|&byte| is_identifier_continue(byte)).then_some(part)
}

/// A file's text around the name at a place, which may be empty or half written.
pub(crate) struct NameGap<'text> {
    pub before: &'text [u8],
    pub after: &'text [u8],
}

impl<'text> NameGap<'text> {
    pub fn at(text: &'text [u8], offset: u32) -> Option<Self> {
        let left = text.get(..offset as usize)?;
        let is_in_padding = padding_strip(left).is_some();
        let mut before = &left[..name_part_start(left)];
        while let Some(part) = padding_strip(before) {
            before = &part[..name_part_start(part)];
        }
        Some(Self { before, after: &text[written_name_end(text, left.len(), is_in_padding)..] })
    }

    /// The text with `name` in the gap.
    pub fn filled(&self, name: &str) -> Vec<u8> {
        [self.before, name.as_bytes(), self.after].concat()
    }
}

/// The fields of the value before the `.` that the name at `offset` of a file follows, R-146, in their order. None
/// where the checker does not reach the value.
pub fn members_at(database: &Database, file: SourceFile, offset: u32) -> Vec<Member> {
    let _span = harness::probe!("query.members");
    let Some(gap) = NameGap::at(database.text(file).bytes(), offset) else { return Vec::new() };
    if !gap.before.ends_with(b".") {
        return Vec::new();
    }
    let Some(copy) = function_with_placeholder(database, file, &gap) else { return Vec::new() };
    let dot = gap.before.len() as u32 - 1;
    let recording = function_copy_record(database, &copy);
    let value = recording.names.types.iter().find(|typed| copy.start + typed.end == dot);
    value.map_or(Vec::new(), |value| fields(database, value.written))
}

/// What the checker knows where the name at `offset` of a file stands as a value, R-439. Nothing where it does not
/// reach the place.
pub fn placeholder_check(database: &Database, file: SourceFile, offset: u32) -> PlaceholderChecked {
    let _span = harness::probe!("query.placeholder");
    let Some(gap) = NameGap::at(database.text(file).bytes(), offset) else { return PlaceholderChecked::default() };
    let Some(copy) = function_with_placeholder(database, file, &gap) else { return PlaceholderChecked::default() };
    function_copy_record(database, &copy).placeholder
}

fn function_copy_record(database: &Database, copy: &EditedDeclaration) -> Recording {
    declaration_record(copy.declaration, |seen| {
        check::declaration_copy_read(database, copy.declaration, &copy.syntax, copy.constants.clone(), seen)
    })
}

/// A copy of the function around `gap` that parses, with `PLACEHOLDER` as the name. What is being written seldom
/// parses, so the first of these that does is taken: the text as it is, a `;` after the name, the open brackets closed
/// with a `;` after them, and the last without the rest of the function.
fn function_with_placeholder(database: &Database, file: SourceFile, gap: &NameGap<'_>) -> Option<EditedDeclaration> {
    let closers = brackets_closing(gap.before);
    let statement_ended = format!("{PLACEHOLDER}{};", closers.expression);
    let function_ended = [gap.before, statement_ended.as_bytes(), closers.blocks.as_bytes()].concat();
    let start = gap.before.len() as u32;
    let copy = |text: Vec<u8>| declaration_edited(database, file, text, start);
    copy(gap.filled(PLACEHOLDER))
        .or_else(|| copy(gap.filled(&format!("{PLACEHOLDER};"))))
        .or_else(|| copy(gap.filled(&statement_ended)))
        .or_else(|| copy(function_ended))
}

/// What closes the brackets open at a text's end.
struct BracketsClosing {
    /// Those of the statement being written, `)` and `]`.
    expression: String,
    /// Those of the blocks around it, each `}`, and the declaration's `;`.
    blocks: String,
}

fn brackets_closing(text: &[u8]) -> BracketsClosing {
    let tokens = tokens_scan(text);
    let mut open = Vec::new();
    for index in 0..tokens.count() {
        match tokens.kind(TokenIndex(index)) {
            TokenKind::ParenOpen => open.push(')'),
            TokenKind::BracketOpen => open.push(']'),
            TokenKind::BraceOpen => open.push('}'),
            TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose => drop(open.pop()),
            _ => {}
        }
    }
    open.reverse();
    let block = open.iter().position(|&closer| closer == '}').unwrap_or(open.len());
    let (expression, blocks) = open.split_at(block);
    BracketsClosing { expression: expression.iter().collect(), blocks: format!("{};", String::from_iter(blocks)) }
}

/// The fields of a struct's value or of a pointer to one.
fn fields(database: &Database, written: Type) -> Vec<Member> {
    let value = written.pointee(database).map_or(written, |(pointee, _)| pointee);
    let Some((owner, _)) = value.as_declared(database) else { return Vec::new() };
    let check::Members::Fields(fields) = check::members_of(database, value) else { return Vec::new() };
    let members = fields.iter().enumerate();
    members
        .map(|(index, _)| Member {
            target: Target::Field { owner, index: index as u32 },
            written: check::field_type_of(database, value, &fields, index),
        })
        .collect()
}

/// Where a target is declared: its name there, or the start of the file a scope is.
pub fn definition(database: &Database, target: Target) -> Option<Location> {
    let _span = harness::probe!("query.definition");
    let target = target.written(database);
    let declaration = match target {
        Target::Scope(file) => return Some(Location { file, start: 0, end: 0 }),
        Target::Declaration(declaration) => declaration,
        Target::Field { owner, index } => {
            if let Some(tagged) = check::tagged_field_declaration(database, owner, index as usize) {
                return definition(database, Target::Declaration(tagged));
            }
            owner
        }
        Target::Local { function, .. } => function,
    };
    let holder =
        Holder { declaration, file: declaration.file(database), start: database.declaration_start(declaration)? };
    if target == Target::Declaration(declaration) {
        // From its syntax alone, so a declaration whose body does not check yet still has a place.
        let name = check::declaration_name_span(database, declaration)?;
        return Some(holder.location(name.start, name.end));
    }
    let names = database.declaration_names(declaration);
    let name = names.found_require(names.declared(target))?;
    Some(holder.location(name.start, name.end))
}

/// A form of a later phase that stands where an answer needs all there is. Its place is the name of the declaration
/// that holds it, or the place that was asked about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LaterForm {
    pub phase: &'static str,
    pub place: Location,
}

const _: () = assert!(size_of::<LaterForm>() == 32);

impl LaterForm {
    /// What to say of an answer that it stops.
    pub fn reason(&self, database: &Database) -> String {
        format!("not supported yet: {}, which {} needs", self.phase, shown_place(database, self.place))
    }
}

/// Runs `work` to its end or to the form of a later phase it meets, which stands at `place`.
pub(crate) fn supported_at<Place, Work, Answer>(place: Place, work: Work) -> Result<Answer, LaterForm>
where
    Place: FnOnce() -> Location,
    Work: FnOnce() -> Answer,
{
    supported(work).map_err(|NotSupported(phase)| LaterForm { phase, place: place() })
}

/// The name of a declaration, or its start where it has none.
fn declared_name_place(database: &Database, declaration: Declaration) -> Location {
    let start = database.declaration_start(declaration).unwrap_or(0);
    let holder = Holder { declaration, file: declaration.file(database), start };
    let name = supported(|| check::declaration_name_span(database, declaration)).ok().flatten();
    name.map_or_else(|| holder.location(0, 0), |name| holder.location(name.start, name.end))
}

/// A file and all it declares, in source order.
struct FileDeclarations {
    file: SourceFile,
    placed: Vec<PlacedDeclaration>,
}
const _: () = assert!(size_of::<FileDeclarations>() == 32);

/// Every use of a target in the program, its declaration left out, by file and position. A declaration that writes
/// neither the target's name nor that of an alias of it is not checked, since no use can stand in it.
pub fn references(database: &Database, target: Target) -> Vec<Location> {
    references_or_form(database, target).unwrap_or_else(|form| harness::not_supported(form.phase))
}

/// `references`, or the form of a later phase that may hide a use.
pub fn references_or_form(database: &Database, target: Target) -> Result<Vec<Location>, LaterForm> {
    let _span = harness::probe!("query.references");
    let target = target.written(database);
    let mut found = Vec::new();
    let mut searched: u64 = 0;
    let mut in_file: Vec<Location> = Vec::new();
    if let Target::Local { function, .. } = target {
        declaration_uses(database, function, target, &mut found)?;
        return Ok(found);
    }
    let declared_in = |&file: &SourceFile| FileDeclarations { file, placed: declarations_placed(database, file) };
    let files: Vec<FileDeclarations> = database.files().iter().map(declared_in).collect();
    let written = match target {
        Target::Declaration(declaration) => written_names(database, &files, declaration)?,
        Target::Field { .. } => vec![target_name(database, target)],
        Target::Scope(_) | Target::Local { .. } => Vec::new(),
    };
    for FileDeclarations { file, placed: declared } in &files {
        for placed in declared {
            let may_use = match target {
                Target::Scope(_) => placed.kind == DeclarationKind::Import || placed.imports,
                _ => written.iter().any(|name| declaration_holds(database, *file, placed, name)),
            };
            if may_use {
                searched += 1;
                declaration_uses(database, placed.declaration, target, &mut in_file)?;
            }
        }
        // A body's declarations stand among the uses of their function, and a scope pattern's share their import.
        in_file.sort_unstable_by_key(|location| (location.start, location.end));
        in_file.dedup();
        found.append(&mut in_file);
    }
    harness::counter!("query.searched", searched);
    harness::log!(Level::Debug, "query.references", searched, found.len() as u64);
    Ok(found)
}

/// The names a use of a declaration may be written by: its own and those of the aliases that name it.
fn written_names(
    database: &Database,
    files: &[FileDeclarations],
    declaration: Declaration,
) -> Result<Vec<String>, LaterForm> {
    let mut written = vec![check::written_as(database, declaration)];
    let placed = files.iter().flat_map(|file| &file.placed);
    for alias in placed.filter(|placed| placed.kind == DeclarationKind::Alias) {
        let place = || declared_name_place(database, alias.declaration);
        if supported_at(place, || alias_target(database, alias.declaration).means(database, declaration))? {
            written.push(check::written_as(database, alias.declaration));
        }
    }
    written.sort_unstable();
    written.dedup();
    Ok(written)
}

fn declaration_uses(
    database: &Database,
    declaration: Declaration,
    target: Target,
    found: &mut Vec<Location>,
) -> Result<(), LaterForm> {
    let Some(start) = database.declaration_start(declaration) else { return Ok(()) };
    let holder = Holder { declaration, file: declaration.file(database), start };
    let names = database.declaration_names(declaration);
    if let Some(phase) = names.waits_for {
        return Err(LaterForm { phase, place: declared_name_place(database, declaration) });
    }
    let uses = names.names.iter().filter(|name| !name.declares && name.target.written(database) == target);
    found.extend(uses.map(|name| holder.location(name.start, name.end)));
    Ok(())
}

/// Whether a declaration's text holds `written`; one of an outlined file is not parsed for it.
fn declaration_holds(database: &Database, file: SourceFile, placed: &PlacedDeclaration, written: &str) -> bool {
    match placed.end {
        0 => database.declaration_syntax(placed.declaration).is_some_and(|syntax| holds(&syntax.source, written)),
        end => {
            let source = database.text(file).bytes().get(placed.start as usize..end as usize);
            holds(source.unwrap_or_default(), written)
        }
    }
}

/// Whether `source` holds `written`, compared only where its first byte stands.
pub(crate) fn holds(source: &[u8], written: &str) -> bool {
    let Some((first, rest)) = written.as_bytes().split_first() else { return true };
    let mut unread = source;
    while let Some(place) = unread.iter().position(|byte| byte == first) {
        unread = &unread[place + 1..];
        if unread.starts_with(rest) {
            return true;
        }
    }
    may_hold_padding(source) && {
        let mut tokens = Tokens::default();
        tokens_scan_into(source, &mut tokens);
        let names = (0..tokens.count()).map(TokenIndex);
        names.into_iter().any(|token| tokens.text(token, source) == written.as_bytes())
    }
}

/// The declarations whose name without its signature is `pattern`, its scope written or left out, `*` in it standing
/// for any run of characters, by file and source order, R-340. An attachment's name is its type's and its own, so
/// `Point.*` finds each of `Point`'s, R-222, those of another scope too.
pub fn symbols(database: &Database, pattern: &str) -> Vec<Declaration> {
    let _span = harness::probe!("query.symbols");
    let mut found = Vec::new();
    for &file in database.files().iter().filter(|&&file| !check::file_broken(database, file)) {
        let is_named = |declaration: &Declaration| declaration_matches(database, *declaration, pattern);
        found.extend(database.declarations(file).into_iter().filter(is_named));
    }
    harness::log!(Level::Debug, "query.symbols", found.len() as u64, 0);
    found
}

/// Whether `pattern` is the name of a declaration, with the scope of its file, without it, or without that of the type
/// it is attached to either. The scope of what a body declares is all that stands around it. What has no name, as a
/// pattern has none, is nothing to find.
fn declaration_matches(database: &Database, declaration: Declaration, pattern: &str) -> bool {
    let scope = database.scope_path(declaration.file(database));
    let path = check::declaration_path_within(database, &scope, declaration);
    let name = name_below(&path, &scope);
    if name.is_empty() {
        return false;
    }
    if pattern_matches(pattern, &path) || pattern_matches(pattern, name) {
        return true;
    }
    if declaration.owner(database).is_some() {
        return pattern_matches(pattern, declaration_name(database, declaration));
    }
    check::attached_scope(database, declaration)
        .is_some_and(|owner| pattern_matches(pattern, name_below(name, &database.scope_path(owner))))
}

/// `path` without the scope path before it, whole where it has another.
fn name_below<'path>(path: &'path str, scope: &str) -> &'path str {
    path.strip_prefix(scope).and_then(|below| below.strip_prefix('.')).unwrap_or(path)
}

/// Whether `name` is `pattern`, each `*` standing for any run of characters. After a mismatch the last `*` takes one
/// character more, since a longer run of an earlier one finds nothing that this does not.
fn pattern_matches(pattern: &str, name: &str) -> bool {
    let (pattern, name) = (pattern.as_bytes(), name.as_bytes());
    let (mut read, mut met) = (0, 0);
    let mut last_star: Option<StarTaken> = None;
    while met < name.len() {
        if pattern.get(read) == Some(&b'*') {
            last_star = Some(StarTaken { place: read, name_end: met });
            read += 1;
        } else if pattern.get(read) == Some(&name[met]) {
            read += 1;
            met += 1;
        } else if let Some(star) = &mut last_star {
            star.name_end += 1;
            read = star.place + 1;
            met = star.name_end;
        } else {
            return false;
        }
    }
    pattern[read..].iter().all(|&byte| byte == b'*')
}

/// A `*` of a pattern, and where the run of the name that it stands for ends.
struct StarTaken {
    place: usize,
    name_end: usize,
}

/// Everything whose stable symbol, R-025, is `symbol`: declarations, a struct's field as `<type>.<field>` or a file's
/// scope. Several only for two declarations of one C function. The phase of a declaration that waits for one ends the
/// run where the answer would be silently short: it imports that C function, or it may have the symbol and nothing has.
pub fn symbol_find(database: &Database, symbol: &str) -> Vec<Target> {
    let _span = harness::probe!("query.symbol_find");
    let mut found = Vec::new();
    // The phase of the first declaration that may have the symbol and waits for one.
    let mut waits_for = None;
    let field = symbol.rsplit_once('.');
    // Only a C function's symbol, R-057, and a file's scope hold neither.
    let is_c_symbol = !symbol.contains(['.', '(']);
    for &file in database.files().iter().filter(|&&file| !check::file_broken(database, file)) {
        if database.scope_path(file) == symbol {
            found.push(Target::Scope(file));
        }
        for placed in declarations_placed(database, file) {
            let declaration = placed.declaration;
            // A name `symbol` does not hold is no part of it, unless `symbol` is a C function's, which its
            // `symbol = "..."` may state.
            let may_import = is_c_symbol && placed.kind == DeclarationKind::Function;
            // An operator has no name; its symbol holds its form, `(_ + _)` or `(_)`, or nothing where it is in error.
            // A member's symbol holds its type's own name, where its declaration may write an alias of the type.
            let is_held = match check::name_last(declaration_name(database, declaration)) {
                "" => symbol.contains("(_") || symbol.ends_with('.'),
                name => symbol.contains(name),
            };
            if !may_import && !is_held {
                continue;
            }
            let own = symbol_or_path(database, declaration);
            if own == symbol {
                found.push(Target::Declaration(declaration));
            }
            let signature = match database.declaration_signature_or_phase(declaration) {
                Ok(signature) => signature,
                Err(phase) => {
                    // Another declaration of the C function may be found, and the answer lacks this one.
                    if is_c_symbol && check::c_symbol_written(database, declaration).as_deref() == Some(symbol) {
                        harness::not_supported(phase);
                    }
                    waits_for = waits_for.or((!is_c_symbol).then_some(phase));
                    continue;
                }
            };
            if let Some((_, name)) = field.filter(|(owner, _)| own == *owner)
                && let SignatureKind::Struct(fields) | SignatureKind::CUnion(fields) = &signature.kind
                && let Some(index) = fields.iter().position(|field| name_text(database, field.name) == name)
            {
                found.push(Target::Field { owner: declaration, index: index as u32 });
            }
        }
    }
    if let Some(phase) = waits_for.filter(|_| found.is_empty()) {
        harness::not_supported(phase);
    }
    found
}

/// A declaration's stable symbol, R-025, or its path where its signature waits for a later phase, so that it hides no
/// other declaration of an answer.
fn symbol_or_path(database: &Database, declaration: Declaration) -> String {
    match database.declaration_signature_or_phase(declaration) {
        Ok(_) => database.function_symbol(declaration),
        Err(_) => check::declaration_path(database, declaration),
    }
}

/// A target's stable symbol, R-025, or `symbol_or_path`'s path; `None` for a local, which has none.
pub fn target_symbol(database: &Database, target: Target) -> Option<String> {
    match target {
        Target::Declaration(declaration) => Some(symbol_or_path(database, declaration)),
        Target::Field { owner, .. } => {
            Some(format!("{}.{}", symbol_or_path(database, owner), target_name(database, target)))
        }
        Target::Scope(file) => Some(database.scope_path(file)),
        Target::Local { .. } => None,
    }
}

/// A target's name as its declaration writes it.
pub fn target_name(database: &Database, target: Target) -> String {
    if let Target::Scope(file) = target {
        return database.scope_path(file);
    }
    String::from_utf8_lossy(&target_name_bytes(database, target)).into_owned()
}

/// `target_name` where it stands in the program's text, without its padding, R-122; empty for a scope, whose path no
/// file writes whole.
pub(crate) fn target_name_bytes(database: &Database, target: Target) -> Cow<'_, [u8]> {
    let written: &[u8] = match target {
        Target::Scope(_) => &[],
        Target::Field { owner, index } => match &database.declaration_signature(owner).kind {
            SignatureKind::Struct(fields) | SignatureKind::CUnion(fields) => {
                fields.get(index as usize).map_or(&[], |field| name_text(database, field.name).as_bytes())
            }
            _ => &[],
        },
        Target::Declaration(_) | Target::Local { .. } => {
            let declared = definition(database, target);
            declared.map_or(&[], |location| location_text(database, location))
        }
    };
    name_joined(written)
}

/// The bytes of a file at a location.
pub(crate) fn location_text(database: &Database, location: Location) -> &[u8] {
    let text = database.text(location.file).bytes();
    text.get(location.start as usize..location.end as usize).unwrap_or_default()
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
    let written = type_answer_text(database, &found);
    let overload = found.overload.map(|declaration| database.function_symbol(declaration));
    let line = match &overload {
        Some(overload) => format!("{place}: {written}, {overload}"),
        None => format!("{place}: {written}"),
    };
    Answer { value: json!({ "type": written, "span": span, "overload": overload }), lines: vec![line] }
}

/// `definition`: `{symbol, name, span}`, `symbol` `null` for a local; `null` where no name stands.
pub fn definition_answer(database: &Database, file: SourceFile, offset: u32) -> Answer {
    let nothing = Answer { value: Value::Null, lines: Vec::new() };
    let Some(TargetAnswer { target, .. }) = target_at(database, file, offset) else { return nothing };
    let Some(location) = definition(database, target) else { return nothing };
    let (span, place) = Places::default().show(database, location);
    let symbol = target_symbol(database, target);
    let name = target_name(database, target);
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
        let symbol = symbol_or_path(database, declaration);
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
        for PlacedDeclaration { declaration, start, .. } in declarations_placed(database, file) {
            let whole = || {
                let names = database.declaration_names(declaration);
                names.whole_require();
                names
            };
            let Ok(names) = supported(whole) else { continue };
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
