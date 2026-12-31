//! What an editor shows of a checked program: a declaration described where its name stands, R-439, the inlay hints of a
//! range, R-437, a type as a file would write it, and the import that makes a scope's names writable there, R-438. Each
//! is read from the queries behind `query.rs`, so it says what `nya query` says.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::ops::Range;
use std::path::Path;

use crate::check::{self, Implementation, NameWriting, SignatureKind, Type, TypeKey};
use crate::completion::is_written_name;
use crate::database::{
    Database, Declaration, DeclarationKind, DeclarationSyntax, Instance, ScopeTarget, SourceFile, declaration_name,
    declarations_within, name_text, scope_entries,
};
use crate::lang::character_written;
use crate::layout::LayoutKind;
use crate::loader::import_text;
use crate::query::{self, DeclarationNames, Holder, Location, Name, Target};
use crate::syntax::{NodeIndex, NodeKind, SyntaxTree, TokenIndex, TokenKind, Tokens, name_joined, stem_is_identifier};

// ------------------------------------------------------------------------------------------------------------- hover

/// What stands at a place, as a hover shows it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Description {
    /// The declaration as written, a function's without its body, or a name or an expression with its type.
    pub code: String,
    /// The text of the declaration's `///` comments.
    pub documentation: String,
    /// A constant's value, a type's size and alignment, and where the declaration stands.
    pub facts: Vec<String>,
    /// The bytes described.
    pub location: Location,
}

/// The lines of a declaration a hover shows before it is cut.
const CODE_LINES_MAX: usize = 40;

/// Describes the name at `offset` of a file, or the type of the innermost expression there.
pub fn describe(database: &Database, file: SourceFile, offset: u32) -> Option<Description> {
    let _span = harness::probe!("editor.describe");
    let Some(named) = query::name_at(database, file, offset) else {
        let typed = query::type_at(database, file, offset)?;
        return Some(plain(query::type_answer_text(database, &typed), typed.location));
    };
    match named.target {
        Target::Declaration(declaration) => describe_declaration(database, declaration, named.location),
        Target::Field { .. } => {
            let code = named_with_type(database, file, offset, named.target)?;
            let declared = query::definition(database, named.target)?;
            Some(Description {
                code,
                documentation: documentation_above(database, declared.file, declared.start),
                facts: vec![declared_at(database, declared)],
                location: named.location,
            })
        }
        Target::Local { .. } => Some(plain(named_with_type(database, file, offset, named.target)?, named.location)),
        Target::Scope(scope) => Some(Description {
            code: format!("scope {}", database.scope_path(scope)),
            documentation: file_documentation(database, scope),
            facts: vec![shown_path(database, scope)],
            location: named.location,
        }),
    }
}

fn plain(code: String, location: Location) -> Description {
    Description { code, documentation: String::new(), facts: Vec::new(), location }
}

/// `name: type` of the field or local at a place.
fn named_with_type(database: &Database, file: SourceFile, offset: u32, target: Target) -> Option<String> {
    let typed = query::type_at(database, file, offset)?;
    Some(format!("{}: {}", query::target_name(database, target), query::type_answer_text(database, &typed)))
}

fn describe_declaration(database: &Database, declaration: Declaration, location: Location) -> Option<Description> {
    let mut facts = Vec::new();
    let signature = database.declaration_signature(declaration);
    match &signature.kind {
        SignatureKind::Integer { value, .. } => facts.push(format!("value {value}")),
        SignatureKind::Float { literal, .. } => facts.push(format!("value {}", name_text(database, *literal))),
        SignatureKind::Character(character) => facts.push(format!("value {}", character_written(*character))),
        // A generic type has no size: its instances have.
        SignatureKind::Struct(_)
        | SignatureKind::Union(_)
        | SignatureKind::Enum(_)
        | SignatureKind::CUnion(_)
        | SignatureKind::Distinct { .. }
            if signature.parameters.is_empty() =>
        {
            let layout = database.type_layout(Type::named(database, declaration));
            if !matches!(layout.kind, LayoutKind::Cyclic | LayoutKind::TooLarge) {
                facts.push(format!("size {}, alignment {}", layout.size, layout.align));
            }
        }
        _ => {}
    }
    let scope = declaration.file(database);
    if scope.is_instance() {
        facts.push(format!("in `{}`", check::scope_name_shown(database, scope)));
    }
    facts.push(declared_at(database, query::definition(database, Target::Declaration(declaration))?));
    Some(Description {
        code: declaration_code(&*database.signature_syntax(declaration)?),
        documentation: documentation_above(
            database,
            declaration.file(database),
            database.declaration_start(declaration)?,
        ),
        facts,
        location,
    })
}

/// A declaration without its body, its `;` and the padding of its names, cut past `CODE_LINES_MAX`.
fn declaration_code(syntax: &DeclarationSyntax) -> String {
    let tokens = &syntax.tree.tokens;
    let end = tokens.range(TokenIndex(tokens.count())).end;
    let source = String::from_utf8_lossy(tokens.text_between(0..end, &syntax.source));
    let source = source.trim_end().trim_end_matches(';').trim_end();
    if source.lines().count() <= CODE_LINES_MAX {
        return source.to_owned();
    }
    let mut code: String = source.split_inclusive('\n').take(CODE_LINES_MAX).collect();
    code.push_str("...");
    code
}

fn declared_at(database: &Database, declared: Location) -> String {
    format!("declared at {}", shown_place(database, declared))
}

/// A place as messages name it, `main.nl:8:11`.
pub(crate) struct ShownPlace {
    path: String,
    position: crate::diagnostic::Position,
}

impl std::fmt::Display for ShownPlace {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}:{}:{}", self.path, self.position.line, self.position.column)
    }
}

pub(crate) fn shown_place(database: &Database, place: Location) -> ShownPlace {
    let lines = crate::diagnostic::LineIndex::new(database.text(place.file).bytes());
    ShownPlace { path: shown_path(database, place.file), position: lines.position(place.start) }
}

/// A file's path from the project, or whole for one outside it.
fn shown_path(database: &Database, file: SourceFile) -> String {
    let path = database.path(file);
    path.strip_prefix(&database.layout().project).unwrap_or(path).display().to_string()
}

/// The text of the `///` comments right above the token at `start` of a file.
pub fn documentation_above(database: &Database, file: SourceFile, start: u32) -> String {
    let text = database.text(file).bytes();
    database.syntax_tree(file, |tree| {
        let token = token_at(&tree.tokens, start);
        let above = (0..token.0).rev().map(TokenIndex);
        let trivia = above.take_while(|&token| tree.tokens.kind(token).is_trivia());
        let mut comments: Vec<TokenIndex> =
            trivia.filter(|&token| tree.tokens.kind(token) == TokenKind::DocComment).collect();
        comments.reverse();
        comments_text(&tree.tokens, text, &comments)
    })
}

/// The text of a file's `//!` comments.
fn file_documentation(database: &Database, file: SourceFile) -> String {
    let text = database.text(file).bytes();
    database.syntax_tree(file, |tree| {
        let first = (0..tree.tokens.count()).map(TokenIndex).take_while(|&token| tree.tokens.kind(token).is_trivia());
        let comments: Vec<TokenIndex> =
            first.filter(|&token| tree.tokens.kind(token) == TokenKind::FileComment).collect();
        comments_text(&tree.tokens, text, &comments)
    })
}

fn comments_text(tokens: &Tokens, source: &[u8], comments: &[TokenIndex]) -> String {
    let mut text = String::new();
    for &comment in comments {
        let line = String::from_utf8_lossy(tokens.text(comment, source));
        let line = line.trim_start_matches('/').trim_start_matches('!');
        // The writes to a `String` cannot fail.
        let _ = writeln!(text, "{}", line.strip_prefix(' ').unwrap_or(line).trim_end());
    }
    text.trim_end().to_owned()
}

/// The token that holds the byte `at`.
pub(crate) fn token_at(tokens: &Tokens, at: u32) -> TokenIndex {
    let after = tokens.starts.partition_point(|&start| start <= at);
    TokenIndex(after.saturating_sub(1) as u32)
}

// ------------------------------------------------------------------------------------------------------------- names

/// How a file would write a declaration's name.
pub enum Written {
    /// By its own name or through an import the file has, `shapes.Box`.
    Here(String),
    /// Through an import it lacks.
    Through(ImportEdit, String),
    /// Not at all: the declaration is private to another file, or its scope has no path this file could write.
    Nowhere,
}

/// How `file` would write the name of `declaration`.
pub fn declaration_written(database: &Database, file: SourceFile, declaration: Declaration) -> Written {
    let name = declaration_name(database, declaration);
    let scope = declaration.file(database);
    if scope == file {
        return Written::Here(name.to_owned());
    }
    if !is_public(database, declaration) {
        return Written::Nowhere;
    }
    if check::prelude(database) == Some(scope) && !declares(database, file, name) {
        return Written::Here(name.to_owned());
    }
    if let Some(import) = import_of(database, file, scope) {
        return Written::Here(format!("{import}.{name}"));
    }
    // An import without arguments names another scope.
    if scope.is_instance() {
        return Written::Nowhere;
    }
    match import_edit(database, file, database.path(scope), &database.file_head(scope).scope_name, None) {
        Some(import) => {
            let written = format!("{}.{name}", import.name);
            Written::Through(import, written)
        }
        None => Written::Nowhere,
    }
}

pub(crate) fn is_public(database: &Database, declaration: Declaration) -> bool {
    let entries = scope_entries(database, declaration.file(database));
    entries.iter().any(|entry| entry.declaration == declaration && entry.is_public)
}

fn declares(database: &Database, file: SourceFile, name: &str) -> bool {
    scope_entries(database, file).iter().any(|entry| entry.name == name)
}

/// The name under which `file` imports the scope of `imported`.
pub fn import_of(database: &Database, file: SourceFile, imported: SourceFile) -> Option<String> {
    let entries = scope_entries(database, file).into_iter();
    let mut imports = entries.filter(|entry| entry.kind == DeclarationKind::Import);
    let import = imports.find(|import| {
        let signature = database.declaration_signature(import.declaration);
        signature.kind == SignatureKind::Import(Some(ScopeTarget::File(imported)))
    });
    import.map(|import| import.name.to_owned())
}

/// An import a file lacks: the name it takes there and the text to insert.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ImportEdit {
    pub name: String,
    pub at: u32,
    pub text: String,
}

const _: () = assert!(size_of::<ImportEdit>() == 56);

/// The import of the scope at `path`, whose scope line states `stated`, for `file`: by path among the imports at the
/// file's top or under its scope line. `None` for a path no import names and for a scope each of whose names the file
/// uses already; the word that starts at `replaced`, which the edit goes with, is no such use.
pub fn import_edit(
    database: &Database,
    file: SourceFile,
    path: &Path,
    stated: &str,
    replaced: Option<u32>,
) -> Option<ImportEdit> {
    let import = import_text(database.layout(), path)?;
    let source = database.text(file).bytes();
    database.syntax_tree(file, |tree| {
        let is_taken =
            |name: &str| name_used(tree, source, name, replaced) || check::is_name_of_every_file(database, file, name);
        let name = import_name(&import, stated, is_taken)?;
        let line = format!("const {name} := scope \"{import}\";");
        let imports = imports_at_top(tree, source);
        if let Some(before) = imports.iter().rfind(|other| other.path < import) {
            let at = comments_end(&tree.tokens, source, before.bytes.end);
            return Some(ImportEdit { name, at, text: format!("\n{line}") });
        }
        if let Some(first) = imports.first() {
            let at = comments_start(&tree.tokens, source, first.bytes.start);
            return Some(ImportEdit { name, at, text: format!("{line}\n") });
        }
        let scope_line = tree.children(SyntaxTree::ROOT).find(|&node| tree.kind(node) == NodeKind::ScopeLine)?;
        let at = comments_end(&tree.tokens, source, tree.byte_range(scope_line).end);
        Some(ImportEdit { name, at, text: format!("\n\n{line}") })
    })
}

/// The end of the comment that follows what ends at `end` on its line, else `end`.
fn comments_end(tokens: &Tokens, source: &[u8], end: u32) -> u32 {
    let mut after = token_at(tokens, end);
    let is_space = tokens.kind(after) == TokenKind::Whitespace;
    if is_space && !tokens.text(after, source).contains(&b'\n') {
        after = TokenIndex(after.0 + 1);
    }
    match tokens.kind(after) {
        TokenKind::Comment | TokenKind::DocComment => tokens.range(after).end,
        _ => end,
    }
}

/// The start of the comments that stand right above what starts at `start`, a line each, else `start`.
fn comments_start(tokens: &Tokens, source: &[u8], start: u32) -> u32 {
    let lines_between = |space: TokenIndex| tokens.text(space, source).iter().filter(|&&byte| byte == b'\n').count();
    let mut comments_start = start;
    let mut below = token_at(tokens, start).0;
    while below >= 2 {
        let (comment, space) = (TokenIndex(below - 2), TokenIndex(below - 1));
        let is_above = tokens.kind(space) == TokenKind::Whitespace && lines_between(space) == 1;
        if !is_above || !matches!(tokens.kind(comment), TokenKind::Comment | TokenKind::DocComment) {
            break;
        }
        // One that follows something on its line belongs to that.
        let starts_line = comment.0 == 0 || lines_between(TokenIndex(comment.0 - 1)) > 0;
        if !starts_line {
            break;
        }
        comments_start = tokens.range(comment).start;
        below = comment.0;
    }
    comments_start
}

/// An import's declaration at the top of a file.
struct TopImport {
    path: String,
    bytes: Range<u32>,
}

const _: () = assert!(size_of::<TopImport>() == 32);

/// The imports that stand before every other declaration.
fn imports_at_top(tree: &SyntaxTree, source: &[u8]) -> Vec<TopImport> {
    let declarations = tree.children(SyntaxTree::ROOT).filter(|&node| tree.kind(node) != NodeKind::ScopeLine);
    let mut imports = Vec::new();
    for declaration in declarations {
        let Some(path) = import_path(tree, source, declaration) else { break };
        imports.push(TopImport { path, bytes: tree.byte_range(declaration) });
    }
    imports
}

/// The path a declaration imports, when it is an import.
fn import_path(tree: &SyntaxTree, source: &[u8], declaration: NodeIndex) -> Option<String> {
    if tree.kind(declaration) != NodeKind::Declaration {
        return None;
    }
    let value = tree.slot(declaration, 2).filter(|&value| tree.kind(value) == NodeKind::ScopeImport)?;
    let path = tree.slot(value, 0)?;
    let text = String::from_utf8_lossy(tree.tokens.text(tree.main_token(path), source));
    Some(text.trim_matches('"').to_owned())
}

/// The name the scope states, R-238, or its path's last where it states none, with its directories' before it as long
/// as the file cannot declare that name. A directory whose name makes no identifier, `my-game`, is left out.
fn import_name(import: &str, stated: &str, is_taken: impl Fn(&str) -> bool) -> Option<String> {
    let mut segments = import.rsplit('/');
    let last = segments.next()?;
    let mut name = if stated.is_empty() { last } else { stated }.to_owned();
    let mut is_identifier = stem_is_identifier(&name);
    for directory in segments {
        if is_identifier && !is_taken(&name) {
            break;
        }
        let longer = format!("{directory}_{name}");
        if stem_is_identifier(&longer) {
            name = longer;
            is_identifier = true;
        }
    }
    (is_identifier && !is_taken(&name)).then_some(name)
}

/// Whether the file writes `name` other than after a `.` and at `replaced`: a constant of that name would clash with it
/// or change it.
fn name_used(tree: &SyntaxTree, source: &[u8], name: &str, replaced: Option<u32>) -> bool {
    let mut after_dot = false;
    for index in (0..tree.tokens.count()).map(TokenIndex) {
        let kind = tree.tokens.kind(index);
        if kind.is_trivia() {
            continue;
        }
        let is_name = kind == TokenKind::Identifier && tree.tokens.text(index, source) == name.as_bytes();
        if is_name && !after_dot && replaced != Some(tree.tokens.range(index).start) {
            return true;
        }
        after_dot = kind == TokenKind::Dot;
    }
    false
}

// ------------------------------------------------------------------------------------------------------------- hints

/// The kinds of hints to give.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HintKinds {
    pub types: bool,
    pub arguments: bool,
}

/// A hint at a byte of the file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Hint {
    pub at: u32,
    pub shown: HintShown,
}

const _: () = assert!(size_of::<Hint>() == 112);

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum HintShown {
    /// The type of the name before it.
    Type {
        text: String,
        /// Where the declared type it names stands.
        declared: Option<Location>,
        edit: Option<TypeEdit>,
    },
    /// The name of the parameter the argument after it fills.
    Argument(String),
}

/// The edit that writes a hint's type: `text` in place of the `:=`'s bytes, and the imports the type needs.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TypeEdit {
    pub replaced: [u32; 2],
    pub text: String,
    pub imports: Vec<ImportEdit>,
}

/// The hints that stand in `range` of a file, by position. A declaration whose check stops at a later phase gives the
/// hints of what was checked before.
pub fn hints(database: &Database, file: SourceFile, range: [u32; 2], kinds: HintKinds) -> Vec<Hint> {
    let _span = harness::probe!("editor.hints");
    if check::file_broken(database, file) {
        return Vec::new();
    }
    let mut hints = Vec::new();
    for placed in declarations_within(database, file, range) {
        if placed.kind != DeclarationKind::Function {
            continue;
        }
        let Some(syntax) = database.declaration_syntax(placed.declaration) else { continue };
        let hinted = Hinted {
            database,
            holder: Holder { declaration: placed.declaration, file, start: placed.start },
            names: &database.declaration_names(placed.declaration),
            tree: &syntax.tree,
            source: &syntax.source,
        };
        if kinds.types {
            hinted.types(&mut hints);
        }
        if kinds.arguments {
            hinted.arguments(&mut hints);
        }
    }
    hints.retain(|hint| (range[0]..=range[1]).contains(&hint.at));
    hints.sort_by_key(|hint| hint.at);
    harness::counter!("editor.hints", hints.len() as u64);
    hints
}

// --------------------------------------------------------------------------------------------------- user operators

/// The bytes of each symbol in `range` of a file that stands for an operator whose declaration has a body, by position,
/// R-007. The machine's operators are left out, and a word like `and`, both of which the grammar colours.
pub fn user_operators(database: &Database, file: SourceFile, range: [u32; 2]) -> Vec<[u32; 2]> {
    let _span = harness::probe!("editor.user_operators");
    if check::file_broken(database, file) {
        return Vec::new();
    }
    let text = database.text(file).bytes();
    let summary = database.file_summary(file);
    let first = summary.declaration_at(range[0]).unwrap_or(0);
    let mut operators = Vec::new();
    for (&declaration, entry) in summary.declarations.iter().zip(&summary.entries).skip(first) {
        if entry.start >= range[1] {
            break;
        }
        let names = database.declaration_names(declaration);
        for name in names.names.iter().filter(|name| !name.declares) {
            let Target::Declaration(used) = name.target else { continue };
            let [start, end] = [entry.start + name.start, entry.start + name.end];
            let written = name_joined(&text[start as usize..end as usize]);
            let is_symbol = !str::from_utf8(&written).is_ok_and(is_written_name);
            if is_symbol && is_operator_with_body(database, used) {
                operators.push([start, end]);
            }
        }
    }
    operators.retain(|&[start, end]| start < range[1] && end > range[0]);
    operators.sort_unstable();
    operators
}

/// Whether a declaration that a symbol names is a function with a body, and no conversion, whose `.(` is no operator.
fn is_operator_with_body(database: &Database, declaration: Declaration) -> bool {
    let signature = database.declaration_signature(declaration);
    if let SignatureKind::Operator(operator) = &signature.kind
        && name_text(database, operator.operator).is_empty()
    {
        return false;
    }
    signature.function().is_some_and(|function| function.implementation == Implementation::Body)
}

// ------------------------------------------------------------------------------------------------- a function's hints

/// A function whose hints are made.
struct Hinted<'hinted> {
    database: &'hinted Database,
    holder: Holder,
    names: &'hinted DeclarationNames,
    tree: &'hinted SyntaxTree,
    source: &'hinted [u8],
}

impl Hinted<'_> {
    fn nodes(&self, kind: NodeKind) -> impl Iterator<Item = NodeIndex> {
        (0..self.tree.count()).map(NodeIndex).filter(move |&node| self.tree.kind(node) == kind)
    }

    /// The name recorded at exactly `bytes`; the names stand by start, the longer first.
    fn name_of(&self, bytes: &Range<u32>) -> Option<&Name> {
        let names = &self.names.names;
        let at = names.partition_point(|name| (name.start, Reverse(name.end)) < (bytes.start, Reverse(bytes.end)));
        names.get(at).filter(|name| (name.start..name.end) == *bytes)
    }

    /// The type recorded at exactly `bytes`, in the order of the names.
    fn type_of(&self, bytes: &Range<u32>) -> Option<Type> {
        let types = &self.names.types;
        let at = types.partition_point(|typed| (typed.start, Reverse(typed.end)) < (bytes.start, Reverse(bytes.end)));
        types.get(at).filter(|typed| (typed.start..typed.end) == *bytes).map(|typed| typed.written)
    }

    /// The nodes of a kind by the first byte of their first child, the name each declares.
    fn nodes_by_name(&self, kind: NodeKind) -> BTreeMap<u32, NodeIndex> {
        let named = self.nodes(kind).filter_map(|node| Some((self.tree.slot(node, 0)?, node)));
        named.map(|(name, node)| (self.tree.byte_range(name).start, node)).collect()
    }

    fn token_text(&self, token: TokenIndex) -> &str {
        std::str::from_utf8(self.tree.tokens.text(token, self.source)).unwrap_or_default()
    }

    /// The type after each local's name whose type is not written there.
    fn types(&self, hints: &mut Vec<Hint>) {
        let parameters = self.nodes_by_name(NodeKind::Parameter);
        let declarations = self.nodes_by_name(NodeKind::Declaration);
        for name in &self.names.names {
            let bytes = name.start..name.end;
            let is_local = matches!(name.target, Target::Local { .. });
            if !name.declares || !is_local || parameters.contains_key(&bytes.start) {
                continue;
            }
            let Some(written) = self.type_of(&bytes) else { continue };
            let named_whole = |name: NodeIndex| self.tree.byte_range(name) == bytes;
            let bound = declarations.get(&bytes.start).copied();
            let bound = bound.filter(|&node| self.tree.slot(node, 0).is_some_and(named_whole));
            if bound.is_some_and(|bound| self.names_its_type(bound)) {
                continue;
            }
            hints.push(self.type_hint(&bytes, written, bound));
        }
    }

    /// Whether a `let` says its type itself, beside its name or in its value.
    fn names_its_type(&self, bound: NodeIndex) -> bool {
        if self.tree.slot(bound, 1).is_some() {
            return true;
        }
        let Some(mut value) = self.tree.slot(bound, 2) else { return false };
        while let (NodeKind::Paren, Some(inner)) = (self.tree.kind(value), self.tree.slot(value, 0)) {
            value = inner;
        }
        match self.tree.kind(value) {
            NodeKind::Convert | NodeKind::Boolean | NodeKind::String => true,
            NodeKind::Literal => self.tree.slot(value, 0).is_some(),
            _ => false,
        }
    }

    fn type_hint(&self, name: &Range<u32>, written: Type, bound: Option<NodeIndex>) -> Hint {
        let spelled = type_spelled(self.database, self.holder.file, written);
        let declared = declared_in(self.database, written)
            .and_then(|declaration| query::definition(self.database, Target::Declaration(declaration)));
        let assigned = bound.and_then(|_| self.define_after(name.end));
        let edit = assigned.filter(|_| spelled.writable).map(|assigned| TypeEdit {
            replaced: [self.holder.start + name.end, self.holder.start + assigned.end],
            text: format!(": {} =", spelled.text),
            imports: spelled.imports,
        });
        let shown = HintShown::Type { text: spelled.text, declared, edit };
        Hint { at: self.holder.start + name.end, shown }
    }

    /// The `:=` that follows the byte `at`.
    fn define_after(&self, at: u32) -> Option<Range<u32>> {
        let tokens = &self.tree.tokens;
        let next = tokens.significant(token_at(tokens, at));
        (tokens.kind(next) == TokenKind::ColonEqual).then(|| tokens.range(next))
    }

    /// The parameter's name before each argument that does not say it.
    fn arguments(&self, hints: &mut Vec<Hint>) {
        for call in self.nodes(NodeKind::Call) {
            let (Some(callee), Some(list)) = (self.tree.slot(call, 0), self.tree.slot(call, 1)) else { continue };
            let Some(parameters) = self.parameters(callee) else { continue };
            for (argument, parameter) in self.tree.children(list).zip(parameters) {
                if self.is_named(argument) {
                    break;
                }
                if parameter.is_empty() || parameter == "_" || self.says(argument, &parameter) {
                    continue;
                }
                let at = self.holder.start + self.tree.byte_range(argument).start;
                hints.push(Hint { at, shown: HintShown::Argument(parameter) });
            }
        }
    }

    /// The names of the parameters a call's arguments fill, when the checker chose a function for it.
    fn parameters(&self, callee: NodeIndex) -> Option<Vec<String>> {
        let name = self.name_of(&self.tree.tokens.range(self.tree.last_token(callee)))?;
        let Target::Declaration(function) = name.target else { return None };
        let signature = self.database.declaration_signature(function);
        let names = signature.function()?.names.iter().map(|&name| name_text(self.database, name).to_owned());
        // In `value.name(...)` the value fills the first parameter.
        let receiver = self.tree.slot(callee, 0).filter(|_| self.tree.kind(callee) == NodeKind::Member);
        let is_value = receiver.is_some_and(|receiver| self.type_of(&self.tree.byte_range(receiver)).is_some());
        Some(names.skip(usize::from(is_value)).collect())
    }

    /// Whether the argument is written `name = value`.
    fn is_named(&self, argument: NodeIndex) -> bool {
        self.tree.is_assignment(argument, self.source)
    }

    /// Whether an argument is a name, or a member of the name, `parameter`.
    fn says(&self, argument: NodeIndex, parameter: &str) -> bool {
        let is_name = matches!(self.tree.kind(argument), NodeKind::Identifier | NodeKind::Member);
        is_name && self.token_text(self.tree.last_token(argument)) == parameter
    }
}

/// A type as a file writes it.
pub struct TypeSpelled {
    pub text: String,
    /// The imports it needs there.
    pub imports: Vec<ImportEdit>,
    /// Whether the file can write it once it has them.
    pub writable: bool,
}

pub fn type_spelled(database: &Database, file: SourceFile, written: Type) -> TypeSpelled {
    let imports = std::cell::RefCell::new(Vec::new());
    let writable = std::cell::Cell::new(!written.is_error());
    let named = |declaration| match declaration_written(database, file, declaration) {
        Written::Here(name) => name,
        Written::Through(import, name) => {
            let mut imports = imports.borrow_mut();
            if !imports.contains(&import) {
                imports.push(import);
            }
            name
        }
        Written::Nowhere => {
            writable.set(false);
            declaration_name(database, declaration).to_owned()
        }
    };
    // A function known at compile time has no name a file could write as a type.
    let function = |known: Instance| {
        writable.set(false);
        declaration_name(database, known.declaration(database)).to_owned()
    };
    let names = NameWriting { declared: &named, function: &function, numbers_repeated: false };
    let text = check::type_text(database, written, check::levels_shown(database, written), &names);
    // A type deeper than a program may write is cut there, and a storage is written through an import of `meta` that
    // the file may lack.
    if text.contains("...") || text.contains("meta.storage(") {
        writable.set(false);
    }
    TypeSpelled { text, imports: imports.into_inner(), writable: writable.get() }
}

/// The declared type a type names, behind its pointers.
fn declared_in(database: &Database, written: Type) -> Option<Declaration> {
    let mut inner = written;
    while let TypeKey::Pointer { pointee, .. } = inner.key(database) {
        inner = *pointee;
    }
    inner.as_declared(database).map(|(declaration, _)| declaration)
}
