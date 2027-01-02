//! What may be written at a place, R-439, R-438, R-146, and the call around it.
//!
//! `complete` turns a file and a byte into a sorted list of items:
//!
//! 1. `context_read` tells from the tokens before the place what kind of thing goes there.
//! 2. `Completing::items_collect` adds the items of that kind: a scope's public names, a value's fields, types, or
//!    everything a value may start with.
//! 3. For a value, `query::placeholder_check` asks the checker which type the place wants and which locals it sees.
//! 4. `Completing::outside_names_add` adds the scopes the file does not import and their public names, each with its
//!    import: `public_names_find` finds them and `outside_names_choose` takes the best.
//! 5. `Completing::items_sort` puts the likeliest first and drops a name offered twice.
//!
//! `call_help` turns a file and a byte into the overloads of the call around it:
//!
//! 1. `call_read` finds the innermost open call and its arguments in the tokens before the place.
//! 2. `callee_functions` finds the functions its name means.
//! 3. `parameter_filled` tells which parameter the argument being written fills in each of them.
//!
//! `name_fixes` gives an unknown name's scopes for a code action.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use harness::log::Level;

use crate::check::{self, Found, SignatureKind, Type, type_symbol};
use crate::database::{
    Database, Declaration, DeclarationKind, ScopeTarget, SourceFile, alias_target, directory_scopes, name_text,
    scope_entries, supported, text_entries,
};
use crate::editor::{ImportEdit, documentation_above, import_edit, import_of, token_at, type_spelled};
use crate::lang::Scalar;
use crate::loader::{Layout, import_text};
use crate::outline::{Outline, outline_read};
use crate::query::{self, NameGap};
use crate::syntax::{TokenIndex, TokenKind, Tokens, name_joined};

/// The names of scopes not imported that one answer offers; a longer prefix finds the others.
const OUTSIDE_NAMES_MAX: usize = 100;

/// How many of these may be the scopes themselves.
const OUTSIDE_SCOPES_MAX: usize = 20;

/// What an item is, which an editor shows as an icon.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind {
    Constant,
    Function,
    Type,
    Scope,
    Directory,
    Local,
    Field,
    Argument,
    Keyword,
}

/// Where an item stands among the others, the likeliest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Rank {
    /// It gives a value of the type the place wants.
    WantedType,
    Argument,
    Local,
    OwnFile,
    Prelude,
    OutsideScope,
    Keyword,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Item {
    pub label: String,
    pub kind: ItemKind,
    pub rank: Rank,
    /// Its type, value or signature.
    pub detail: String,
    /// The path of the scope it comes from, when the file does not see it by its own name.
    pub scope: Option<String>,
    /// What accepting it writes in place of the name being written.
    pub text: String,
    /// The import accepting it adds, R-438.
    pub import: Option<ImportEdit>,
}

const _: () = assert!(size_of::<Item>() == 160);

/// What may stand at a place, the likeliest first.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Completion {
    pub items: Vec<Item>,
    /// The bytes of the name being written, which an accepted item replaces.
    pub replaced: [u32; 2],
    /// Whether a longer name may find items this answer leaves out.
    pub incomplete: bool,
}

/// The public names of a file the program does not hold.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OutsideScope {
    pub path: PathBuf,
    /// The name its scope line states, R-238; empty where it states none.
    pub stated: String,
    pub names: Vec<OutsideName>,
}

const _: () = assert!(size_of::<OutsideScope>() == 72);

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OutsideName {
    pub name: String,
    pub kind: DeclarationKind,
}

const _: () = assert!(size_of::<OutsideName>() == 32);

impl OutsideScope {
    /// The public names of a file of `std/`: off its outline, and off its tree where it has none. The outline of a file
    /// still being written takes a declaration without its `;` and the next one for one.
    pub fn read_of_std(path: &Path, text: Vec<u8>) -> Self {
        match outline_read(&text) {
            Some(outline) => Self::of_outline(path, &text, &outline),
            None => Self::read(path, text),
        }
    }

    fn of_outline(path: &Path, text: &[u8], outline: &Outline) -> Self {
        let written =
            |[start, end]: [u32; 2]| String::from_utf8_lossy(&text[start as usize..end as usize]).into_owned();
        let mut names = Vec::new();
        for entry in outline.entries.iter().filter(|entry| entry.public) {
            let name = written(entry.name);
            if is_name_of_scope(&name, entry.kind) {
                names.push(OutsideName { name, kind: entry.kind });
            }
        }
        Self { path: path.to_path_buf(), stated: written(outline.scope_name), names }
    }

    /// The public names of the file at `path` from its text alone.
    pub fn read(path: &Path, text: Vec<u8>) -> Self {
        let summary = text_entries(path, text);
        let mut names = Vec::new();
        for entry in &summary.entries {
            let name = summary.text_of(entry.name);
            if entry.public && is_name_of_scope(name, entry.kind) {
                names.push(OutsideName { name: name.to_owned(), kind: entry.kind });
            }
        }
        Self { path: path.to_path_buf(), stated: summary.scope_name().to_owned(), names }
    }
}

/// Whether a public declaration is one of its scope's names to other files. An import is not, since each file writes
/// its own.
fn is_name_of_scope(name: &str, kind: DeclarationKind) -> bool {
    kind != DeclarationKind::Import && is_written_name(name)
}

// ------------------------------------------------------------------------------------------------------- completion

/// What may stand at `offset` of a file; `outside` gives the files the program does not hold, where they matter.
pub fn complete(database: &Database, file: SourceFile, offset: u32, outside: Outside<'_>) -> Completion {
    let _span = harness::probe!("completion.complete");
    let source = database.text(file).bytes();
    let Some(name) = NameGap::at(source, offset) else { return Completion::default() };
    let name_start = name.before.len() as u32;
    let name_end = (source.len() - name.after.len()) as u32;
    let context = database.syntax_tree(file, |tree| context_read(&tree.tokens, source, offset, name_start));
    let mut completing = Completing {
        database,
        file,
        offset,
        name_start,
        prefix: String::from_utf8_lossy(&name_joined(&source[name_start as usize..offset as usize])).into_owned(),
        outside,
        items: Vec::new(),
        incomplete: false,
    };
    completing.items_collect(&context);
    completing.items_sort();
    harness::counter!("completion.items", completing.items.len() as u64);
    harness::log!(Level::Debug, "completion.items", completing.items.len() as u64, u64::from(completing.incomplete));
    Completion { items: completing.items, replaced: [name_start, name_end], incomplete: completing.incomplete }
}

/// The files a program may lack, read as an answer needs them.
#[derive(Clone, Copy)]
pub struct Outside<'read> {
    /// Their paths, all of them.
    pub paths_list: &'read dyn Fn() -> Vec<PathBuf>,
    /// The public names of those read so far.
    pub scopes_read: &'read dyn Fn() -> Vec<Arc<OutsideScope>>,
}

/// What kind of thing goes at a place.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Context {
    /// Nothing the server knows: a name being declared, a comment, a number or a text.
    Unknown,
    /// The path of an import, up to the place.
    ImportPath(String),
    /// A member of the one name before the `.`, a scope's or a value's.
    MemberOfName(String),
    /// A member of the value before the `.`.
    MemberOfValue,
    Type,
    Value,
    /// The start of a declaration.
    Declaration,
}

/// The context of the byte `offset`, whose name starts at `name_start`.
fn context_read(tokens: &Tokens, source: &[u8], offset: u32, name_start: u32) -> Context {
    let touching = token_at(tokens, offset.saturating_sub(1));
    let is_inside = offset < tokens.range(touching).end;
    match tokens.kind(touching) {
        TokenKind::Comment | TokenKind::DocComment | TokenKind::FileComment => return Context::Unknown,
        TokenKind::Number | TokenKind::Character | TokenKind::CharacterUnterminated => return Context::Unknown,
        TokenKind::StringUnterminated => return string_context(tokens, source, offset, touching),
        TokenKind::String if is_inside => return string_context(tokens, source, offset, touching),
        TokenKind::PrefixedStringUnterminated => return Context::Unknown,
        TokenKind::PrefixedString if is_inside => return Context::Unknown,
        _ => {}
    }
    let before = TokensBefore::new(tokens, source, name_start);
    if before.name_is_declared() {
        return Context::Unknown;
    }
    let Some(last) = before.last_token() else { return Context::Declaration };
    match tokens.kind(last) {
        TokenKind::Dot => member_context(tokens, source, last),
        TokenKind::Colon if before.starts_a_statement(last) => Context::Value,
        TokenKind::Colon => Context::Type,
        TokenKind::Symbol if before.text(last) == "->" => Context::Type,
        TokenKind::Semicolon if before.open_bracket(before.end).is_none() => Context::Declaration,
        _ => Context::Value,
    }
}

/// Inside the string token `string`: an import's path behind `scope`, else a text.
fn string_context(tokens: &Tokens, source: &[u8], offset: u32, string: TokenIndex) -> Context {
    let before = TokensBefore { tokens, source, end: string };
    let is_import = before.last_token().is_some_and(|word| tokens.kind(word) == TokenKind::Scope);
    let after_quote = tokens.range(string).start + 1;
    if !is_import || offset < after_quote {
        return Context::Unknown;
    }
    let written = &source[after_quote as usize..offset as usize];
    Context::ImportPath(String::from_utf8_lossy(written).into_owned())
}

/// Behind a `.`, whose object touches it, R-257. A `.` without one starts a variant or a literal of the wanted type,
/// which completion does not offer yet, so it offers nothing.
fn member_context(tokens: &Tokens, source: &[u8], dot: TokenIndex) -> Context {
    let Some(object) = dot.0.checked_sub(1).map(TokenIndex) else { return Context::Unknown };
    match tokens.kind(object) {
        TokenKind::Identifier => {}
        TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose | TokenKind::String => {
            return Context::MemberOfValue;
        }
        _ => return Context::Unknown,
    }
    let is_member_itself = object.0 > 0 && tokens.kind(TokenIndex(object.0 - 1)) == TokenKind::Dot;
    if is_member_itself {
        return Context::MemberOfValue;
    }
    Context::MemberOfName(String::from_utf8_lossy(tokens.text(object, source)).into_owned())
}

/// The tokens before a place.
struct TokensBefore<'source> {
    tokens: &'source Tokens,
    source: &'source [u8],
    /// The first token at or after the name being written.
    end: TokenIndex,
}

impl<'source> TokensBefore<'source> {
    fn new(tokens: &'source Tokens, source: &'source [u8], name_start: u32) -> Self {
        let holding = token_at(tokens, name_start);
        let began_before = tokens.range(holding).start < name_start;
        Self { tokens, source, end: TokenIndex(holding.0 + u32::from(began_before)) }
    }

    fn text(&self, token: TokenIndex) -> &'source str {
        std::str::from_utf8(self.tokens.text(token, self.source)).unwrap_or_default()
    }

    /// The last token before the place that is no trivia.
    fn last_token(&self) -> Option<TokenIndex> {
        self.token_before(self.end)
    }

    /// The last token before `token` that is no trivia.
    fn token_before(&self, token: TokenIndex) -> Option<TokenIndex> {
        (0..token.0).rev().map(TokenIndex).find(|&earlier| !self.tokens.kind(earlier).is_trivia())
    }

    /// The bracket around `token`.
    fn open_bracket(&self, token: TokenIndex) -> Option<TokenIndex> {
        let mut closed = 0u32;
        for earlier in (0..token.0).rev().map(TokenIndex) {
            match self.tokens.kind(earlier) {
                TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose => closed += 1,
                TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen if closed == 0 => {
                    return Some(earlier);
                }
                TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen => closed -= 1,
                _ => {}
            }
        }
        None
    }

    /// Whether the `colon` stands behind the pattern or the guard of a `case`, R-046, or the condition of an `if`,
    /// R-275, and no type follows it.
    fn starts_a_statement(&self, colon: TokenIndex) -> bool {
        let around = self.open_bracket(colon);
        // The `let` of a condition goes on with it, and any other declares a name.
        let is_condition = |token| {
            let word = self.token_before(token);
            word.is_some_and(|word| matches!(self.tokens.kind(word), TokenKind::If | TokenKind::And))
        };
        let ends_before = |token| {
            let kind = self.tokens.kind(token);
            matches!(kind, TokenKind::Case | TokenKind::If | TokenKind::Const | TokenKind::Semicolon | TokenKind::Colon)
                || kind == TokenKind::Let && !is_condition(token)
        };
        let nearest = (0..colon.0)
            .rev()
            .map(TokenIndex)
            .take_while(|&earlier| Some(earlier) != around)
            .find(|&earlier| ends_before(earlier) && self.open_bracket(earlier) == around);
        nearest.is_some_and(|nearest| matches!(self.tokens.kind(nearest), TokenKind::Case | TokenKind::If))
    }

    /// Whether the name being written is a declared one: behind `let`, `const` or `scope`, or a parameter's, a field's
    /// or a variant's.
    fn name_is_declared(&self) -> bool {
        let Some(last) = self.last_token() else { return false };
        match self.tokens.kind(last) {
            TokenKind::Let | TokenKind::Const | TokenKind::Scope => true,
            TokenKind::Mut => self.token_before(last).is_some_and(|before| self.tokens.kind(before) == TokenKind::Let),
            TokenKind::Comma | TokenKind::Semicolon | TokenKind::ParenOpen | TokenKind::BraceOpen => {
                self.is_in_declared_list()
            }
            _ => false,
        }
    }

    /// Whether the bracket around the place holds parameters, fields or variants.
    fn is_in_declared_list(&self) -> bool {
        let Some(open) = self.open_bracket(self.end) else { return false };
        let Some(word) = self.token_before(open) else { return false };
        matches!(self.tokens.kind(word), TokenKind::Fn | TokenKind::Struct | TokenKind::Union | TokenKind::Enum)
    }
}

/// A completion while its items are collected.
struct Completing<'database> {
    database: &'database Database,
    file: SourceFile,
    offset: u32,
    /// Where the name being written starts.
    name_start: u32,
    /// The name as far as it is written.
    prefix: String,
    outside: Outside<'database>,
    items: Vec<Item>,
    incomplete: bool,
}

impl Completing<'_> {
    fn items_collect(&mut self, context: &Context) {
        match context {
            Context::Unknown => {}
            Context::ImportPath(written) => self.import_paths_add(written),
            Context::MemberOfName(name) => match self.imported_scope(name) {
                Some(scope) => self.scope_names_add(scope),
                None => self.fields_add(),
            },
            Context::MemberOfValue => self.fields_add(),
            Context::Type => self.types_add(),
            Context::Value => self.values_add(),
            Context::Declaration => self.keywords_add(&["const", "pub"]),
        }
    }

    fn item_add(&mut self, label: &str, kind: ItemKind, rank: Rank, detail: String) {
        self.items.push(Item {
            label: label.to_owned(),
            kind,
            rank,
            detail,
            scope: None,
            text: label.to_owned(),
            import: None,
        });
    }

    fn keywords_add(&mut self, words: &[&str]) {
        for word in words {
            self.item_add(word, ItemKind::Keyword, Rank::Keyword, String::new());
        }
    }

    /// The directories and files under the directory the path `written` names.
    fn import_paths_add(&mut self, written: &str) {
        let directory_end = written.rfind('/').map_or(0, |slash| slash + 1);
        let (directory, name) = written.split_at(directory_end);
        let layout = self.database.layout();
        let own = self.database.path(self.file);
        let outside_paths = (self.outside.paths_list)();
        let held_paths = self.database.files().iter().map(|&held| self.database.path(held));
        let mut segments = BTreeSet::new();
        for path in held_paths.chain(outside_paths.iter().map(PathBuf::as_path)).filter(|&path| path != own) {
            let Some(import) = import_text(layout, path) else { continue };
            let Some(below) = import.strip_prefix(directory) else { continue };
            let segment = below.split_inclusive('/').next().unwrap_or(below);
            if segment.starts_with(name) {
                segments.insert(segment.to_owned());
            }
        }
        for segment in segments {
            let kind = if segment.ends_with('/') { ItemKind::Directory } else { ItemKind::Scope };
            self.item_add(&segment, kind, Rank::OwnFile, String::new());
        }
    }

    /// The scope the file imports as `name`.
    fn imported_scope(&self, name: &str) -> Option<ScopeTarget> {
        let imports = named_declarations(self.database, self.file, Visibility::All).into_iter();
        let import = imports.filter(|named| named.kind == DeclarationKind::Import).find(|named| named.name == name)?;
        query::scope_named(self.database, import.declaration)
    }

    fn scope_names_add(&mut self, scope: ScopeTarget) {
        let scope = match scope {
            ScopeTarget::File(scope) => scope,
            ScopeTarget::Directory(directory) => {
                let scopes = directory_scopes(self.database, directory);
                for entry in &scopes.entries {
                    self.item_add(scopes.name_of(entry), ItemKind::Scope, Rank::OwnFile, String::new());
                }
                return;
            }
        };
        for named in named_declarations(self.database, scope, Visibility::Public) {
            let value = value_described(self.database, self.file, &named);
            self.item_add(&named.name, item_kind(named.kind), Rank::OwnFile, value.detail);
        }
    }

    fn fields_add(&mut self) {
        for member in query::members_at(self.database, self.file, self.offset) {
            let name = query::target_name(self.database, member.target);
            self.item_add(&name, ItemKind::Field, Rank::OwnFile, type_symbol(self.database, member.written));
        }
    }

    fn types_add(&mut self) {
        for scalar in Scalar::ALL {
            self.item_add(scalar.name(), ItemKind::Type, Rank::OwnFile, String::new());
        }
        for (rank, named) in self.file_names() {
            if is_type_or_scope(named.kind) {
                self.item_add(&named.name, item_kind(named.kind), rank, String::new());
            }
        }
        self.outside_names_add(is_type_or_scope);
    }

    /// Everything a value may start with, what gives the wanted type before the rest, R-439.
    fn values_add(&mut self) {
        let checked = query::placeholder_check(self.database, self.file, self.offset);
        self.argument_names_add();
        for local in &checked.locals {
            let is_wanted = checked.wanted.is_some_and(|wanted| self.gives(local.written, wanted));
            let rank = if is_wanted { Rank::WantedType } else { Rank::Local };
            self.item_add(&local.name, ItemKind::Local, rank, type_symbol(self.database, local.written));
        }
        for (rank, named) in self.file_names() {
            let value = value_described(self.database, self.file, &named);
            let is_wanted = checked.wanted.is_some_and(|wanted| match value.given {
                Given::Nothing => false,
                Given::AnyInteger => wanted.as_scalar().is_some_and(Scalar::is_integer),
                Given::Type(written) => self.gives(written, wanted),
            });
            let rank = if is_wanted { Rank::WantedType } else { rank };
            self.item_add(&named.name, item_kind(named.kind), rank, value.detail);
        }
        self.outside_names_add(|_| true);
        self.keywords_add(TokenKind::KEYWORD_TEXTS);
    }

    /// Whether a value of type `written` has the type `wanted`, a `*mut T` where a `*T` is wanted too.
    fn gives(&self, written: Type, wanted: Type) -> bool {
        !wanted.is_error() && (written == wanted || written.narrows_to(self.database, wanted))
    }

    /// `name = ` for the parameters the arguments before the place leave open.
    fn argument_names_add(&mut self) {
        let Some(call) = call_read(self.database, self.file, self.offset) else { return };
        if !call.name_starts_argument {
            return;
        }
        for &function in &call.functions {
            let Some(described) = signature_described(self.database, self.file, function, "") else { continue };
            for parameter in described.parameters.iter().skip(call.arguments_before.len()) {
                let is_given = call.arguments_before.iter().flatten().any(|given| *given == parameter.name);
                if !parameter.name.is_empty() && !is_given {
                    let label = format!("{} = ", parameter.name);
                    self.item_add(&label, ItemKind::Argument, Rank::Argument, parameter.written.clone());
                }
            }
        }
    }

    /// The names the file sees by themselves: its own, then the prelude's public ones.
    fn file_names(&self) -> Vec<(Rank, NamedDeclaration)> {
        let own = named_declarations(self.database, self.file, Visibility::All);
        let mut names: Vec<(Rank, NamedDeclaration)> = own.into_iter().map(|named| (Rank::OwnFile, named)).collect();
        if let Some(prelude) = check::prelude(self.database).filter(|&prelude| prelude != self.file) {
            let public = named_declarations(self.database, prelude, Visibility::Public);
            names.extend(public.into_iter().map(|named| (Rank::Prelude, named)));
        }
        names
    }

    /// The scopes the file does not import and their public names that start as the name being written, R-438. Without
    /// a first letter there are too many to help.
    fn outside_names_add(&mut self, is_kind_wanted: impl Fn(DeclarationKind) -> bool) {
        self.incomplete = true;
        if self.prefix.is_empty() {
            return;
        }
        let is_offered = |name: &str| starts_as(name, &self.prefix);
        let outside = (self.outside.scopes_read)();
        let scopes = public_names_find(self.database, self.file, &outside, is_offered, is_kind_wanted);
        let mut accesses: BTreeMap<usize, Option<ScopeAccess>> = BTreeMap::new();
        for chosen in outside_names_choose(&scopes, &self.prefix) {
            let scope = &scopes[chosen.scope].scope;
            let access = accesses
                .entry(chosen.scope)
                .or_insert_with(|| ScopeAccess::find(self.database, self.file, scope, Some(self.name_start)));
            let Some(access) = access else { continue };
            self.items.extend(match chosen.name {
                Some(name) => Some(access.name_item(name)),
                None => access.scope_item(&scope.stated),
            });
        }
    }

    /// The likeliest first, and each once from each scope that gives it, since a name may have overloads.
    fn items_sort(&mut self) {
        self.items.sort_by_key(|item| item.rank);
        let mut seen = BTreeSet::new();
        self.items.retain(|item| seen.insert((item.scope.clone(), item.text.clone())));
    }
}

// ---------------------------------------------------------------------------------------------------- declarations

#[derive(Clone, Copy, PartialEq, Eq)]
enum Visibility {
    All,
    Public,
}

/// A named declaration of a file.
struct NamedDeclaration {
    name: String,
    declaration: Declaration,
    kind: DeclarationKind,
}

const _: () = assert!(size_of::<NamedDeclaration>() == 32);

/// A file's declarations with a name one can write: no operator, no pattern and no `_`.
fn named_declarations(database: &Database, file: SourceFile, visibility: Visibility) -> Vec<NamedDeclaration> {
    let mut names = Vec::new();
    for entry in scope_entries(database, file) {
        let is_seen = entry.is_public || visibility == Visibility::All;
        if !is_seen || !is_written_name(entry.name) {
            continue;
        }
        for meant in declarations_meant(database, entry.declaration, entry.kind) {
            let name = entry.name.to_owned();
            names.push(NamedDeclaration { name, declaration: meant.declaration, kind: meant.kind });
        }
    }
    names
}

/// What a name means in place of its own declaration.
struct Meant {
    declaration: Declaration,
    kind: DeclarationKind,
}

const _: () = assert!(size_of::<Meant>() == 8);

/// What a declaration of kind `kind` means: itself, but for an alias, which means what it names, R-021. An alias of
/// what no declaration gives stands for it, a scope as an import and a scalar as a type.
fn declarations_meant(database: &Database, declaration: Declaration, kind: DeclarationKind) -> Vec<Meant> {
    let itself = |kind| vec![Meant { declaration, kind }];
    if kind != DeclarationKind::Alias {
        return itself(kind);
    }
    let target = alias_target(database, declaration);
    if target.scope(database).flatten().is_some() {
        return itself(DeclarationKind::Import);
    }
    match target {
        Found::Declarations(named) => {
            named.entries().map(|entry| Meant { declaration: entry.declaration, kind: entry.kind }).collect()
        }
        Found::Scalar(_) | Found::Lanes(_) | Found::TypeOfTypes => itself(DeclarationKind::Type),
        Found::Scope(_) | Found::Mark(_) | Found::Private(_) | Found::Unset(_) | Found::Nothing { .. } => itself(kind),
    }
}

/// Whether `name` is one a person writes, not an operator's symbols, a pattern's nothing or `_`.
pub fn is_written_name(name: &str) -> bool {
    !name.is_empty() && name != "_" && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// What a declaration gives where it is written as a value.
enum Given {
    Nothing,
    Type(Type),
    /// An integer constant without a type of its own.
    AnyInteger,
}

struct ValueDescribed {
    detail: String,
    given: Given,
}

/// What an item says of a declaration; its kind alone where its signature waits for a later phase.
fn value_described(database: &Database, file: SourceFile, named: &NamedDeclaration) -> ValueDescribed {
    let kind_alone = ValueDescribed { detail: named.kind.name().to_owned(), given: Given::Nothing };
    let Ok(signature) = supported(|| database.declaration_signature(named.declaration)) else {
        return kind_alone;
    };
    if let Some(function) = signature.function() {
        let detail = signature_described(database, file, named.declaration, "fn");
        let detail = detail.map_or(String::new(), |described| described.label());
        return ValueDescribed { detail, given: Given::Type(function.result) };
    }
    match &signature.kind {
        SignatureKind::Integer { declared: None, value } => {
            ValueDescribed { detail: value.to_string(), given: Given::AnyInteger }
        }
        SignatureKind::Integer { declared: Some(written), .. }
        | SignatureKind::Float { declared: Some(written), .. } => {
            ValueDescribed { detail: type_symbol(database, *written), given: Given::Type(*written) }
        }
        _ => kind_alone,
    }
}

fn item_kind(kind: DeclarationKind) -> ItemKind {
    match kind {
        DeclarationKind::Constant | DeclarationKind::Alias | DeclarationKind::Tag | DeclarationKind::Clause => {
            ItemKind::Constant
        }
        DeclarationKind::Function => ItemKind::Function,
        DeclarationKind::Type => ItemKind::Type,
        DeclarationKind::Import => ItemKind::Scope,
    }
}

fn is_type_or_scope(kind: DeclarationKind) -> bool {
    matches!(kind, DeclarationKind::Type | DeclarationKind::Import)
}

/// Whether `name` starts with `prefix`, in either case.
fn starts_as(name: &str, prefix: &str) -> bool {
    name.get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

// ----------------------------------------------------------------------------------------------------- other scopes

/// Where another scope comes from, the likeliest first. A binding stands last, whose thousands of names would leave no
/// room for the others.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Origin {
    Project,
    /// The file imports it.
    Imported,
    Std,
    /// Another scope of the toolchain's `lib/`, as the engine is.
    Shipped,
    Binding,
}

impl Origin {
    fn of_file(layout: &Layout, path: &Path, is_imported: bool) -> Self {
        if path.starts_with(layout.library.bindings()) {
            return if is_imported { Self::Imported } else { Self::Binding };
        }
        match layout.library.scope_path(path) {
            None => Self::Project,
            Some(_) if is_imported => Self::Imported,
            Some(_) if layout.library.is_std(path) => Self::Std,
            Some(_) => Self::Shipped,
        }
    }
}

/// A scope with those of its public names that are wanted.
struct FoundScope {
    scope: OutsideScope,
    origin: Origin,
    is_imported: bool,
}

const _: () = assert!(size_of::<FoundScope>() == 80);

/// The scopes other than the file's own and the prelude that an import reaches, by path, each with the public names
/// that `is_name_wanted` and `is_kind_wanted` accept. One without any stands there where its own name is wanted and it
/// has a public name.
fn public_names_find(
    database: &Database,
    file: SourceFile,
    outside: &[Arc<OutsideScope>],
    is_name_wanted: impl Fn(&str) -> bool,
    is_kind_wanted: impl Fn(DeclarationKind) -> bool,
) -> Vec<FoundScope> {
    let layout = database.layout();
    let prelude = check::prelude(database);
    let mut scopes: Vec<FoundScope> = Vec::new();
    for &held in database.files() {
        if held == file || Some(held) == prelude {
            continue;
        }
        let mut names = Vec::new();
        let mut is_empty = true;
        for entry in scope_entries(database, held) {
            if !entry.is_public || !is_name_of_scope(entry.name, entry.kind) {
                continue;
            }
            is_empty = false;
            if !is_name_wanted(entry.name) {
                continue;
            }
            let meant = declarations_meant(database, entry.declaration, entry.kind);
            let wanted = meant.iter().find(|meant| is_kind_wanted(meant.kind));
            names.extend(wanted.map(|meant| OutsideName { name: entry.name.to_owned(), kind: meant.kind }));
        }
        let stated = database.file_head(held).scope_name;
        let path = database.path(held);
        let is_wanted = !names.is_empty() || (!is_empty && is_name_wanted(&stated));
        if is_wanted && import_text(layout, path).is_some() {
            let is_imported = import_of(database, file, held).is_some();
            let origin = Origin::of_file(layout, path, is_imported);
            let scope = OutsideScope { path: path.to_path_buf(), stated, names };
            scopes.push(FoundScope { scope, origin, is_imported });
        }
    }
    for scope in outside {
        let names = scope.names.iter().filter(|named| is_name_wanted(&named.name) && is_kind_wanted(named.kind));
        let names: Vec<OutsideName> = names.cloned().collect();
        let is_wanted = !names.is_empty() || (!scope.names.is_empty() && is_name_wanted(&scope.stated));
        if is_wanted && database.file(&scope.path).is_none() && import_text(layout, &scope.path).is_some() {
            let origin = Origin::of_file(layout, &scope.path, false);
            let scope = OutsideScope { path: scope.path.clone(), stated: scope.stated.clone(), names };
            scopes.push(FoundScope { scope, origin, is_imported: false });
        }
    }
    scopes.sort_by(|left, right| left.scope.path.cmp(&right.scope.path));
    scopes
}

/// A scope by its place among those found, or one of its names.
struct OutsideChoice<'scopes> {
    scope: usize,
    /// `None` for the scope itself.
    name: Option<&'scopes OutsideName>,
}

const _: () = assert!(size_of::<OutsideChoice<'_>>() == 16);

/// How well a name that starts as `prefix` fits, the best first: the whole name, then by where it comes from, then in
/// the case it was written in, then the shorter one, which `prefix` says more of.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct MatchQuality<'name> {
    is_longer: bool,
    origin: Origin,
    differs_in_case: bool,
    length: usize,
    name: &'name str,
}

impl<'name> MatchQuality<'name> {
    fn of_name(name: &'name str, origin: Origin, prefix: &str) -> Self {
        Self { is_longer: name != prefix, origin, differs_in_case: !name.starts_with(prefix), length: name.len(), name }
    }
}

/// The scopes and the names one answer offers for `prefix`, the best match first. The scopes, of which one letter may
/// find a hundred, have a part of the places.
fn outside_names_choose<'scopes>(scopes: &'scopes [FoundScope], prefix: &str) -> Vec<OutsideChoice<'scopes>> {
    let quality = |choice: &OutsideChoice<'scopes>| {
        let found = &scopes[choice.scope];
        let name = choice.name.map_or(found.scope.stated.as_str(), |named| named.name.as_str());
        MatchQuality::of_name(name, found.origin, prefix)
    };
    let mut choices = Vec::new();
    let mut names = Vec::new();
    for (position, found) in scopes.iter().enumerate() {
        if !found.is_imported && starts_as(&found.scope.stated, prefix) {
            choices.push(OutsideChoice { scope: position, name: None });
        }
        names.extend(found.scope.names.iter().map(|name| OutsideChoice { scope: position, name: Some(name) }));
    }
    choices.sort_by_cached_key(quality);
    choices.truncate(OUTSIDE_SCOPES_MAX);
    names.sort_by_cached_key(quality);
    // A function's overloads are one name.
    names.dedup_by_key(|choice| (choice.scope, choice.name.map(|named| &named.name)));
    names.truncate(OUTSIDE_NAMES_MAX - choices.len());
    choices.extend(names);
    choices.sort_by_cached_key(quality);
    choices
}

/// How a file writes the names of another scope.
struct ScopeAccess {
    /// The scope's path as an import writes it.
    path: String,
    /// The name the scope has in the file.
    name: String,
    /// The import that gives it that name, when the file lacks one.
    import: Option<ImportEdit>,
}

impl ScopeAccess {
    /// Of `scope` for a word of `file`, which starts at `replaced` where it may be the scope's own name.
    fn find(database: &Database, file: SourceFile, scope: &OutsideScope, replaced: Option<u32>) -> Option<Self> {
        let path = import_text(database.layout(), &scope.path)?;
        let imported = database.file(&scope.path).and_then(|scope| import_of(database, file, scope));
        if let Some(name) = imported {
            return Some(Self { path, name, import: None });
        }
        let import = import_edit(database, file, &scope.path, &scope.stated, replaced)?;
        Some(Self { path, name: import.name.clone(), import: Some(import) })
    }

    /// The scope itself; `None` where the file has it by a name of its own.
    fn scope_item(&self, stated: &str) -> Option<Item> {
        let import = self.import.clone()?;
        Some(Item {
            label: stated.to_owned(),
            kind: ItemKind::Scope,
            rank: Rank::OutsideScope,
            detail: DeclarationKind::Import.name().to_owned(),
            scope: Some(self.path.clone()),
            text: self.name.clone(),
            import: Some(import),
        })
    }

    fn name_item(&self, named: &OutsideName) -> Item {
        Item {
            label: named.name.clone(),
            kind: item_kind(named.kind),
            rank: Rank::OutsideScope,
            detail: named.kind.name().to_owned(),
            scope: Some(self.path.clone()),
            text: format!("{}.{}", self.name, named.name),
            import: self.import.clone(),
        }
    }
}

/// An edit that makes an unknown name known, R-438.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NameFix {
    /// The path of the scope that has the name, `std/list`.
    pub path: String,
    pub import: Option<ImportEdit>,
    /// What is written in place of the name, `list.push`.
    pub text: String,
}

const _: () = assert!(size_of::<NameFix>() == 104);

/// One edit for each scope that has the unknown `name`, by path.
pub fn name_fixes(database: &Database, file: SourceFile, name: &str, outside: &[Arc<OutsideScope>]) -> Vec<NameFix> {
    let scopes = public_names_find(database, file, outside, |other| other == name, |_| true);
    let mut fixes = Vec::new();
    for FoundScope { scope, .. } in scopes.iter().filter(|found| !found.scope.names.is_empty()) {
        if let Some(access) = ScopeAccess::find(database, file, scope, None) {
            let text = format!("{}.{name}", access.name);
            fixes.push(NameFix { path: access.path, import: access.import, text });
        }
    }
    fixes
}

// -------------------------------------------------------------------------------------------------- signature help

/// The overloads of the call around a place.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CallHelp {
    pub signatures: Vec<SignatureDescribed>,
    /// The first overload with a parameter for the argument being written.
    pub active: usize,
    /// That parameter.
    pub parameter: Option<usize>,
}

/// The call around `offset` of a file. `None` outside every call, and for a function whose signature waits for a later
/// phase.
pub fn call_help(database: &Database, file: SourceFile, offset: u32) -> Option<CallHelp> {
    let _span = harness::probe!("completion.call_help");
    let call = call_read(database, file, offset)?;
    let mut signatures = Vec::new();
    for &function in &call.functions {
        signatures.extend(signature_described(database, file, function, &call.name));
    }
    let filled: Vec<Option<usize>> =
        signatures.iter().map(|signature| parameter_filled(&call, &signature.parameters)).collect();
    let active = filled.iter().position(Option::is_some).unwrap_or(0);
    let parameter = *filled.get(active)?;
    Some(CallHelp { signatures, active, parameter })
}

/// A call whose parentheses hold a place.
struct Call {
    /// The function's name as written, without its scope.
    name: String,
    /// The functions that name means, in source order.
    functions: Vec<Declaration>,
    /// The arguments before the one being written, each with the name it is given by.
    arguments_before: Vec<Option<String>>,
    /// The name the argument being written is given by.
    argument_name: Option<String>,
    /// Whether the name at the place is the argument's first token.
    name_starts_argument: bool,
}

/// The innermost call around `offset`, read from the tokens before it.
fn call_read(database: &Database, file: SourceFile, offset: u32) -> Option<Call> {
    let source = database.text(file).bytes();
    let name_start = NameGap::at(source, offset)?.before.len() as u32;
    database.syntax_tree(file, |tree| {
        let before = TokensBefore::new(&tree.tokens, source, name_start);
        let open = call_parenthesis(&before)?;
        let callee = before.token_before(open).filter(|&name| tree.tokens.kind(name) == TokenKind::Identifier)?;
        let starts = argument_starts(&before, open);
        let (&written, earlier) = starts.split_last()?;
        Some(Call {
            name: before.text(callee).to_owned(),
            functions: callee_functions(database, file, &before, callee)?,
            arguments_before: earlier.iter().map(|&start| argument_name(&before, start)).collect(),
            argument_name: argument_name(&before, written),
            name_starts_argument: written == before.end,
        })
    })
}

/// The parenthesis around the place, through the indices and literals inside it but not out of a block.
fn call_parenthesis(before: &TokensBefore<'_>) -> Option<TokenIndex> {
    let mut open = before.open_bracket(before.end)?;
    while before.tokens.kind(open) != TokenKind::ParenOpen {
        let is_block = before.tokens.kind(open) == TokenKind::BraceOpen
            && before.token_before(open).is_none_or(|word| before.tokens.kind(word) != TokenKind::Dot);
        if is_block {
            return None;
        }
        open = before.open_bracket(open)?;
    }
    Some(open)
}

/// The first token of each argument from the parenthesis `open` to the place, the one being written last.
fn argument_starts(before: &TokensBefore<'_>, open: TokenIndex) -> Vec<TokenIndex> {
    let first_after = |token: TokenIndex| before.tokens.significant(TokenIndex(token.0 + 1)).min(before.end);
    let mut starts = vec![first_after(open)];
    let mut depth = 0u32;
    for token in (open.0 + 1..before.end.0).map(TokenIndex) {
        match before.tokens.kind(token) {
            TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen => depth += 1,
            TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose => depth = depth.saturating_sub(1),
            TokenKind::Comma if depth == 0 => starts.push(first_after(token)),
            _ => {}
        }
    }
    starts
}

/// The name before the `=` of an argument written `name = value`.
fn argument_name(before: &TokensBefore<'_>, start: TokenIndex) -> Option<String> {
    if start >= before.end || before.tokens.kind(start) != TokenKind::Identifier {
        return None;
    }
    let after = before.tokens.significant(TokenIndex(start.0 + 1));
    (before.text(after) == "=").then(|| before.text(start).to_owned())
}

/// The functions the name `callee` means: an imported scope's behind its `.`, else the file's own or the prelude's.
fn callee_functions(
    database: &Database,
    file: SourceFile,
    before: &TokensBefore<'_>,
    callee: TokenIndex,
) -> Option<Vec<Declaration>> {
    let name = before.text(callee);
    let dot = before.token_before(callee).filter(|&dot| before.tokens.kind(dot) == TokenKind::Dot);
    let functions = match dot {
        Some(dot) => {
            let object = before.token_before(dot)?;
            let imports = named_declarations(database, file, Visibility::All).into_iter();
            let import = imports
                .filter(|named| named.kind == DeclarationKind::Import)
                .find(|named| named.name == before.text(object))?;
            let ScopeTarget::File(scope) = query::scope_named(database, import.declaration)? else { return None };
            functions_named(database, scope, Visibility::Public, name)
        }
        None => {
            let own = functions_named(database, file, Visibility::All, name);
            if own.is_empty() {
                functions_named(database, check::prelude(database)?, Visibility::Public, name)
            } else {
                own
            }
        }
    };
    (!functions.is_empty()).then_some(functions)
}

fn functions_named(database: &Database, scope: SourceFile, visibility: Visibility, name: &str) -> Vec<Declaration> {
    let named = named_declarations(database, scope, visibility).into_iter();
    let functions = named.filter(|named| named.kind == DeclarationKind::Function && named.name == name);
    functions.map(|named| named.declaration).collect()
}

/// The parameter the argument being written fills: the one it names, else the one at its position.
fn parameter_filled(call: &Call, parameters: &[ParameterDescribed]) -> Option<usize> {
    if let Some(name) = &call.argument_name {
        return parameters.iter().position(|parameter| parameter.name == *name);
    }
    let position = call.arguments_before.len();
    (position < parameters.len()).then_some(position)
}

/// A function's signature as an editor shows it, its types as the asking file writes them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SignatureDescribed {
    pub name: String,
    pub parameters: Vec<ParameterDescribed>,
    pub result: String,
    /// The function's `///` text.
    pub documentation: String,
}

const _: () = assert!(size_of::<SignatureDescribed>() == 96);

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ParameterDescribed {
    /// Empty for one without a name.
    pub name: String,
    /// Its type.
    pub written: String,
}

const _: () = assert!(size_of::<ParameterDescribed>() == 48);

impl ParameterDescribed {
    /// `value: u32`, or the type alone without a name.
    pub fn label(&self) -> String {
        if self.name.is_empty() {
            return self.written.clone();
        }
        format!("{}: {}", self.name, self.written)
    }
}

impl SignatureDescribed {
    /// `pick(value: u32) -> u32`.
    pub fn label(&self) -> String {
        let parameters: Vec<String> = self.parameters.iter().map(ParameterDescribed::label).collect();
        format!("{}({}) -> {}", self.name, parameters.join(", "), self.result)
    }
}

/// The signature of `function` under `name`; `None` where it waits for a later phase.
fn signature_described(
    database: &Database,
    file: SourceFile,
    function: Declaration,
    name: &str,
) -> Option<SignatureDescribed> {
    let signature = supported(|| database.declaration_signature(function)).ok()?;
    let type_arguments = &signature.type_arguments;
    // A part the checker does not read yet, or one in error, would make the whole a guess.
    if !signature.diagnostics.is_empty() {
        return None;
    }
    let names = &signature.parameters;
    let signature = signature.function()?;
    if signature.parameters.iter().chain([&signature.result]).any(|written| written.is_error()) {
        return None;
    }
    let written_of = |written: Type| {
        check::declared_parameters_named(database, type_spelled(database, file, written).text, function)
    };
    let mut parameters = Vec::with_capacity(signature.parameters.len());
    for (&name, &parameter) in signature.names.iter().zip(&signature.parameters) {
        let written = written_of(parameter);
        parameters.push(ParameterDescribed { name: name_text(database, name).to_owned(), written });
    }
    // Each `T: type` in its place, which the ones before it have filled up to it.
    for argument in type_arguments {
        let name = name_text(database, names[argument.parameter as usize].name).to_owned();
        parameters.insert(argument.position as usize, ParameterDescribed { name, written: "type".to_owned() });
    }
    let start = database.declaration_start(function);
    let documentation =
        start.map_or(String::new(), |start| documentation_above(database, function.file(database), start));
    Some(SignatureDescribed { name: name.to_owned(), parameters, result: written_of(signature.result), documentation })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::tokens_scan;

    /// The context at the `|` of a text.
    fn context_at(marked: &str) -> Context {
        let offset = marked.find('|').expect("the place is marked");
        let source = marked.replace('|', "");
        let name = NameGap::at(source.as_bytes(), offset as u32).expect("the place is in the text");
        context_read(&tokens_scan(source.as_bytes()), source.as_bytes(), offset as u32, name.before.len() as u32)
    }

    #[test]
    fn the_tokens_before_a_place_tell_what_goes_there() {
        let member = |name: &str| Context::MemberOfName(name.to_owned());
        let import = |path: &str| Context::ImportPath(path.to_owned());
        for (marked, expected) in [
            ("|", Context::Declaration),
            ("scope main;\n\nco|", Context::Declaration),
            ("const f := fn() {\n    |", Context::Value),
            ("const f := fn() {\n    let a := 1;\n    re|", Context::Value),
            ("const f := fn() {\n    let na|", Context::Unknown),
            ("const f := fn() {\n    let mut na|", Context::Unknown),
            ("const f := fn() {\n    let name: u|", Context::Type),
            ("const f := fn(na|", Context::Unknown),
            ("const f := fn(name: u8, ot|", Context::Unknown),
            ("const f := fn(name: |", Context::Type),
            ("const f := fn() {\n    switch a { case .b(c), .d: |", Context::Value),
            ("const f := fn() {\n    switch a { case .b(c) if c in (1, 2): |", Context::Value),
            ("const f := fn() {\n    switch a { case 1: let b: |", Context::Type),
            ("const f := fn() -> |", Context::Type),
            ("const S := struct { a: u8; b|", Context::Unknown),
            ("const f := fn() {\n    io.|", member("io")),
            ("const f := fn() {\n    io.pri|", member("io")),
            ("const f := fn() {\n    a.b.|", Context::MemberOfValue),
            ("const f := fn() {\n    g(1).|", Context::MemberOfValue),
            ("const f := fn() {\n    g(.|", Context::Unknown),
            ("const f := fn() {\n    12|", Context::Unknown),
            ("const f := fn() {\n    \"a|\"", Context::Unknown),
            ("// a|", Context::Unknown),
            ("const io := scope \"std/i|\";", import("std/i")),
            ("const io := scope \"std/i|", import("std/i")),
            ("const io := scope \"|", import("")),
        ] {
            assert_eq!(context_at(marked), expected, "{marked:?}");
        }
    }

    #[test]
    fn a_written_name_is_no_operator_and_not_a_blank() {
        for (name, is_written) in [("take", true), ("a_1", true), ("", false), ("_", false), ("_ + _", false)] {
            assert_eq!(is_written_name(name), is_written, "{name:?}");
        }
    }

    #[test]
    fn the_outline_of_a_scope_gives_the_public_names_that_its_tree_does() {
        let patterns = "scope a;\npub const .{ b, c as d } := scope \"e\";\npub const .{ f } := g.h;\nconst i := 1;\n\
                        pub const j := scope \"k\";\npub const l.m := fn() { };\npub const n := l;";
        for source in
            [include_str!("../../../lib/language/core.nl"), include_str!("../../../lib/std/meta.nl"), patterns]
        {
            let path = Path::new("/project/a.nl");
            let outline = outline_read(source.as_bytes()).expect("the file has an outline");
            let scope = OutsideScope::of_outline(path, source.as_bytes(), &outline);
            assert!(!scope.names.is_empty());
            assert_eq!(scope, OutsideScope::read(path, source.as_bytes().to_vec()));
        }
    }
}
