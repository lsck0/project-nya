//! Expansion, COMPILER_SPEC, Pipeline and data structures: the surface forms of a declaration, `if`, `while`, `for`,
//! `let ... else`, `and`, `or` and `not` with their `if let` and `while let` kin, become the core `switch` and `loop`
//! through the templates `language/core` declares, and a program's own forms, and its calls of a function whose body is
//! one `quote`, R-255, through those it declares or imports, R-268, R-275. No form is known here by name but where a
//! rule names it: the loop variable of a `for`, R-230, and what an `else` takes, R-061.
//!
//! It runs in two steps. `expansion_build` finds each use and what it matched, and is what the database keeps: a few
//! words per use, never a second tree. `expanded_build` then writes the core tree of the declaration, which lives as
//! long as its reader. Where a template's quote holds forms of its own, the tree is expanded once more, until none is
//! left, which ends since a template that needs itself never expands. The tree is a `DeclarationSyntax` as the parser
//! would give it, so the checker walks it as any other, and beside it stand each token's origin, R-273, and the loop
//! each `break` and `continue` leaves, R-271.
//!
//! Hygiene, R-271: a token's `expansion` is its mark, 0 for what the user wrote. A name binds only the names of an
//! equal text and an equal mark, so neither side captures the other's, and a template's name that finds no binding of
//! its own mark is one of the scope that declares the template, `Expanded::definition`.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;
use std::ops::Range;
use std::sync::Arc;

use harness::log::Level;

use crate::check::{self, MacroNames};
use crate::database::{
    self as queries, Declaration, DeclarationKind, DeclarationSyntax, Expands, MacroCall, Program, ScopeTarget,
    SourceFile, SyntaxFault, TemplateCopyId,
};
use crate::diagnostic::{Applicability, Code, Diagnostic, FileId, LineIndex, Position, Span};
use crate::format;
use crate::syntax::{
    NESTING_MAX, NodeIndex, NodeKind, Shape, SyntaxTree, TokenIndex, TokenKind, Tokens, lex, tokens_scan,
};

type Db<'db> = &'db dyn salsa::Database;

/// The core tree nests at most this deep, so a recursive walk of it is bounded as one of the parser's tree is,
/// `NESTING_MAX`. A form nested in a form adds up to 5 levels, its statement, `switch`, `case`, block and operand, and
/// a chain of `and` one level per operator, which the parser holds flat and so never bounds.
pub const CORE_NESTING_MAX: u32 = NESTING_MAX * 8;

/// A whole subtree starting at most this deep stays within the bound, the parser's trees nesting `NESTING_MAX` levels
/// of operands with up to 4 nodes each.
const RUN_DEPTH_MAX: u32 = CORE_NESTING_MAX - NESTING_MAX * 4;

/// The most operands a template takes, the shape being 2 bits for each in a `u32`.
const PARAMETERS_MAX: usize = 16;

/// How deep calls of macros expand, each in what the one before returned, the call in the source being the first,
/// R-274.
const CALL_DEPTH_MAX: usize = 64;

// -------------------------------------------------------------------------------------------------------- templates

/// How a template takes an operand, R-268, by its parameter's type.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ParameterKind {
    /// A plain type: evaluated once, where the quote places it.
    Eager,
    /// `meta.Code`, and `meta.Expression` without the `$`: lazy, a tree spliced where the quote places it.
    Code,
    /// `meta.LoopBody`: lazy code the template's own loop owns.
    LoopBody,
    /// `meta.Pattern`: a pattern in a `case`, and the names it binds anywhere else.
    Pattern,
    /// `meta.Limit`: the words and the bound of a `limit` clause.
    Limit,
}

/// One element of a skeleton, R-270: a word with its text, an operand `_` or a block `{_}`.
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PartKind {
    Word,
    Operand,
    Block,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Part {
    pub kind: PartKind,
    /// The word's bytes in its skeleton's text, empty for an operand.
    pub word: [u32; 2],
}

/// The skeletons of an operator's name or of a use: its parts over one text.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Skeleton {
    pub parts: Vec<Part>,
    pub text: Vec<u8>,
}

impl Skeleton {
    fn word(&mut self, word: &[u8]) {
        let start = self.text.len() as u32;
        self.text.extend_from_slice(word);
        self.parts.push(Part { kind: PartKind::Word, word: [start, self.text.len() as u32] });
    }

    fn hole(&mut self, kind: PartKind) {
        self.parts.push(Part { kind, word: [0, 0] });
    }

    fn word_of(&self, part: Part) -> &[u8] {
        self.text.get(part.word[0] as usize..part.word[1] as usize).unwrap_or_default()
    }

    /// Whether it is that of a macro called by its name, which has none.
    pub(crate) fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// The word it is known by, `while` of `(while:_ _ {_})` and `and` of `(_ and _)`.
    fn first_word(&self) -> &[u8] {
        self.parts.iter().find(|part| part.kind == PartKind::Word).map_or(&[], |&part| self.word_of(part))
    }

    fn leading(&self) -> &[u8] {
        self.parts.first().map_or(&[], |&part| self.word_of(part))
    }

    /// Whether its one word is `and`, `or` or `not`.
    fn is_logic(&self) -> bool {
        let mut words = self.parts.iter().filter(|part| part.kind == PartKind::Word).map(|&part| self.word_of(part));
        words.next().is_some_and(|word| matches!(word, b"and" | b"or" | b"not")) && words.next().is_none()
    }

    /// The order of what `fit` compares but the `{_}`s, so that a skeleton is equal to those that may fit it: by the
    /// word it is known by, the count of parts, which of them are words, which tells most apart, and last the words.
    fn order(&self, other: &Self) -> Ordering {
        let parts = || self.parts.iter().zip(&other.parts);
        let is_word = |part: &Part| part.kind == PartKind::Word;
        let by_kind = || parts().map(|(own, others)| is_word(own).cmp(&is_word(others))).find(|order| order.is_ne());
        let by_word = || parts().map(|(&own, &others)| self.word_of(own).cmp(other.word_of(others)));
        self.first_word()
            .cmp(other.first_word())
            .then_with(|| self.parts.len().cmp(&other.parts.len()))
            .then_with(|| by_kind().unwrap_or(Ordering::Equal))
            .then_with(|| by_word().find(|order| order.is_ne()).unwrap_or(Ordering::Equal))
    }

    /// How many of the use's blocks this declared skeleton takes as `{_}`, `None` when it does not fit: a block also
    /// fits a declared `_`, and nothing but a block a declared `{_}`, R-270.
    fn fit(&self, used: &Self) -> Option<usize> {
        if self.parts.len() != used.parts.len() {
            return None;
        }
        let mut blocks = 0;
        for (&declared, &given) in self.parts.iter().zip(&used.parts) {
            let fits = match (declared.kind, given.kind) {
                (PartKind::Word, PartKind::Word) => self.word_of(declared) == used.word_of(given),
                (PartKind::Operand, PartKind::Operand | PartKind::Block) => true,
                (PartKind::Block, PartKind::Block) => {
                    blocks += 1;
                    true
                }
                _ => false,
            };
            if !fits {
                return None;
            }
        }
        Some(blocks)
    }

    /// The skeleton as it is declared, `(if _ {_})`.
    fn written(&self) -> String {
        let mut text = "(".to_owned();
        for (index, &part) in self.parts.iter().enumerate() {
            let word = self.word_of(part);
            // A label's `:` touches both sides, `(while:_ _ {_})`, and the one before a statement what it ends, R-270.
            let is_label = index > 1
                && self.word_of(self.parts[index - 1]) == b":"
                && self.parts[index - 2].kind == PartKind::Word;
            if index > 0 && word != b":" && !is_label {
                text.push(' ');
            }
            match part.kind {
                PartKind::Word => text.push_str(&String::from_utf8_lossy(word)),
                PartKind::Operand => text.push('_'),
                PartKind::Block => text.push_str("{_}"),
            }
        }
        text.push(')');
        text
    }
}

/// `$name` in a template's quote: the splice's node and the parameter it names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Splice {
    pub node: NodeIndex,
    pub parameter: u32,
}

/// A macro that is no template of this phase, or a template that is wrong; `Function` is no template but a plain
/// function, R-192, whose uses stay as written for the checker.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Fault {
    /// The phase that brings what the operator is: a macro that runs code.
    Later(&'static str),
    Function,
    /// Positioned in the declaration's copy: its one report, so its uses stay as written without another.
    Broken(Vec<Diagnostic>),
}

/// A free operator, `(retry _ {_})`, or a macro called by its name, `retry(count, part)`, read from its declaration's
/// copy: a template, one whose body is one `quote`, R-268, R-255, unless it has a `fault`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Template {
    pub syntax: Arc<DeclarationSyntax>,
    /// Empty for a macro called by its name.
    pub skeleton: Skeleton,
    pub parameters: Vec<ParameterKind>,
    /// The block of the quote.
    pub quote: NodeIndex,
    /// The quote's splices, by node.
    pub splices: Vec<Splice>,
    /// The eager operands a use evaluates into a name of the expansion before the quote, in the written order, R-268.
    pub temporaries: Vec<Temporary>,
    /// The type of the eager operand that stands in its splice's place, where no `$T` in it is bound by the operand;
    /// the root where there is none.
    pub placed_type: NodeIndex,
    /// Whether the quote holds a form or operator that expands in turn.
    pub holds_uses: bool,
    pub fault: Option<Fault>,
}

/// An eager operand's temporary: its parameter, whose type it has, and a name no other in the quote has.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Temporary {
    pub parameter: u32,
    pub declared: NodeIndex,
    pub name: Vec<u8>,
}

const _: () = assert!(size_of::<Temporary>() == 32);

/// The free operators a file's forms and operators expand through: its own, the public ones of the scopes it imports,
/// R-192, and behind them the prelude's. It holds their names alone, so what a template says is read, and its reader
/// asked again, only where a use fits it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct TemplateTable {
    /// By `Skeleton::order`, those of one shape in declaration order.
    declared: Vec<DeclaredTemplate>,
    /// The words of those that open with an operand, sorted.
    symbols: Vec<Vec<u8>>,
    pub prelude: Option<Arc<TemplateTable>>,
}

/// A free operator by its name.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DeclaredTemplate {
    declaration: Declaration,
    import: Option<Declaration>,
    skeleton: Skeleton,
}

impl DeclaredTemplate {
    /// The operator in the scope that a use of it means, `None` where the arguments of its import are in error.
    fn scoped(&self, db: Db<'_>) -> Option<Declaration> {
        let import = self.import.filter(|_| !check::are_names_as_written(db));
        let Some(import) = import else { return Some(self.declaration) };
        let file = queries::import_instance(db, import).file?;
        Some(self.declaration.within(db, file))
    }
}

/// The template a use is of.
struct TemplateEntry {
    declaration: Declaration,
    template: Arc<Template>,
}

impl TemplateTable {
    /// A table of what one file and its imports declare, in declaration order.
    fn new(mut declared: Vec<DeclaredTemplate>) -> Self {
        declared.sort_by(|left, right| left.skeleton.order(&right.skeleton));
        let opened = declared.iter().map(|known| &known.skeleton).filter(|it| it.leading().is_empty());
        let words = opened.flat_map(|it| it.parts.iter().map(|&part| it.word_of(part)).filter(|word| !word.is_empty()));
        let mut symbols: Vec<Vec<u8>> = words.map(<[u8]>::to_vec).collect();
        symbols.sort_unstable();
        symbols.dedup();
        Self { declared, symbols, prelude: None }
    }

    /// The file's own table and the prelude's.
    fn tables(&self) -> impl Iterator<Item = &Self> {
        [Some(self), self.prelude.as_deref()].into_iter().flatten()
    }

    fn is_empty(&self) -> bool {
        self.declared.is_empty()
    }

    /// The templates known by a word, `Skeleton::first_word`, the file's own and its imports' before the prelude's.
    fn known_by<'a>(&'a self, word: &'a [u8]) -> impl Iterator<Item = &'a DeclaredTemplate> + 'a {
        self.tables().flat_map(move |table| {
            let from = table.declared.partition_point(|known| known.skeleton.first_word() < word);
            table.declared[from..].iter().take_while(move |known| known.skeleton.first_word() == word)
        })
    }

    /// The template whose skeleton fits the use, taking the most of its blocks as `{_}`; a form is matched whole, so
    /// the longest skeleton that fits, R-270, is the one of the form's own length.
    fn template_fitting(&self, db: Db<'_>, around: SourceFile, used: &Skeleton) -> Option<Declaration> {
        let mut fitting: Option<Declaration> = None;
        let mut most_blocks = 0;
        for table in self.tables() {
            let from = table.declared.partition_point(|known| known.skeleton.order(used) == Ordering::Less);
            for known in &table.declared[from..] {
                let Some(blocks) = known.skeleton.fit(used) else {
                    if known.skeleton.order(used) == Ordering::Equal {
                        continue;
                    }
                    break;
                };
                if fitting.is_some() && blocks < most_blocks {
                    continue;
                }
                if let Some(earlier) = fitting
                    && blocks == most_blocks
                {
                    // Functions of one shape are overloads, among which the checker chooses, R-186, but those of two
                    // imports are the conflict that two templates are, R-270.
                    let known = known.scoped(db)?;
                    if known == earlier {
                        continue;
                    }
                    let [first, second] = [earlier, known].map(|declared| declared.file(db));
                    let are_imported = first != second && first != around && second != around;
                    if !are_imported && is_function(db, earlier) && is_function(db, known) {
                        continue;
                    }
                    harness::not_supported("P2");
                }
                fitting = Some(known.scoped(db)?);
                most_blocks = blocks;
            }
        }
        fitting
    }

    /// Whether a form of a word may be missing since its declaration in an outlined file did not parse, whose own error
    /// says so.
    fn is_unparsed(&self, db: Db<'_>, word: &[u8]) -> bool {
        self.known_by(word).any(|known| queries::declaration_syntax(db, known.declaration).is_none())
    }

    /// Whether a symbol of the file's own or its imports is this operator's.
    fn declares_symbol(&self, symbol: &[u8]) -> bool {
        // The prelude's own table has none behind it.
        self.prelude.is_some() && self.symbols.binary_search_by(|known| known.as_slice().cmp(symbol)).is_ok()
    }
}

/// The declaration in a copy's root, its annotations passed over.
fn declaration_in(tree: &SyntaxTree) -> Option<NodeIndex> {
    let root = SyntaxTree::ROOT;
    let node = if tree.kind(root) == NodeKind::Annotated { tree.slot(root, 1)? } else { root };
    (tree.kind(node) == NodeKind::Declaration).then_some(node)
}

fn node_text(syntax: &DeclarationSyntax, node: NodeIndex) -> &[u8] {
    syntax.tree.tokens.text_between(syntax.tree.byte_range(node), &syntax.source)
}

/// The error of a template's name of words that no use reaches, R-270.
fn form_unreached(syntax: &DeclarationSyntax, name: NodeIndex) -> Option<Diagnostic> {
    let range = syntax.tree.byte_range(name);
    let written = std::str::from_utf8(node_text(syntax, name)).ok()?;
    check::form_unreached(written, Span::new(FileId(0), range.start, range.end))
}

fn token_text(syntax: &DeclarationSyntax, token: TokenIndex) -> &[u8] {
    syntax.tree.tokens.text(token, &syntax.source)
}

/// The skeleton of an operator's name, `(while:_ _ limit _ {_})`, by the tokens inside its parentheses.
fn skeleton_read(tokens: &Tokens, source: &[u8], inside: Range<u32>) -> Skeleton {
    let mut skeleton = Skeleton { parts: Vec::with_capacity(inside.len()), text: Vec::new() };
    for token in inside.map(TokenIndex) {
        match tokens.kind(token) {
            kind if kind.is_trivia() => {}
            TokenKind::BraceOpen => skeleton.hole(PartKind::Block),
            TokenKind::BraceClose => {}
            _ => match tokens.text(token, source) {
                b"_" if skeleton_in_block(tokens, token) => {}
                b"_" => skeleton.hole(PartKind::Operand),
                word => skeleton.word(word),
            },
        }
    }
    skeleton
}

/// Whether the `_` stands in `{_}`.
fn skeleton_in_block(tokens: &Tokens, hole: TokenIndex) -> bool {
    let before = (0..hole.0).rev().map(|token| tokens.kind(TokenIndex(token))).find(|kind| !kind.is_trivia());
    before == Some(TokenKind::BraceOpen)
}

/// Whether a free operator is a plain function, R-192, and no template.
fn is_function(db: Db<'_>, declaration: Declaration) -> bool {
    queries::template(db, declaration).is_some_and(|template| template.fault == Some(Fault::Function))
}

/// The declaration as a template, `None` for any but a free operator's function and one whose result is `meta.Code`.
/// It reads names as they are written, so it asks for no argument of a scope, which may need the template, R-229.
pub(crate) fn template_read(db: Db<'_>, declaration: Declaration) -> Option<Template> {
    check::names_as_written(|| template_as_written(db, declaration))
}

fn template_as_written(db: Db<'_>, declaration: Declaration) -> Option<Template> {
    let file = declaration.file(db);
    let syntax = queries::declaration_syntax(db, declaration)?;
    let tree = &syntax.tree;
    let node = declaration_in(tree)?;
    let name = tree.slot(node, 0)?;
    let function = tree.slot(node, 2).filter(|&value| tree.kind(value) == NodeKind::Function)?;
    let skeleton = match tree.kind(name) {
        NodeKind::OperatorName => {
            skeleton_read(&tree.tokens, &syntax.source, tree.main_token(name).0 + 1..tree.last_token(name).0)
        }
        // An operator of a type, `type.(.{ _ })` among them, is found by the types of its operands and never by name.
        NodeKind::MemberOperator => return None,
        _ => {
            // The text first, so that no other function asks what its file binds.
            let result = tree.slot(function, 2).filter(|&it| token_text(&syntax, tree.last_token(it)) == b"Code")?;
            meta_type(db, file, &syntax, result)?;
            Skeleton::default()
        }
    };
    let mut template = Template {
        skeleton,
        syntax: syntax.clone(),
        parameters: Vec::new(),
        quote: SyntaxTree::ROOT,
        splices: Vec::new(),
        temporaries: Vec::new(),
        placed_type: SyntaxTree::ROOT,
        holds_uses: false,
        fault: None,
    };
    template.fault = match syntax.fault {
        SyntaxFault::None => template.body_read(db, file, function, name).err(),
        // Its file reports the syntax error.
        _ => Some(Fault::Broken(Vec::new())),
    };
    Some(template)
}

/// The type `T` of a `meta.T` that names `std/meta`'s, by the import it goes through.
fn meta_type<'syntax>(
    db: Db<'_>,
    file: SourceFile,
    syntax: &'syntax DeclarationSyntax,
    declared: NodeIndex,
) -> Option<&'syntax [u8]> {
    let object = syntax.tree.slot(declared, 0).filter(|_| syntax.tree.kind(declared) == NodeKind::Member)?;
    let scope = std::str::from_utf8(node_text(syntax, object)).ok()?;
    let names = queries::names_of(db, file, scope);
    let mut declared_so = names.named(scope).map(|position| names.ordered(position));
    let import = declared_so.find(|entry| match check::scope_bound(db, entry) {
        Some(Some(ScopeTarget::File(target))) => check::is_meta(db, target),
        // One that did not load is its own diagnostic.
        Some(None) => true,
        _ => false,
    });
    import.map(|_| token_text(syntax, syntax.tree.last_token(declared)))
}

/// The macro a call of a file expands, R-255, by the path its callee writes, in parentheses or not, one of the file's
/// own scope: a local takes no name of it, R-210.
fn macro_called(
    db: Db<'_>,
    file: SourceFile,
    macros: &MacroNames,
    syntax: &DeclarationSyntax,
    call: NodeIndex,
) -> Option<Declaration> {
    let tree = &syntax.tree;
    let mut callee = tree.slot(call, 0)?;
    while let (NodeKind::Paren, Some(inner)) = (tree.kind(callee), tree.slot(callee, 0)) {
        callee = inner;
    }
    let object = tree.slot(callee, 0).filter(|_| tree.kind(callee) == NodeKind::Member);
    let is_long = object.is_some_and(|object| tree.kind(object) == NodeKind::Member);
    // Most calls end here, before their path is spelled.
    if macros.is_empty() && !is_long {
        return None;
    }
    let names = queries::path_tokens(tree, callee)?;
    let names: Vec<_> = names.into_iter().map(|name| String::from_utf8_lossy(token_text(syntax, name))).collect();
    let path = names.join(".");
    let is_unknown = names.len() > 2 || macros.is_unread(&path);
    if !is_unknown {
        macros.find(&path)
    } else if check::are_names_as_written(db) {
        check::macro_as_written(db, file, &path)
    } else {
        queries::macro_at(db, MacroCall::new(db, file, &path))
    }
}

impl Template {
    /// What a message calls it: its skeleton, or its name.
    fn written(&self) -> String {
        let name = declaration_in(&self.syntax.tree).and_then(|node| self.syntax.tree.slot(node, 0));
        match name.filter(|_| self.skeleton.is_empty()) {
            Some(name) => String::from_utf8_lossy(node_text(&self.syntax, name)).into_owned(),
            None => self.skeleton.written(),
        }
    }

    /// The errors of the operands behind the word `limit` that are no `meta.Limit`, and of each `meta.Limit` that stands
    /// elsewhere, R-067: a use writes a whole clause there and a value everywhere else. `types` are the parameters'.
    fn limit_operands_check(&self, types: &[NodeIndex]) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        let mut parameters = self.parameters.iter().zip(types);
        let mut is_behind_limit = false;
        for &part in &self.skeleton.parts {
            if part.kind == PartKind::Word {
                is_behind_limit = self.skeleton.word_of(part) == b"limit";
                continue;
            }
            let Some((&parameter, &declared)) = parameters.next() else { break };
            let takes_clause = parameter == ParameterKind::Limit;
            if takes_clause != is_behind_limit {
                let (message, label) = if takes_clause {
                    ("a `meta.Limit` is the operand behind the word `limit` of a form", "stands behind no `limit`")
                } else {
                    (
                        "the operand behind the word `limit` of a form is a `$` parameter of type `meta.Limit`",
                        "no clause",
                    )
                };
                let token = self.syntax.tree.main_token(declared);
                diagnostics.push(error_at(&self.syntax, Code::LimitInvalid, token, message, label));
            }
            is_behind_limit = false;
        }
        diagnostics
    }

    /// Reads the parameters and the quote of its function.
    fn body_read(&mut self, db: Db<'_>, file: SourceFile, function: NodeIndex, name: NodeIndex) -> Result<(), Fault> {
        let syntax = self.syntax.clone();
        let tree = &syntax.tree;
        let is_code = |declared: Option<NodeIndex>| {
            declared.and_then(|declared| meta_type(db, file, &syntax, declared)) == Some(b"Code")
        };
        if !self.skeleton.is_empty() && !is_code(tree.slot(function, 2)) {
            return Err(Fault::Function);
        }
        if let Some(error) = form_unreached(&syntax, name) {
            return Err(Fault::Broken(vec![error]));
        }
        // A prelude form is redefined only under `@override_syntax`, R-270.
        let is_reserved = std::str::from_utf8(self.skeleton.leading())
            .is_ok_and(|word| TokenKind::keyword(word.as_bytes()).is_some() && queries::prelude(db) != Some(file));
        if is_reserved {
            return Err(Fault::Later("P2"));
        }
        let is_called = self.skeleton.is_empty();
        // A type's own macro, `Counter.doubled`.
        if is_called && tree.kind(name) != NodeKind::Identifier {
            return Err(Fault::Later("P5"));
        }
        let mut statements = tree.slot(function, 5).into_iter().flat_map(|body| tree.children(body));
        let quote = match (statements.next(), statements.next()) {
            (Some(statement), None) if tree.kind(statement) == NodeKind::Return => tree.slot(statement, 0),
            _ => None,
        };
        let quote = quote.filter(|&quote| tree.kind(quote) == NodeKind::Quote).and_then(|quote| tree.slot(quote, 0));
        // Any other body is a macro's, which runs code, and a clause needs its types checked at each use.
        let (Some(quote), None) = (quote, tree.slot(function, 3)) else { return Err(Fault::Later("P5")) };
        self.quote = quote;
        let mut names: Vec<&[u8]> = Vec::new();
        let mut types: Vec<NodeIndex> = Vec::new();
        for parameter in tree.slot(function, 1).into_iter().flat_map(|list| tree.children(list)) {
            let (Some(name), Some(declared)) = (tree.slot(parameter, 0), tree.slot(parameter, 1)) else {
                return Err(Fault::Later("P2"));
            };
            // A parameter a call may leave out, R-063.
            if is_called && tree.slot(parameter, 2).is_some() {
                return Err(Fault::Later("P5"));
            }
            let lazy = tree.kind(name) == NodeKind::CompileTime;
            self.parameters.push(match meta_type(db, file, &syntax, declared) {
                Some(b"Code") if lazy => ParameterKind::Code,
                Some(b"LoopBody") if lazy => ParameterKind::LoopBody,
                Some(b"Pattern") if lazy => ParameterKind::Pattern,
                Some(b"Limit") if lazy && !is_called => ParameterKind::Limit,
                Some(b"Expression") if !lazy => ParameterKind::Code,
                // A value known at compile time.
                _ if lazy => return Err(Fault::Later("P5")),
                _ => ParameterKind::Eager,
            });
            names.push(token_text(&syntax, tree.last_token(name)));
            types.push(declared);
        }
        let holes = self.skeleton.parts.iter().filter(|part| part.kind != PartKind::Word).count();
        if (!is_called && holes != self.parameters.len()) || self.parameters.len() > PARAMETERS_MAX {
            let message = if self.parameters.len() > PARAMETERS_MAX {
                format!("a template takes at most {PARAMETERS_MAX} operands")
            } else {
                format!("`{}` takes {holes} operands and its function {}", self.skeleton.written(), names.len())
            };
            let label = if is_called { "takes too many" } else { "one parameter for each `_`" };
            return Err(Fault::Broken(vec![error_at(
                &syntax,
                Code::ArgumentsInvalid,
                tree.main_token(name),
                message,
                label,
            )]));
        }
        let mut diagnostics = self.limit_operands_check(&types);
        // The operand that is all of a `limit` clause of the quote, met right after its clause.
        let mut clause_operand = None;
        let mut inside = vec![quote];
        while let Some(node) = inside.pop() {
            match tree.kind(node) {
                NodeKind::Quote => return Err(Fault::Later("P5")),
                NodeKind::CompileTime => {
                    let name = token_text(&syntax, tree.last_token(node));
                    match names.iter().position(|&known| known == name) {
                        Some(parameter) => {
                            self.splices.push(Splice { node, parameter: parameter as u32 });
                            if self.parameters[parameter] == ParameterKind::Limit && clause_operand != Some(node) {
                                let name = String::from_utf8_lossy(name);
                                let message = format!("`${name}` is a whole `limit` clause, written `limit ${name}`");
                                let token = tree.main_token(node);
                                diagnostics.push(error_at(&syntax, Code::LimitInvalid, token, message, "no value"));
                            }
                        }
                        None => {
                            let message = format!("`${}` names no operand", String::from_utf8_lossy(name));
                            let label = "a quote splices the parameters of its function";
                            diagnostics.push(error_at(
                                &syntax,
                                Code::NameUnknown,
                                tree.main_token(node),
                                message,
                                label,
                            ));
                        }
                    }
                    continue;
                }
                NodeKind::Form => self.holds_uses = true,
                NodeKind::Limit => clause_operand = tree.slot(node, 0),
                NodeKind::Call => {
                    let is_spliced = tree.slot(node, 0).is_some_and(|it| tree.kind(it) == NodeKind::CompileTime);
                    self.holds_uses |=
                        is_spliced || macro_called(db, file, &queries::macro_names(db, file), &syntax, node).is_some();
                }
                NodeKind::Declaration => self.holds_uses |= tree.slot(node, 4).is_some(),
                NodeKind::Operator => self.holds_uses |= boolean_word(tree, node).is_some(),
                _ => {}
            }
            inside.extend(tree.children(node));
        }
        if !diagnostics.is_empty() {
            diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
            return Err(Fault::Broken(diagnostics));
        }
        self.splices.sort_unstable_by_key(|splice| splice.node);
        if !self.eager_operand_runs_first() {
            let eager = (0..self.parameters.len()).filter(|&index| self.parameters[index] == ParameterKind::Eager);
            for parameter in eager {
                let mut name = names[parameter].to_vec();
                // The quote's own names, its splices' behind a `$` left out.
                while tokens_of(tree, quote).map(TokenIndex).any(|token| {
                    tree.tokens.kind(token) == TokenKind::Identifier
                        && tree.tokens.kind(TokenIndex(token.0 - 1)) != TokenKind::Dollar
                        && token_text(&syntax, token) == name
                }) {
                    name.extend_from_slice(b"_operand");
                }
                self.temporaries.push(Temporary { parameter: parameter as u32, declared: types[parameter], name });
            }
        } else if let Some(eager) = self.parameters.iter().position(|&kind| kind == ParameterKind::Eager) {
            let mut tokens = tokens_of(tree, types[eager]).map(TokenIndex);
            if !tokens.any(|token| tree.tokens.kind(token) == TokenKind::Dollar) {
                self.placed_type = types[eager];
            }
        }
        // What a parameter's `$T` binds is known where a use's types are, so neither the quote nor a temporary names it
        // before generic functions come.
        let named = |tokens: Range<u32>, behind: &[TokenKind]| -> Vec<TokenIndex> {
            let is_name = |token: &TokenIndex| {
                tree.tokens.kind(*token) == TokenKind::Identifier
                    && token.0 > 0
                    && behind.contains(&tree.tokens.kind(TokenIndex(token.0 - 1))) == (behind == [TokenKind::Dollar])
            };
            tokens.map(TokenIndex).filter(is_name).collect()
        };
        let declared = types.iter().flat_map(|&declared| named(tokens_of(tree, declared), &[TokenKind::Dollar]));
        let mut declared: Vec<&[u8]> = declared.map(|name| token_text(&syntax, name)).collect();
        declared.sort_unstable();
        let bound = |name: &TokenIndex| declared.binary_search(&token_text(&syntax, *name)).is_ok();
        let is_open = |declared: NodeIndex| !named(tokens_of(tree, declared), &[TokenKind::Dollar]).is_empty();
        let stated = self.temporaries.iter().map(|temporary| temporary.declared).filter(|&declared| !is_open(declared));
        let read = [quote]
            .into_iter()
            .chain(stated)
            .flat_map(|node| named(tokens_of(tree, node), &[TokenKind::Dollar, TokenKind::Dot]));
        if read.into_iter().any(|name| bound(&name)) {
            return Err(Fault::Later("P5"));
        }
        Ok(())
    }

    /// Whether the one eager operand is spliced once, where the quote always evaluates it and before anything else,
    /// so that splicing it in place runs it once and keeps a place a place, R-268, with no temporary. Only what is
    /// known to run nothing may stand before it: the blocks, statements and scrutinees around it, names, literals and
    /// patterns. A kind of node not named here takes a temporary, and so does an operand the quote points to with `&`,
    /// since one that is a value has a place only there.
    fn eager_operand_runs_first(&self) -> bool {
        let tree = &self.syntax.tree;
        let eager: Vec<u32> = (0..self.parameters.len() as u32)
            .filter(|&parameter| self.parameters[parameter as usize] == ParameterKind::Eager)
            .collect();
        let [parameter] = eager[..] else { return eager.is_empty() };
        let mut placed = self.splices.iter().filter(|splice| splice.parameter == parameter);
        let (Some(splice), None) = (placed.next(), placed.next()) else { return false };
        let token = tree.main_token(splice.node);
        let is_around = |node: NodeIndex| tree.last_token(node) >= token;
        let mut runs = Runs::default();
        runs.parents_find(tree);
        let parent = |node: NodeIndex| NodeIndex(runs.parents[node.0 as usize]);
        if is_pointed_to(&self.syntax, parent, splice.node) {
            return false;
        }
        // Anywhere else a pattern reads the names it binds, which the operand may write.
        let is_pattern = |node: NodeIndex| {
            let found = self.splices.binary_search_by_key(&node, |other| other.node);
            let parameter = found.ok().map(|at| self.splices[at].parameter as usize);
            parameter.is_some_and(|parameter| self.parameters[parameter] == ParameterKind::Pattern)
                && stands_in_pattern(tree, parent, &[], node)
        };
        let earlier = (1..tree.count())
            .map(NodeIndex)
            .filter(|&node| tree.main_token(node) >= tree.main_token(self.quote) && tree.main_token(node) < token);
        earlier.into_iter().all(|node| match tree.kind(node) {
            NodeKind::Identifier
            | NodeKind::Number
            | NodeKind::Boolean
            | NodeKind::String
            | NodeKind::EnumLiteral
            | NodeKind::Operator
            | NodeKind::Mut => true,
            NodeKind::CompileTime => is_pattern(node),
            NodeKind::Block
            | NodeKind::ExpressionStatement
            | NodeKind::Return
            | NodeKind::Switch
            | NodeKind::Paren
            | NodeKind::Tuple
            | NodeKind::Call
            | NodeKind::ArgumentList => is_around(node),
            // The `else` of a `let` runs when the pattern fails.
            NodeKind::Declaration => is_around(node) && tree.slot(node, 4).is_none_or(|it| !is_around(it)),
            // One operand and its operator, or the operators before the splice alone: with two, their operator ran.
            NodeKind::Chain => {
                let before = tree.children(node).take_while(|&child| tree.last_token(child) < token);
                let before: Vec<NodeIndex> = before.collect();
                let is_operator = |&node: &NodeIndex| tree.kind(node) == NodeKind::Operator;
                let is_lazy = |&node: &NodeIndex| boolean_word(tree, node).is_some_and(|it| it != TokenKind::Not);
                is_around(node)
                    && !before.iter().any(is_lazy)
                    && match &before[..] {
                        [first, operator] if !is_operator(first) => is_operator(operator),
                        operators => operators.iter().all(is_operator),
                    }
            }
            _ => false,
        })
    }
}

/// Whether `&` stands before the node or before a part of it, as in `&$value` and `&mut ($value).field`.
fn is_pointed_to(syntax: &DeclarationSyntax, parent: impl Fn(NodeIndex) -> NodeIndex, node: NodeIndex) -> bool {
    let tree = &syntax.tree;
    let mut part = node;
    let mut around = parent(part);
    while matches!(tree.kind(around), NodeKind::Member | NodeKind::Paren | NodeKind::Mut) {
        part = around;
        around = parent(part);
    }
    if tree.kind(around) != NodeKind::Chain {
        return false;
    }
    let before = tree.children(around).take_while(|&child| child != part).last();
    before.is_some_and(|operator| {
        tree.kind(operator) == NodeKind::Operator && token_text(syntax, tree.main_token(operator)).ends_with(b"&")
    })
}

/// An error at a token of a declaration's copy.
fn error_at(
    syntax: &DeclarationSyntax,
    code: Code,
    token: TokenIndex,
    message: impl Into<String>,
    label: impl Into<String>,
) -> Diagnostic {
    let range = syntax.tree.tokens.range(token);
    Diagnostic::error(code, message).with_primary(Span::new(FileId(0), range.start, range.end), label)
}

/// Adds the free operators of one file, the skeletons of an outlined one read from their names alone.
fn templates_of(db: Db<'_>, file: SourceFile, public: bool, declared: &mut Vec<DeclaredTemplate>) {
    if let Some(outline) = queries::file_outline(db, file) {
        declared.extend(outline.free_operators().filter(|entry| entry.public || !public).map(|entry| {
            let name = queries::outline_text(db, file, entry.name).as_bytes();
            let tokens = tokens_scan(name);
            // Between its parentheses, the last before the end of the text.
            let skeleton = skeleton_read(&tokens, name, 1..tokens.count().saturating_sub(2));
            DeclaredTemplate { declaration: queries::outline_declaration(db, file, entry), import: None, skeleton }
        }));
        return;
    }
    for entry in queries::scope_declarations(db, file).entries.iter().filter(|it| it.expands == Expands::Operator) {
        if let Some(template) = queries::template(db, entry.declaration).filter(|_| entry.public || !public) {
            let skeleton = template.skeleton.clone();
            declared.push(DeclaredTemplate { declaration: entry.declaration, import: None, skeleton });
        }
    }
}

/// Every free operator of `language/core`.
pub(crate) fn prelude_templates_build(db: Db<'_>) -> TemplateTable {
    let mut declared = Vec::new();
    if let Some(prelude) = queries::prelude(db) {
        templates_of(db, prelude, false, &mut declared);
    }
    harness::log!(Level::Debug, "expand.templates", declared.len() as u64, 0);
    TemplateTable::new(declared)
}

/// What a file sees: the prelude's table itself when neither it nor its imports add to it.
pub(crate) fn template_table_build(db: Db<'_>, file: SourceFile) -> Arc<TemplateTable> {
    let prelude = queries::prelude_templates(db);
    if queries::prelude(db) == Some(file) {
        return prelude;
    }
    let mut declared = Vec::new();
    templates_of(db, file, false, &mut declared);
    for target in check::imported_files(db, file).files {
        if queries::prelude(db) != Some(target.written) {
            let first = declared.len();
            templates_of(db, target.written, true, &mut declared);
            declared[first..].iter_mut().for_each(|known| known.import = target.import);
        }
    }
    if declared.is_empty() {
        return prelude;
    }
    Arc::new(TemplateTable { prelude: Some(prelude), ..TemplateTable::new(declared) })
}

/// Whether a syntax error or a failed read may have lost a form that `file` would see, so that one its table lacks is
/// not missed aloud, R-380. Only a use that found no form asks, so an error elsewhere expands no other declaration
/// again.
fn form_lost(db: Db<'_>, file: SourceFile) -> bool {
    let prelude = queries::prelude(db);
    if prelude.is_some_and(|prelude| check::name_lost(db, prelude, "_")) {
        return true;
    }
    if prelude == Some(file) {
        return false;
    }
    // Any name the file itself lost may be an import's.
    if !queries::names_lost(db, file).is_empty() {
        return true;
    }
    let imported = check::imported_files(db, file);
    // An import in error of an outlined file is reported where the program reads its name, so nothing else would say
    // why the form is not found.
    (imported.incomplete && !queries::is_outlined(db, file))
        || imported.files.iter().any(|target| check::name_lost(db, target.written, "_"))
}

/// What a template's own quote uses, R-198, and what is wrong with it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct TemplateNeeds {
    /// The templates its forms expand through, each with the bytes of the use's word, in source order.
    pub needs: Vec<Need>,
    /// The operands its forms take as patterns, by node, where a pattern the quote hands on stands whole.
    pub patterns: Vec<NodeIndex>,
    pub diagnostics: Vec<Diagnostic>,
    /// The phase that brings a form its quote uses, which its own declaration reports, so that the other templates
    /// still report theirs.
    pub awaits: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Need {
    pub template: Declaration,
    pub word: [u32; 2],
}

/// What it needs is the same under any arguments, so it reads names as `template_read` does. A template that leads back
/// to itself as written does so in a scope too, since a program has a bounded number of scopes.
pub(crate) fn template_needs_build(db: Db<'_>, declaration: Declaration) -> TemplateNeeds {
    check::names_as_written(|| template_needs_as_written(db, declaration))
}

fn template_needs_as_written(db: Db<'_>, declaration: Declaration) -> TemplateNeeds {
    let Some(template) = queries::template(db, declaration).filter(|it| it.fault.is_none() && it.holds_uses) else {
        return TemplateNeeds::default();
    };
    let syntax = &template.syntax;
    let mut finder =
        UseFinder::new(db, declaration.file(db), syntax, Reading::Quote(tokens_of(&syntax.tree, template.quote)));
    finder.uses_find();
    let mut needs = finder.needs.clone();
    needs.sort_by_key(|need| need.word);
    let mut patterns = std::mem::take(&mut finder.patterns);
    patterns.sort_unstable();
    let awaits = finder.awaits;
    TemplateNeeds { needs, patterns, diagnostics: finder.finish().diagnostics, awaits }
}

/// Whether a template whose quote holds forms expands, the phase it waits for and the error of a cycle it starts.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct TemplateCycle {
    /// Its uses stay as written: it needs a template that needs itself, or its own forms are wrong.
    pub stays: bool,
    /// The phase that brings a form its quote uses, or one a template it needs uses: a use of it waits for that phase.
    pub awaits: Option<&'static str>,
    pub diagnostic: Option<Diagnostic>,
}

/// Every template that stays as written or waits for a phase, by `declaration_index`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct TemplateCycles {
    held: BTreeMap<u32, TemplateCycle>,
}

impl TemplateCycles {
    pub(crate) fn of(&self, declaration: Declaration) -> TemplateCycle {
        self.held.get(&queries::declaration_index(declaration)).cloned().unwrap_or_default()
    }
}

/// Templates whose quotes hold forms, and which of them each needs.
struct NeedGraph {
    declarations: Vec<Declaration>,
    needs: Vec<Arc<TemplateNeeds>>,
    /// Each one's needs in `targets`, in source order.
    ranges: Vec<Range<u32>>,
    targets: Vec<u32>,
    /// The group each is in: those that need each other. A group's number is above those it needs.
    group: Vec<u32>,
}

/// Which templates of the files read whole need themselves, over all of them at once, so each is read once.
pub(crate) fn template_cycles_build(db: Db<'_>) -> TemplateCycles {
    let files = Program::get(db).files(db).iter().filter(|&&file| !queries::is_outlined(db, file));
    let declared = files.flat_map(|&file| {
        let names = queries::scope_declarations(db, file);
        let templates = names.entries.iter().filter(|entry| entry.expands != Expands::No);
        templates.map(|entry| entry.declaration).collect::<Vec<Declaration>>()
    });
    cycles_find(db, declared)
}

/// Whether a template of an outlined file needs itself, over the templates it needs alone, since the program reads no
/// other of its file.
pub(crate) fn outlined_cycle_build(db: Db<'_>, declaration: Declaration) -> TemplateCycle {
    cycles_find(db, [declaration].into_iter()).of(declaration)
}

/// Which of the templates `declared`, and of those they need, need themselves.
fn cycles_find(db: Db<'_>, declared: impl Iterator<Item = Declaration>) -> TemplateCycles {
    let mut graph = NeedGraph::read(db, declared);
    let mut cycles = TemplateCycles::default();
    let mut stays = vec![false; graph.declarations.len()];
    let mut awaits: Vec<Option<&'static str>> = graph.needs.iter().map(|needs| needs.awaits).collect();
    for group in graph.groups_find() {
        let is_cycle = group.iter().any(|&member| {
            let targets = graph.targets_of(member);
            targets.iter().any(|&target| graph.group[target as usize] == graph.group[member as usize])
        });
        // Those outside the group are of an earlier one.
        let is_kept = is_cycle
            || group.iter().any(|&member| {
                !graph.needs[member as usize].diagnostics.is_empty()
                    || graph.targets_of(member).iter().any(|&target| stays[target as usize])
            });
        let phase = group.iter().find_map(|&member| {
            let needed = graph.targets_of(member).iter().find_map(|&target| awaits[target as usize]);
            awaits[member as usize].or(needed)
        });
        if !is_kept && phase.is_none() {
            continue;
        }
        let diagnostic = is_cycle.then(|| graph.cycle_error(db, &group));
        for &member in &group {
            stays[member as usize] = is_kept;
            awaits[member as usize] = phase;
            let declaration = graph.declarations[member as usize];
            let first = diagnostic.as_ref().filter(|(first, _)| *first == member);
            let diagnostic = first.map(|(_, diagnostic)| diagnostic.clone());
            let cycle = TemplateCycle { stays: is_kept, awaits: phase, diagnostic };
            cycles.held.insert(queries::declaration_index(declaration), cycle);
        }
    }
    cycles
}

impl NeedGraph {
    /// The graph of `declared` and of every template they need.
    fn read(db: Db<'_>, declared: impl Iterator<Item = Declaration>) -> Self {
        let holds_uses = |declaration: Declaration| {
            queries::template(db, declaration).is_some_and(|template| template.fault.is_none() && template.holds_uses)
        };
        let mut graph = Self {
            declarations: declared.filter(|&declaration| holds_uses(declaration)).collect(),
            needs: Vec::new(),
            ranges: Vec::new(),
            targets: Vec::new(),
            group: Vec::new(),
        };
        let mut positions: BTreeMap<u32, u32> =
            graph.declarations.iter().map(|&declaration| queries::declaration_index(declaration)).zip(0..).collect();
        while let Some(&declaration) = graph.declarations.get(graph.needs.len()) {
            let needs = queries::template_needs(db, declaration);
            for needed in needs.needs.iter().map(|need| need.template).filter(|&needed| holds_uses(needed)) {
                let position = graph.declarations.len() as u32;
                if *positions.entry(queries::declaration_index(needed)).or_insert(position) == position {
                    graph.declarations.push(needed);
                }
            }
            graph.needs.push(needs);
        }
        for needs in &graph.needs {
            let from = graph.targets.len() as u32;
            // One whose quote holds no form needs nothing.
            let held = needs.needs.iter().filter_map(|need| positions.get(&queries::declaration_index(need.template)));
            graph.targets.extend(held);
            graph.ranges.push(from..graph.targets.len() as u32);
        }
        graph
    }

    fn targets_of(&self, member: u32) -> &[u32] {
        let range = &self.ranges[member as usize];
        &self.targets[range.start as usize..range.end as usize]
    }

    /// Fills `group` and gives each group's members, a group after those it needs: Tarjan's strongly connected
    /// components, on a stack of its own, since a chain of templates is as long as the program.
    fn groups_find(&mut self) -> Vec<Vec<u32>> {
        const UNSEEN: u32 = u32::MAX;
        let count = self.declarations.len();
        self.group = vec![UNSEEN; count];
        let mut groups: Vec<Vec<u32>> = Vec::new();
        // When each was first seen, and the earliest of its group it reaches.
        let mut seen = vec![UNSEEN; count];
        let mut earliest = vec![UNSEEN; count];
        let mut clock = 0;
        // Those without a group yet, and the way to the one being read, each with its next target.
        let mut waiting: Vec<u32> = Vec::new();
        let mut way: Vec<(u32, usize)> = Vec::new();
        for start in 0..count as u32 {
            if seen[start as usize] != UNSEEN {
                continue;
            }
            way.push((start, 0));
            while let Some((member, next)) = way.pop() {
                let at = member as usize;
                if next == 0 {
                    seen[at] = clock;
                    earliest[at] = clock;
                    clock += 1;
                    waiting.push(member);
                } else {
                    let read = self.targets_of(member)[next - 1] as usize;
                    if self.group[read] == UNSEEN {
                        earliest[at] = earliest[at].min(earliest[read]);
                    }
                }
                if let Some(&target) = self.targets_of(member).get(next) {
                    way.push((member, next + 1));
                    if seen[target as usize] == UNSEEN {
                        way.push((target, 0));
                    }
                } else if earliest[at] == seen[at] {
                    let from = waiting.iter().rposition(|&other| other == member).unwrap_or(0);
                    let members = waiting.split_off(from);
                    members.iter().for_each(|&other| self.group[other as usize] = groups.len() as u32);
                    groups.push(members);
                }
            }
        }
        groups
    }

    /// A definition whose expansion needs itself is one error, R-198, R-275, at the step of the cycle with the
    /// smallest stable key, naming every step of a shortest way back to it.
    fn cycle_error(&self, db: Db<'_>, group: &[u32]) -> (u32, Diagnostic) {
        let key = |&member: &u32| {
            let step = self.declarations[member as usize];
            (step.file(db).path(db), queries::declaration_name(db, step), step.signature(db), step.ordinal(db))
        };
        let first = group.iter().copied().min_by_key(key).unwrap_or_default();
        // Breadth first, each with the position of the step that needs it.
        let mut steps: Vec<(u32, usize)> = vec![(first, 0)];
        let mut known: BTreeSet<u32> = BTreeSet::new();
        let mut next = 0;
        let closing = loop {
            let targets = steps.get(next).map_or(&[][..], |&(step, _)| self.targets_of(step));
            for &target in targets.iter().filter(|&&it| self.group[it as usize] == self.group[first as usize]) {
                if known.insert(target) {
                    steps.push((target, next));
                }
            }
            next += 1;
            // The members of a group need each other, so the way back is found.
            if known.contains(&first) || next >= steps.len() {
                break steps.iter().rposition(|step| step.0 == first).unwrap_or(0);
            }
        };
        let mut cycle = vec![closing];
        while let Some(&(_, before @ 1..)) = cycle.last().map(|&at| &steps[at]) {
            cycle.push(before);
        }
        let cycle: Vec<u32> = [first].into_iter().chain(cycle.iter().rev().map(|&at| steps[at].0)).collect();
        let written = |member: u32| {
            queries::template(db, self.declarations[member as usize]).map_or(String::new(), |it| it.written())
        };
        let names: Vec<String> = cycle[1..].iter().map(|&step| format!("`{}`", written(step))).collect();
        let names = names.join(", which uses ");
        let message = format!("`{}` needs itself to expand: it uses {names}", written(first));
        let mut diagnostic = Diagnostic::error(Code::NeedsItself, message)
            .with_help("write one of them over the core `switch` and `loop`");
        for (index, pair) in cycle.windows(2).enumerate() {
            let [step, needed] = [pair[0], pair[1]].map(|member| self.declarations[member as usize]);
            let needs = &self.needs[pair[0] as usize].needs;
            let Some(need) = needs.iter().find(|need| need.template == needed) else { continue };
            let label = format!("`{}` needs `{}` here", written(pair[0]), written(pair[1]));
            // The first step's use stands in the copy the diagnostic is reported for.
            diagnostic = match index {
                0 => diagnostic.with_primary(Span::new(FileId(0), need.word[0], need.word[1]), label),
                _ => {
                    let file = queries::declaration_file_id(step);
                    diagnostic.with_secondary(Span::new(file, need.word[0], need.word[1]), label)
                }
            };
        }
        (first, diagnostic)
    }
}

/// What is wrong with a template, for its declaration to report.
pub(crate) fn template_diagnostics(db: Db<'_>, declaration: Declaration) -> Vec<Diagnostic> {
    match queries::template(db, declaration) {
        Some(template) => match &template.fault {
            Some(Fault::Broken(diagnostics)) => diagnostics.clone(),
            Some(Fault::Later(_) | Fault::Function) => Vec::new(),
            None if template.holds_uses => {
                let needs = queries::template_needs(db, declaration);
                if let Some(phase) = needs.awaits {
                    harness::not_supported(phase);
                }
                let mut diagnostics = needs.diagnostics.clone();
                diagnostics.extend(queries::template_cycle(db, declaration).diagnostic.clone());
                diagnostics
            }
            None => Vec::new(),
        },
        None => Vec::new(),
    }
}

/// The tokens of a node.
fn tokens_of(tree: &SyntaxTree, node: NodeIndex) -> Range<u32> {
    tree.main_token(node).0..tree.last_token(node).0 + 1
}

// ----------------------------------------------------------------------------------------------------------- copies

/// What an operand is to the template that takes it, the part of a use its copy depends on.
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OperandShape {
    /// An expression that stands anywhere as it is, or a pattern binding one name.
    Single = 0,
    /// A block, or a pattern binding no name.
    Block = 1,
    /// An expression needing parentheses under a tighter operator, or a pattern binding several names.
    Compound = 2,
    /// Conditions that hold a `let pattern := value`, R-276, which stand among a condition's entries alone.
    Conditions = 3,
}

fn shape_of(shape: u32, parameter: u32) -> OperandShape {
    match shape >> (2 * parameter) & 3 {
        0 => OperandShape::Single,
        1 => OperandShape::Block,
        2 => OperandShape::Compound,
        _ => OperandShape::Conditions,
    }
}

/// What stands at a node of the quote in a copy.
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SiteKind {
    /// The operand in the splice's place.
    Operand,
    /// The operand in parentheses the copy adds.
    Parenthesized,
    /// The operand's own block in place of the quote's block around the splice.
    Block,
    /// The operand's conditions, one entry of the guard each, R-276.
    Guard,
    /// The operand's conditions side by side in the chain of a condition that holds a `let`, R-276.
    Entries,
    /// The clause's words and bound.
    Limit,
    /// The names a pattern binds, as a declaration declares them.
    NamesDeclared,
    /// The names a pattern binds, as a value.
    NamesRead,
    /// The value of a declaration whose pattern binds no name.
    ValueOnly,
    /// The name of the operand's temporary.
    Temporary,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Site {
    pub node: NodeIndex,
    pub parameter: u32,
    pub kind: SiteKind,
}

/// What stands for a use, by where the use stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Root {
    /// The quote's one expression, without a `;`.
    Expression(NodeIndex),
    /// The quote's one statement of another kind, which only a statement's place takes, so that what it declares is
    /// seen after it. A macro's result is an expression, R-255, so the quote of one called by its name is its block.
    Statement(NodeIndex),
    /// The quote's block, so that what its statements declare ends with them.
    Block,
}

/// A template's quote for operands of one shape, shared by every use of that shape, R-271: the node that stands for
/// the use and what replaces which node below it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TemplateCopy {
    pub template: Arc<Template>,
    pub declaration: Declaration,
    root: Root,
    /// By node.
    pub sites: Vec<Site>,
    /// What of the template a use copies whole.
    runs: Runs,
}

/// Whether a node is a pattern or part of one, by what is around it: a `case`, a `let` entry, a `let`, or an operand a
/// form takes as a pattern, one of `patterns`, by node.
fn stands_in_pattern(
    tree: &SyntaxTree,
    parent: impl Fn(NodeIndex) -> NodeIndex,
    patterns: &[NodeIndex],
    mut node: NodeIndex,
) -> bool {
    loop {
        if patterns.binary_search(&node).is_ok() {
            return true;
        }
        let around = parent(node);
        match tree.kind(around) {
            NodeKind::Case => return !matches!(tree.kind(node), NodeKind::Guard | NodeKind::Block),
            NodeKind::LetOperand | NodeKind::Declaration => return tree.slot(around, 0) == Some(node),
            NodeKind::Chain
            | NodeKind::Call
            | NodeKind::ArgumentList
            | NodeKind::Tuple
            | NodeKind::Paren
            | NodeKind::Literal
            | NodeKind::ItemList
            | NodeKind::WholePattern => node = around,
            _ => return false,
        }
    }
}

/// Whether a child of such a node is an operand, which a looser expression is only in parentheses.
fn binds_tight(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Member
            | NodeKind::MemberOperator
            | NodeKind::Call
            | NodeKind::Convert
            | NodeKind::Index
            | NodeKind::Postfix
            | NodeKind::Chain
    )
}

/// Whether the parser reads operands alone where `node` stands below `around`, no form that ends in a block: braces there
/// would begin the body or members that follow. These are the entries of a clause, the shape after `T:` and every type.
fn holds_operands_alone(tree: &SyntaxTree, around: NodeIndex, node: NodeIndex) -> bool {
    let is_slot = |slot| tree.slot(around, slot) == Some(node);
    match tree.kind(around) {
        NodeKind::Requires | NodeKind::Limit | NodeKind::Named => true,
        NodeKind::Declaration | NodeKind::Field | NodeKind::Parameter | NodeKind::Distinct => is_slot(1),
        NodeKind::Function => is_slot(2),
        _ => false,
    }
}

/// Whether the node is a whole entry of its chain, between `and`s alone, by the tokens beside it.
fn is_entry(tree: &SyntaxTree, chain: NodeIndex, node: NodeIndex) -> bool {
    let kind = |&token: &u32| tree.tokens.kind(TokenIndex(token));
    let [first, last] = [tree.main_token(node).0, tree.last_token(node).0];
    let before = (tree.main_token(chain).0..first).rev().find(|token| !kind(token).is_trivia());
    let after = (last + 1..=tree.last_token(chain).0).find(|token| !kind(token).is_trivia());
    [before, after].iter().flatten().all(|token| kind(token) == TokenKind::And)
}

/// The chains of a tree that hold a `let pattern := value`, by node.
fn chains_with_let(tree: &SyntaxTree, parent: impl Fn(NodeIndex) -> NodeIndex) -> Vec<NodeIndex> {
    let lets = (0..tree.count()).map(NodeIndex).filter(|&node| tree.kind(node) == NodeKind::LetOperand);
    let mut chains: Vec<NodeIndex> = lets.map(parent).filter(|&node| tree.kind(node) == NodeKind::Chain).collect();
    chains.sort_unstable();
    chains
}

/// The template's copy for operands of one shape; `patterns` are `TemplateNeeds::patterns`.
pub(crate) fn template_copy_build(
    declaration: Declaration,
    template: &Arc<Template>,
    patterns: &[NodeIndex],
    shape: u32,
) -> TemplateCopy {
    let tree = &template.syntax.tree;
    let mut runs = Runs::default();
    runs.find(tree);
    let parent = |node: NodeIndex| NodeIndex(runs.parents[node.0 as usize]);
    let chains = chains_with_let(tree, parent);
    let is_ended = |statement: NodeIndex| tree.tokens.kind(tree.last_token(statement)) == TokenKind::Semicolon;
    // An operand's own block, or none for a pattern without names, takes the place of the block its statement is alone
    // in, but the quote's own where that begins with the temporaries. A block that ends in a `;` has no value, whatever
    // the operand's has.
    let replaces_block = |statement: NodeIndex| {
        let block = parent(statement);
        tree.kind(statement) == NodeKind::ExpressionStatement
            && tree.kind(block) == NodeKind::Block
            && tree.children(block).count() == 1
            && (block != template.quote || template.temporaries.is_empty())
    };
    let mut sites: Vec<Site> = Vec::new();
    for &Splice { node, parameter } in &template.splices {
        let around = parent(node);
        let shape = shape_of(shape, parameter);
        let site = |node, kind| Site { node, parameter, kind };
        sites.push(match template.parameters[parameter as usize] {
            ParameterKind::Eager if !template.temporaries.is_empty() => site(node, SiteKind::Temporary),
            ParameterKind::Limit => site(node, SiteKind::Limit),
            ParameterKind::Pattern => {
                let is_plain = tree.kind(around) == NodeKind::Declaration
                    && tree.slot(around, 0) == Some(node)
                    && tree.slot(around, 4).is_none();
                match tree.kind(around) {
                    _ if is_plain && shape == OperandShape::Block => site(around, SiteKind::ValueOnly),
                    _ if is_plain => site(node, SiteKind::NamesDeclared),
                    _ if stands_in_pattern(tree, parent, patterns, node) => site(node, SiteKind::Operand),
                    NodeKind::ExpressionStatement if shape == OperandShape::Block && replaces_block(around) => {
                        site(parent(around), SiteKind::NamesRead)
                    }
                    _ => site(node, SiteKind::NamesRead),
                }
            }
            _ => {
                let joins = tree.kind(around) == NodeKind::Chain
                    && (shape == OperandShape::Conditions || chains.binary_search(&around).is_ok())
                    && is_entry(tree, around, node);
                let tight = binds_tight(tree.kind(around));
                match tree.kind(around) {
                    NodeKind::Guard => site(node, SiteKind::Guard),
                    _ if joins => site(node, SiteKind::Entries),
                    _ if shape == OperandShape::Block && replaces_block(around) && !is_ended(around) => {
                        site(parent(around), SiteKind::Block)
                    }
                    _ if tight && shape != OperandShape::Single => site(node, SiteKind::Parenthesized),
                    _ => site(node, SiteKind::Operand),
                }
            }
        });
    }
    sites.sort_unstable_by_key(|site| site.node);
    let is_called = template.skeleton.is_empty();
    let mut statements = tree.children(template.quote);
    let root = match (statements.next(), statements.next()) {
        (Some(statement), None) if tree.kind(statement) != NodeKind::ExpressionStatement => {
            if is_called {
                Root::Block
            } else {
                Root::Statement(statement)
            }
        }
        // What a form declares is seen after it, as the statement's own.
        (Some(statement), None) if is_ended(statement) => match tree.slot(statement, 0) {
            Some(form) if tree.kind(form) == NodeKind::Form && !is_called => Root::Statement(statement),
            _ => Root::Block,
        },
        (Some(statement), None) => {
            // An operand's own block stands for the quote's.
            match tree.slot(statement, 0) {
                Some(value) if !sites.iter().any(|site| site.node == template.quote) => Root::Expression(value),
                _ => Root::Block,
            }
        }
        _ => Root::Block,
    };
    for site in &sites {
        runs.split_at(site.node);
    }
    if !template.temporaries.is_empty() {
        runs.split_at(template.quote);
    }
    TemplateCopy { template: template.clone(), declaration, root, sites, runs }
}

/// Which subtrees of a tree the writer copies whole: those without a use or a site, whose nodes are stored side by
/// side, as the parser stores them.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
struct Runs {
    /// Each node's parent, the root's its own.
    parents: Vec<u32>,
    /// Each node's subtree's first node, or `SPLIT` when it is written node by node.
    first: Vec<u32>,
}

/// Marks a subtree that holds a use or a site.
const SPLIT: u32 = u32::MAX;

impl Runs {
    /// Finds every parent alone, for who copies nothing.
    fn parents_find(&mut self, tree: &SyntaxTree) {
        self.parents.clear();
        scratch_reserve(&mut self.parents);
        self.parents.resize(tree.count() as usize, 0);
        for (node, kind) in tree.kinds.iter().enumerate() {
            if kind.shape() != Shape::Leaf {
                tree.children(NodeIndex(node as u32)).for_each(|child| self.parents[child.0 as usize] = node as u32);
            }
        }
    }

    /// Finds every parent and every run of a tree without uses.
    fn find(&mut self, tree: &SyntaxTree) {
        let count = tree.count() as usize;
        scratch_reserve(&mut self.parents);
        scratch_reserve(&mut self.first);
        self.parents.clear();
        self.parents.resize(count, 0);
        self.first.clear();
        self.first.resize(count, SPLIT);
        // Children are stored before their parent, but the root, which stands first and is never copied whole.
        for node in (1..tree.count()).chain(0..1) {
            // Most nodes are leaves.
            if tree.kind(NodeIndex(node)).shape() == Shape::Leaf && node != 0 {
                self.first[node as usize] = node;
                continue;
            }
            let mut next = node;
            let mut whole = node != 0;
            // From the last child back, each ends where the one after it begins.
            for child in tree.children(NodeIndex(node)).rev() {
                self.parents[child.0 as usize] = node;
                let first = self.first[child.0 as usize];
                whole &= first != SPLIT && child.0 + 1 == next;
                next = first;
            }
            if whole {
                self.first[node as usize] = next;
            }
        }
    }

    /// The node and everything around it are written node by node.
    fn split_at(&mut self, node: NodeIndex) {
        let mut around = node.0 as usize;
        while self.first[around] != SPLIT {
            self.first[around] = SPLIT;
            around = self.parents[around] as usize;
        }
    }

    fn get(&self, node: NodeIndex) -> Option<u32> {
        self.first.get(node.0 as usize).copied().filter(|&first| first != SPLIT)
    }
}

// ------------------------------------------------------------------------------------------------------------- uses

/// A piece of the declaration's tree: the node when `to` is 0, else its child slots `from..to`, since an operand of a
/// flat chain or a `limit` clause of a form is no node of its own.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Piece {
    pub node: NodeIndex,
    pub from: u32,
    pub to: u32,
}

/// One use of a template.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Use {
    /// What the expansion replaces.
    pub piece: Piece,
    pub copy: TemplateCopyId,
    /// The use's operands in `Expansion::operands`, one per parameter.
    pub operands: [u32; 2],
    /// The form's leading word or the operator, where a diagnostic about the template's own code points, R-272.
    pub word: TokenIndex,
    /// The one name a `for` binds, its loop's second label, R-230; the root for any other use.
    pub variable: NodeIndex,
}

/// A name a pattern of a use binds, R-212.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PatternName {
    pub pattern: NodeIndex,
    pub name: NodeIndex,
}

/// The uses in one declaration, by piece, and what is wrong with them: all the database keeps of an expansion. A
/// use's expansion id, R-273, is its position from 1, 0 being the user's own code.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Expansion {
    pub uses: Vec<Use>,
    pub operands: Vec<Piece>,
    /// By pattern, then in source order.
    pub names: Vec<PatternName>,
    /// Positioned in the declaration's copy.
    pub diagnostics: Vec<Diagnostic>,
    /// Whether a use stays as written, for a diagnostic of this expansion, of its template or of a file.
    pub incomplete: bool,
}

const _: () = assert!(size_of::<ParameterKind>() == 1);
const _: () = assert!(size_of::<Part>() == 12);
const _: () = assert!(size_of::<Splice>() == 8);
const _: () = assert!(size_of::<TemplateEntry>() == 16);
const _: () = assert!(size_of::<DeclaredTemplate>() == 64);
const _: () = assert!(size_of::<Site>() == 12);
const _: () = assert!(size_of::<Root>() == 8);
const _: () = assert!(size_of::<Need>() == 12);
const _: () = assert!(size_of::<Piece>() == 12);
const _: () = assert!(size_of::<PatternName>() == 8);
const _: () = assert!(size_of::<Use>() == 32);

impl Expansion {
    /// The expansion id of the use at `piece`.
    fn find(&self, piece: Piece) -> Option<u32> {
        self.uses.binary_search_by_key(&piece, |found| found.piece).ok().map(|index| index as u32 + 1)
    }

    fn get(&self, expansion: u32) -> Option<&Use> {
        self.uses.get((expansion as usize).checked_sub(1)?)
    }

    fn operand(&self, expansion: u32, parameter: u32) -> Option<Piece> {
        let range = self.get(expansion)?.operands;
        self.operands.get(range[0] as usize..range[1] as usize)?.get(parameter as usize).copied()
    }

    /// The names the pattern of a use binds.
    fn names_of(&self, pattern: NodeIndex) -> &[PatternName] {
        let from = self.names.partition_point(|bound| bound.pattern < pattern);
        let count = self.names[from..].partition_point(|bound| bound.pattern == pattern);
        &self.names[from..from + count]
    }
}

/// `and`, `or` or `not` when the operator is that word.
fn boolean_word(tree: &SyntaxTree, node: NodeIndex) -> Option<TokenKind> {
    let kind = tree.tokens.kind(tree.main_token(node));
    (tree.kind(node) == NodeKind::Operator && matches!(kind, TokenKind::And | TokenKind::Or | TokenKind::Not))
        .then_some(kind)
}

/// Whether the operator assigns, R-101, so what follows it is a value of its own.
fn assigns(syntax: &DeclarationSyntax, node: NodeIndex) -> bool {
    const ASSIGNMENTS: [&[u8]; 11] = [b"=", b"+=", b"-=", b"*=", b"/=", b"%=", b"&=", b"|=", b"^=", b"<<=", b">>="];
    syntax.tree.kind(node) == NodeKind::Operator
        && ASSIGNMENTS.contains(&token_text(syntax, syntax.tree.main_token(node)))
}

/// The slot after a chain's assignment, where its right side starts.
fn assigned_from(syntax: &DeclarationSyntax, chain: Piece) -> Option<u32> {
    (chain.from..chain.to)
        .find(|&slot| syntax.tree.slot(chain.node, slot as usize).is_some_and(|node| assigns(syntax, node)))
        .map(|slot| slot + 1)
}

/// The first token of a piece.
fn piece_token(tree: &SyntaxTree, piece: Piece) -> TokenIndex {
    let first = if piece.to == 0 { None } else { tree.slot(piece.node, piece.from as usize) };
    tree.main_token(first.unwrap_or(piece.node))
}

/// A whole node as a piece, a chain by all its slots, so each piece has one spelling.
fn piece_of(tree: &SyntaxTree, node: NodeIndex) -> Piece {
    let to = if tree.kind(node) == NodeKind::Chain { tree.slots(node).count() as u32 } else { 0 };
    Piece { node, from: 0, to }
}

/// Appends the names a pattern binds, R-212, in source order. A bare name is a constant's value where `is_constant`
/// says so, but in `.{ name }`, where it names the field it binds.
fn pattern_names(
    syntax: &DeclarationSyntax,
    pattern: NodeIndex,
    is_constant: impl Fn(NodeIndex) -> bool,
    names: &mut Vec<PatternName>,
) {
    let tree = &syntax.tree;
    // Each node with whether it stands in a `.{ }` itself.
    let mut inside = vec![(pattern, false)];
    while let Some((node, is_field)) = inside.pop() {
        let below = inside.len();
        match tree.kind(node) {
            NodeKind::Identifier if node_text(syntax, node) == b"_" => {}
            NodeKind::Identifier if is_field || !is_constant(node) => names.push(PatternName { pattern, name: node }),
            // `field as name` binds the name, a constant's or not.
            NodeKind::Rename => names.extend(tree.slot(node, 1).map(|name| PatternName { pattern, name })),
            NodeKind::WholePattern => {
                names.extend(tree.slot(node, 0).map(|name| PatternName { pattern, name }));
                inside.extend(tree.slot(node, 1).map(|pattern| (pattern, false)));
            }
            // `.variant(pattern)` and `.{ field = pattern, other }`.
            NodeKind::Call | NodeKind::Literal => inside.extend(tree.slot(node, 1).map(|items| (items, false))),
            NodeKind::Chain => {
                let chain = piece_of(tree, node);
                if let Some(from) = assigned_from(syntax, chain)
                    && from + 1 == chain.to
                {
                    inside.extend(tree.slot(node, from as usize).map(|value| (value, false)));
                }
            }
            NodeKind::ItemList => inside.extend(tree.children(node).map(|item| (item, true))),
            NodeKind::Tuple | NodeKind::Paren | NodeKind::ArgumentList => {
                inside.extend(tree.children(node).map(|item| (item, false)));
            }
            _ => {}
        }
        inside[below..].reverse();
    }
}

/// Whether a declaration is a `const` or a `let`, by its first token but `pub`.
fn declares_constant(tree: &SyntaxTree, declaration: NodeIndex) -> bool {
    let mut tokens = (tree.main_token(declaration).0..).map(|token| tree.tokens.kind(TokenIndex(token)));
    tokens.find(|&kind| !kind.is_trivia() && kind != TokenKind::Pub) == Some(TokenKind::Const)
}

/// The `mut` of `let mut pattern`, which covers every name of the pattern.
fn declares_mutable(tree: &SyntaxTree, declaration: NodeIndex) -> bool {
    let name = tree.slot(declaration, 0).map_or(0, |name| tree.main_token(name).0);
    (tree.main_token(declaration).0..name).any(|token| tree.tokens.kind(TokenIndex(token)) == TokenKind::Mut)
}

/// The names the patterns over a value of a file's declarations bind, `const (width, height) := size;`, sorted: its
/// declaration table holds none of them, and those of a scope pattern, `const .{ println } := scope "std/io";`, as
/// aliases.
pub(crate) fn destructured_names_build(db: Db<'_>, file: SourceFile) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    // An outline holds no pattern.
    if queries::is_outlined(db, file) {
        return found;
    }
    for entry in &queries::scope_declarations(db, file).entries {
        if entry.name[0] != entry.name[1] || entry.kind == DeclarationKind::Function {
            continue;
        }
        let Some(syntax) = queries::declaration_syntax(db, entry.declaration) else { continue };
        let pattern = declaration_in(&syntax.tree).and_then(|declaration| syntax.tree.slot(declaration, 0));
        let mut names = Vec::new();
        if let Some(pattern) = pattern {
            pattern_names(&syntax, pattern, |_| false, &mut names);
        }
        found.extend(names.iter().map(|bound| bound_text(&syntax, bound.name).to_vec()));
    }
    found.sort_unstable();
    found
}

/// The name a `PatternName` or a `$name` parameter binds.
fn bound_text(syntax: &DeclarationSyntax, name: NodeIndex) -> &[u8] {
    token_text(syntax, syntax.tree.last_token(name))
}

/// The scratch of one declaration's expansion, one per thread and reused, COMPILER_SPEC, Data-oriented layout.
#[derive(Default)]
struct Scratch {
    used: Skeleton,
    operands: Vec<Piece>,
    /// The boolean operators of the chain being split.
    words: Vec<BooleanWord>,
    conditions: Vec<Piece>,
    runs: Runs,
    steps: Vec<Step>,
    results: Vec<u32>,
}

/// `and`, `or` or `not` in a chain.
#[derive(Clone, Copy)]
struct BooleanWord {
    slot: u32,
    token: TokenIndex,
    kind: TokenKind,
}

const _: () = assert!(size_of::<BooleanWord>() == 12);

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

/// The room a list of a thread's scratch takes with its first use, so that a thread makes one call to the allocator for
/// each list and none as the declarations it meets grow: more than the nodes of almost any one of them.
pub(crate) const SCRATCH_ITEMS: usize = 1024;

/// Gives a list of a thread's scratch its room, once.
pub(crate) fn scratch_reserve<Item>(list: &mut Vec<Item>) {
    if list.capacity() == 0 {
        list.reserve_exact(SCRATCH_ITEMS);
    }
}

/// What a finder reads.
#[derive(Clone)]
enum Reading<'syntax> {
    /// A declaration as written, all but its quotes, whose forms expand where their macro's result does.
    Written,
    /// The tokens of a template's quote, for the templates it needs and its own errors.
    Quote(Range<u32>),
    /// A core tree's forms that templates of expansions past the given one wrote, whose errors the template's own
    /// declaration reports.
    Again(&'syntax Expanded, u32),
}

/// Finds the uses in one tree.
struct UseFinder<'syntax, 'db> {
    db: Db<'db>,
    /// The scope the tree's own names are of.
    file: SourceFile,
    syntax: &'syntax DeclarationSyntax,
    reading: Reading<'syntax>,
    /// The table last asked and the scope it is of.
    table: (SourceFile, Arc<TemplateTable>),
    /// The macros last asked for and the scope that sees them, `None` before the first call.
    macros: Option<(SourceFile, Arc<MacroNames>)>,
    expansion: Expansion,
    needs: Vec<Need>,
    /// `TemplateNeeds::patterns`.
    patterns: Vec<NodeIndex>,
    /// `TemplateNeeds::awaits`.
    awaits: Option<&'static str>,
    scratch: Scratch,
    /// The constants of its blocks and functions, once `scratch.runs` holds this declaration's parents, which only a
    /// pattern asks for.
    constants: Option<Vec<LocalConstant>>,
}

/// A name a `const` declares in a block, or a function's `$name`.
#[derive(Clone, Copy)]
struct LocalConstant {
    around: NodeIndex,
    mark: u32,
    name: NodeIndex,
}

const _: () = assert!(size_of::<LocalConstant>() == 12);

/// The uses in the declaration, `None` when it has no copy, is a template itself or a macro, whose own calls of macros
/// run, R-255, or holds a syntax error, whose diagnostic is its one report, R-380.
pub(crate) fn expansion_build(db: Db<'_>, declaration: Declaration) -> Option<Expansion> {
    let file = declaration.file(db);
    if queries::is_template(db, declaration) || queries::is_macro(db, declaration) {
        return None;
    }
    let syntax = queries::declaration_syntax(db, declaration).filter(|syntax| syntax.fault == SyntaxFault::None)?;
    let expansion = copy_expansion_build(db, file, &syntax);
    harness::log!(Level::Debug, "expand.declaration", expansion.uses.len() as u64, expansion.operands.len() as u64);
    Some(expansion)
}

/// The uses in a copy without a syntax error of a declaration of `file`, one the database need not hold.
pub(crate) fn copy_expansion_build(db: Db<'_>, file: SourceFile, syntax: &DeclarationSyntax) -> Expansion {
    if queries::prelude_templates(db).is_empty() {
        // `language/core` did not load, which is its one diagnostic, R-380.
        return Expansion { incomplete: true, ..Expansion::default() };
    }
    let mut finder = UseFinder::new(db, file, syntax, Reading::Written);
    finder.uses_find();
    finder.finish()
}

impl<'syntax, 'db> UseFinder<'syntax, 'db> {
    fn new(db: Db<'db>, file: SourceFile, syntax: &'syntax DeclarationSyntax, reading: Reading<'syntax>) -> Self {
        Self {
            db,
            file,
            syntax,
            reading,
            table: (file, queries::template_table(db, file)),
            macros: None,
            expansion: Expansion::default(),
            needs: Vec::new(),
            patterns: Vec::new(),
            awaits: None,
            scratch: SCRATCH.take(),
            constants: None,
        }
    }

    fn finish(self) -> Expansion {
        let mut expansion = self.expansion;
        SCRATCH.set(self.scratch);
        expansion.uses.sort_unstable_by_key(|found| found.piece);
        // `conditions_fit` reads an operand's entries as one run, which finds the uses inside each entry again.
        expansion.uses.dedup_by_key(|found| found.piece);
        expansion.names.sort_by_key(|bound| bound.pattern);
        expansion.diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
        expansion.incomplete |= !expansion.diagnostics.is_empty();
        expansion
    }

    /// The expansion that wrote a token, 0 for the tree's own.
    fn mark(&self, token: TokenIndex) -> u32 {
        match self.reading {
            Reading::Again(core, _) => core.origins.get(token.0 as usize).map_or(0, |origin| origin.expansion),
            _ => 0,
        }
    }

    /// The scope a token's names are of: its template's, or the tree's own.
    fn scope_of(&self, token: TokenIndex) -> SourceFile {
        match self.reading {
            Reading::Again(core, _) => {
                let written_by = core.expansions.get((self.mark(token) as usize).wrapping_sub(1));
                written_by.map_or(self.file, |expanded| expanded.template.file(self.db))
            }
            _ => self.file,
        }
    }

    /// Finds every use the reading takes.
    fn uses_find(&mut self) {
        let syntax = self.syntax;
        let tree = &syntax.tree;
        // The outermost quotes, in order: one inside another is stored before it.
        let mut quotes: Vec<Range<u32>> = Vec::new();
        for node in (0..tree.count()).map(NodeIndex).filter(|&node| tree.kind(node) == NodeKind::Quote) {
            let quote = tokens_of(tree, node);
            while quotes.last().is_some_and(|inner| inner.start >= quote.start) {
                quotes.pop();
            }
            quotes.push(quote);
        }
        let in_quote = |token: TokenIndex| {
            let after = quotes.partition_point(|quote| quote.start <= token.0);
            after > 0 && quotes[after - 1].contains(&token.0)
        };
        // A chain is stored before the node around it, which says how it splits: the last one waits for that.
        let mut chain: Option<NodeIndex> = None;
        for node in (1..tree.count()).chain(0..1).map(NodeIndex) {
            let kind = tree.kind(node);
            if let Some(chain) = chain.take() {
                match kind {
                    _ if holds_let(tree, chain) => self.let_chain(chain),
                    NodeKind::LetOperand if tree.slot(node, 1) == Some(chain) => self.let_value(chain),
                    NodeKind::Requires if tree.slot(node, 0) == Some(chain) => self.conjunction(piece_of(tree, chain)),
                    _ => {
                        let whole = piece_of(tree, chain);
                        self.boolean(Piece { from: assigned_from(syntax, whole).unwrap_or(whole.from), ..whole });
                    }
                }
            }
            if !matches!(kind, NodeKind::Chain | NodeKind::Form | NodeKind::Declaration | NodeKind::Call) {
                continue;
            }
            // A chain's operators are of one writer, whose operands never join it.
            let written = match kind {
                NodeKind::Chain => {
                    let operators = || tree.children(node).filter(|&child| tree.kind(child) == NodeKind::Operator);
                    let first = operators().next();
                    // But the entries of a condition, among which an operand's own `and`s stand, `SiteKind::Entries`.
                    match self.reading {
                        Reading::Again(_, before) if holds_let(tree, node) => {
                            operators().find(|&child| self.mark(tree.main_token(child)) > before).or(first)
                        }
                        _ => first,
                    }
                }
                // A call is its parentheses' writer's, whose callee may be an operand.
                NodeKind::Call => tree.slot(node, 1),
                _ => Some(node),
            };
            let word = tree.main_token(written.unwrap_or(node));
            let is_read = match &self.reading {
                Reading::Written => !in_quote(word),
                Reading::Quote(quote) => quote.contains(&word.0),
                Reading::Again(_, before) => self.mark(word) > *before && !in_quote(word),
            };
            match kind {
                _ if !is_read => {}
                NodeKind::Chain => {
                    self.symbols_check(node);
                    chain = Some(node);
                }
                NodeKind::Form => self.form(node),
                NodeKind::Call => self.call(node),
                NodeKind::Declaration if tree.slot(node, 4).is_some() => self.let_else(node),
                _ => {}
            }
        }
    }

    /// The table of the scope that wrote the token.
    fn table_at(&mut self, token: TokenIndex) -> Arc<TemplateTable> {
        let scope = self.scope_of(token);
        if self.table.0 != scope {
            self.table = (scope, queries::template_table(self.db, scope));
        }
        self.table.1.clone()
    }

    /// Stops at what a later phase brings; a template's quote is read on, whose declaration then reports the phase.
    #[track_caller]
    fn waits(&mut self, phase: &'static str) {
        if !matches!(self.reading, Reading::Quote(_)) {
            harness::not_supported(phase);
        }
        self.awaits.get_or_insert(phase);
    }

    /// The template the use read last is of, by the table of the scope that wrote its word.
    fn template_of_use(&self, table: &TemplateTable) -> Option<TemplateEntry> {
        let declaration = table.template_fitting(self.db, self.file, &self.scratch.used)?;
        let template = queries::template(self.db, declaration)?;
        Some(TemplateEntry { declaration, template })
    }

    /// A chain that uses a symbol a program's own operator declares folds by its precedence group first, R-269.
    fn symbols_check(&mut self, chain: NodeIndex) {
        let tree = &self.syntax.tree;
        for operator in tree.children(chain).filter(|&node| tree.kind(node) == NodeKind::Operator) {
            let token = tree.main_token(operator);
            let table = self.table_at(token);
            let symbol = token_text(self.syntax, token);
            // A plain function's symbol folds by its group and is the checker's.
            if table.declares_symbol(symbol)
                && table.known_by(symbol).any(|known| !is_function(self.db, known.declaration))
            {
                self.waits("P1b");
            }
        }
    }

    fn error(&self, token: TokenIndex, message: impl Into<String>, label: &str) -> Diagnostic {
        let diagnostic = Diagnostic::error(Code::UnexpectedToken, message);
        match self.reading {
            Reading::Again(core, _) => diagnostic.with_primary(core.place(token), label),
            _ => {
                let range = self.syntax.tree.tokens.range(token);
                diagnostic.with_primary(Span::new(FileId(0), range.start, range.end), label)
            }
        }
    }

    /// Where these tokens stand side by side in the declaration's copy, `None` where a template wrote or moved one.
    fn written_bytes(&self, first: TokenIndex, last: TokenIndex) -> Option<[u32; 2]> {
        let tokens = &self.syntax.tree.tokens;
        let [start, end] = [tokens.range(first).start, tokens.range(last).end];
        let Reading::Again(core, _) = self.reading else { return Some([start, end]) };
        let moved = |token: u32| core.origins[token as usize].start.wrapping_sub(tokens.starts[token as usize]);
        let shift = moved(first.0);
        let stands = |token: u32| core.origins[token as usize].expansion == 0 && moved(token) == shift;
        (first.0..=last.0).all(stands).then(|| [start.wrapping_add(shift), end.wrapping_add(shift)])
    }

    /// The operators of the value after a `let pattern :=`, which ends at an `and`, R-276.
    fn let_value(&mut self, chain: NodeIndex) {
        if !self.let_refuses_or(chain) {
            self.boolean(piece_of(&self.syntax.tree, chain));
        }
    }

    /// The operators inside each entry of a form's conditions, plain ones and `let pattern := value` in any order,
    /// whose `and`s join the entries of its core's guard, R-276. The first entry is the core `switch`'s own.
    fn let_chain(&mut self, chain: NodeIndex) {
        let tree = &self.syntax.tree;
        let entries = piece_of(tree, chain);
        let mut conditions = std::mem::take(&mut self.scratch.conditions);
        guard_conditions(tree, entries, &mut conditions);
        let misplaced = conditions.iter().find_map(|&entry| let_misplaced(tree, entry));
        self.scratch.conditions = conditions;
        if let Some(entry) = misplaced {
            let message = "a `let pattern := value` is a whole condition, joined to the others by `and` alone";
            let diagnostic = self.error(tree.main_token(entry), message, "may leave the pattern's names unbound");
            self.expansion.diagnostics.push(diagnostic);
            return;
        }
        if !self.let_refuses_or(chain) {
            self.conjunction(entries);
        }
    }

    /// Reports a top-level `or` beside a `let pattern :=`, which needs parentheses, R-276.
    fn let_refuses_or(&mut self, chain: NodeIndex) -> bool {
        let tree = &self.syntax.tree;
        let or = tree.children(chain).find(|&node| boolean_word(tree, node) == Some(TokenKind::Or));
        let Some(or) = or.map(|node| tree.main_token(node)) else { return false };
        // The parentheses go around the entry the `or` stands in.
        let mut conditions = std::mem::take(&mut self.scratch.conditions);
        guard_conditions(tree, piece_of(tree, chain), &mut conditions);
        let children = |entry: &Piece| [entry.from, entry.to - 1].map(|slot| tree.slot(chain, slot as usize));
        let around = conditions.iter().map(children).find_map(|ends| {
            let [Some(first), Some(last)] = ends else { return None };
            (tree.last_token(last) >= or).then(|| self.written_bytes(tree.main_token(first), tree.last_token(last)))
        });
        self.scratch.conditions = conditions;
        let mut diagnostic = self
            .error(or, "an `or` beside `let pattern := value` needs parentheses", "joins neither value nor guard")
            .with_help("match on the `or` in parentheses");
        for (position, text) in around.flatten().into_iter().flatten().zip(["(", ")"]) {
            let at = Span::new(FileId(0), position, position);
            diagnostic = diagnostic.with_edit(Applicability::Suggested, at, text);
        }
        self.expansion.diagnostics.push(diagnostic);
        true
    }

    /// The operators inside each entry of a conjunction, whose own `and`s are its core's, R-276, R-240.
    fn conjunction(&mut self, entries: Piece) {
        let mut conditions = std::mem::take(&mut self.scratch.conditions);
        guard_conditions(&self.syntax.tree, entries, &mut conditions);
        for &condition in &conditions {
            self.boolean(condition);
        }
        self.scratch.conditions = conditions;
    }

    /// Whether a bare name in a pattern is a constant's, R-212: a `const` of a block around it, of its file, or one
    /// the prelude gives every file. A function's `$name` is one only when it takes a value, which generic functions
    /// bring.
    fn is_constant(&self, name: NodeIndex) -> bool {
        let tree = &self.syntax.tree;
        let text = node_text(self.syntax, name);
        let mark = self.mark(tree.main_token(name));
        let constants = self.constants.as_deref().unwrap_or_default();
        let mut around = name;
        while around != SyntaxTree::ROOT {
            around = NodeIndex(self.scratch.runs.parents[around.0 as usize]);
            if !matches!(tree.kind(around), NodeKind::Block | NodeKind::Function) {
                continue;
            }
            let found = constants.binary_search_by(|known| {
                (known.around, known.mark, bound_text(self.syntax, known.name)).cmp(&(around, mark, text))
            });
            match tree.kind(around) {
                _ if found.is_err() => {}
                NodeKind::Function => harness::not_supported("P5"),
                _ => return true,
            }
        }
        let scope = self.scope_of(tree.main_token(name));
        let text = std::str::from_utf8(text).unwrap_or_default();
        !queries::names_of(self.db, scope, text).named(text).is_empty()
            || queries::destructured_names(self.db, scope)
                .binary_search_by(|known| known.as_slice().cmp(text.as_bytes()))
                .is_ok()
            || queries::prelude(self.db).is_some_and(|prelude| {
                let names = queries::names_of(self.db, prelude, text);
                names.named(text).any(|position| names.ordered(position).public)
            })
    }

    /// Every `const` of a block and `$name` of a function, by what is around it, its mark and its text.
    fn constants_find(&self) -> Vec<LocalConstant> {
        let tree = &self.syntax.tree;
        let mut found = Vec::new();
        let mut names = Vec::new();
        for around in (0..tree.count()).map(NodeIndex) {
            names.clear();
            match tree.kind(around) {
                NodeKind::Block => {
                    let declared = tree.children(around).filter(|&statement| {
                        tree.kind(statement) == NodeKind::Declaration && declares_constant(tree, statement)
                    });
                    for pattern in declared.filter_map(|statement| tree.slot(statement, 0)) {
                        pattern_names(self.syntax, pattern, |_| false, &mut names);
                    }
                }
                NodeKind::Function => {
                    let parameters = tree.slot(around, 1).into_iter().flat_map(|list| tree.children(list));
                    let given = parameters.filter_map(|parameter| tree.slot(parameter, 0));
                    let given = given.filter(|&name| tree.kind(name) == NodeKind::CompileTime);
                    names.extend(given.map(|name| PatternName { pattern: name, name }));
                }
                _ => continue,
            }
            let constant = |bound: &PatternName| LocalConstant {
                around,
                mark: self.mark(tree.last_token(bound.name)),
                name: bound.name,
            };
            found.extend(names.iter().map(constant));
        }
        let text = |constant: &LocalConstant| bound_text(self.syntax, constant.name);
        found.sort_by(|left, right| (left.around, left.mark, text(left)).cmp(&(right.around, right.mark, text(right))));
        found
    }

    /// Appends the names a use's pattern binds and gives them.
    fn pattern_bind(&mut self, pattern: NodeIndex) -> Range<usize> {
        if self.constants.is_none() {
            self.scratch.runs.parents_find(&self.syntax.tree);
            self.constants = Some(self.constants_find());
        }
        let from = self.expansion.names.len();
        let mut names = std::mem::take(&mut self.expansion.names);
        pattern_names(self.syntax, pattern, |name| self.is_constant(name), &mut names);
        self.expansion.names = names;
        from..self.expansion.names.len()
    }

    /// Starts the skeleton and the operands of a use, which `record` ends.
    fn begin(&mut self) {
        self.scratch.used.parts.clear();
        self.scratch.used.text.clear();
        self.scratch.operands.clear();
    }

    fn word(&mut self, word: &[u8]) {
        self.scratch.used.word(word);
    }

    fn operand(&mut self, kind: PartKind, operand: Piece) {
        self.scratch.used.hole(kind);
        self.scratch.operands.push(operand);
    }

    /// Records the use begun of the template that fits, or reports that none does.
    fn record(&mut self, piece: Piece, word: TokenIndex) {
        let table = self.table_at(word);
        let found = self.template_of_use(&table);
        let used = &self.scratch.used;
        let Some(entry) = found else {
            // A scope that did not load may declare it, and what a template wrote is its declaration's error.
            // But a `let` it was handed makes the form another.
            let is_written = !matches!(self.reading, Reading::Again(..));
            let is_missed = is_written || self.lets_handed(piece.node, word);
            // A function that some type has attached, R-192, the checker finds by the types of the operands.
            let written = check::operator_name_key(&used.written());
            if is_missed && !check::attached_named(self.db, &written).is_empty() {
                return;
            }
            // A form that no use reaches has its error where it is declared.
            let is_unreached = |known: &DeclaredTemplate| {
                check::form_unreached(&known.skeleton.written(), Span::new(FileId(0), 0, 0)).is_some()
            };
            let is_reported = table.is_unparsed(self.db, used.first_word())
                || table.known_by(used.first_word()).any(is_unreached)
                || form_lost(self.db, self.scope_of(word));
            if is_missed && !is_reported {
                match self.undeclared(&table, word) {
                    Ok(diagnostic) => self.expansion.diagnostics.push(diagnostic),
                    Err(phase) => self.waits(phase),
                }
            }
            self.expansion.incomplete = true;
            return;
        };
        if self.expands(entry.declaration, &entry.template, word) {
            self.use_push(piece, word, entry.declaration, &entry.template);
        }
    }

    /// Whether a use of the template is expanded here; one in a template's quote is what that template needs.
    fn expands(&mut self, declaration: Declaration, template: &Template, word: TokenIndex) -> bool {
        match &template.fault {
            Some(Fault::Later(phase)) => {
                self.waits(phase);
                return false;
            }
            Some(Fault::Function) => return false,
            _ if matches!(self.reading, Reading::Quote(_)) => {
                let range = self.syntax.tree.tokens.range(word);
                self.needs.push(Need { template: declaration, word: [range.start, range.end] });
                let taken = template.parameters.iter().zip(&self.scratch.operands);
                let taken = taken.filter(|&(&kind, _)| kind == ParameterKind::Pattern);
                self.patterns.extend(taken.map(|(_, operand)| operand.node));
                return false;
            }
            Some(Fault::Broken(_)) => {
                self.expansion.incomplete = true;
                return false;
            }
            None if template.holds_uses => {
                let cycle = queries::template_cycle(self.db, declaration);
                if cycle.stays {
                    self.expansion.incomplete = true;
                    return false;
                }
                if let Some(phase) = cycle.awaits {
                    self.waits(phase);
                    return false;
                }
            }
            None => {}
        }
        true
    }

    /// Records the use begun of this template.
    fn use_push(&mut self, piece: Piece, word: TokenIndex, declaration: Declaration, template: &Arc<Template>) {
        let tree = &self.syntax.tree;
        let is_for = self.scratch.used.leading() == b"for";
        // An operand of `and`, `or` and `not` is found with its chain, which holds no `let` of its own.
        let is_form = tree.kind(piece.node) == NodeKind::Form;
        let mut shape = 0;
        let mut variable = SyntaxTree::ROOT;
        for (index, &kind) in template.parameters.iter().enumerate() {
            let operand = self.scratch.operands[index];
            let operand_shape = if kind == ParameterKind::Pattern {
                let names = self.pattern_bind(operand.node);
                if is_for && names.len() == 1 && self.expansion.names[names.start].name == operand.node {
                    variable = operand.node;
                }
                match names.len() {
                    0 => OperandShape::Block,
                    1 => OperandShape::Single,
                    _ => OperandShape::Compound,
                }
            } else {
                match tree.kind(operand.node) {
                    NodeKind::Block => OperandShape::Block,
                    _ if is_form && piece_holds_let(tree, operand) => OperandShape::Conditions,
                    // What its macro returns stands there.
                    _ if self.call_of(operand).is_some_and(|call| self.macro_of(call).is_some()) => {
                        OperandShape::Compound
                    }
                    NodeKind::Chain if operand.to == operand.from + 1 => OperandShape::Single,
                    NodeKind::Chain | NodeKind::Form | NodeKind::Switch | NodeKind::Loop | NodeKind::Function => {
                        OperandShape::Compound
                    }
                    _ => OperandShape::Single,
                }
            };
            shape |= (operand_shape as u32) << (2 * index);
        }
        let start = self.expansion.operands.len() as u32;
        self.expansion.operands.extend_from_slice(&self.scratch.operands);
        for index in (0..template.parameters.len() as u32).filter(|_| is_form) {
            let operand = self.scratch.operands[index as usize];
            let is_let = shape_of(shape, index) == OperandShape::Conditions;
            if (is_let || operand.from > 0) && !self.conditions_fit(template, index, operand, is_let) {
                self.expansion.incomplete = true;
                return;
            }
        }
        let copy = queries::template_copy_id(self.db, declaration, shape);
        let operands = [start, self.expansion.operands.len() as u32];
        self.expansion.uses.push(Use { piece, copy, operands, word, variable });
    }

    /// Whether the template puts the entries after a condition's first where they can stand, and finds the uses they
    /// are where they are no entries: their `and`s join a guard's or a condition's entries, R-276, and are the operator
    /// anywhere else, R-101, where a `let` among them is an error.
    fn conditions_fit(&mut self, template: &Template, parameter: u32, operand: Piece, is_let: bool) -> bool {
        let quoted = &template.syntax.tree;
        let mut runs = Runs::default();
        runs.parents_find(quoted);
        let parent = |node: NodeIndex| NodeIndex(runs.parents[node.0 as usize]);
        let chains = chains_with_let(quoted, parent);
        let holds_let = |chain: NodeIndex| chains.binary_search(&chain).is_ok();
        let splices = template.splices.iter().filter(|splice| splice.parameter == parameter);
        let mut joins = template.parameters[parameter as usize] != ParameterKind::Eager || !is_let;
        let mut is_operator = false;
        for splice in splices {
            let around = parent(splice.node);
            let is_entry = quoted.kind(around) == NodeKind::Chain && is_entry(quoted, around, splice.node);
            // The conditions of a form of the quote's, which reads the entries itself.
            let is_condition = |node: NodeIndex| quoted.kind(parent(node)) == NodeKind::Form;
            joins &= quoted.kind(around) == NodeKind::Guard
                || is_condition(splice.node)
                || (is_entry && (is_condition(around) || holds_let(around)));
            is_operator |= quoted.kind(around) != NodeKind::Guard && !(is_entry && holds_let(around));
        }
        if is_let && !joins {
            let tree = &self.syntax.tree;
            let slots = (operand.from..operand.to).filter_map(|slot| tree.slot(operand.node, slot as usize));
            let entry = slots.into_iter().find(|&node| tree.kind(node) == NodeKind::LetOperand);
            let message = format!("`{}` takes no `let pattern := value` here", template.skeleton.written());
            let at = tree.main_token(entry.unwrap_or(operand.node));
            let diagnostic = self.error(at, message, "its quote puts this where no condition stands");
            self.expansion.diagnostics.push(diagnostic);
            return false;
        }
        if !is_let && is_operator {
            // `boolean` writes over the operands, which `record` is done with.
            let operands = std::mem::take(&mut self.scratch.operands);
            self.boolean(operand);
            self.scratch.operands = operands;
        }
        true
    }

    /// Whether a `let` of the form was written by another than its `word`, as an operand it was handed.
    fn lets_handed(&self, form: NodeIndex, word: TokenIndex) -> bool {
        let tree = &self.syntax.tree;
        let holds = |operand: &Piece| {
            // The pattern of a leading `let`, or an entry after it.
            let slots = (operand.from..operand.to).filter_map(|slot| tree.slot(operand.node, slot as usize));
            let mut lets = slots.filter(|&node| tree.kind(node) == NodeKind::LetOperand);
            lets.any(|node| self.mark(tree.main_token(node)) != self.mark(word))
        };
        self.scratch.operands.iter().any(holds)
            || (tree.kind(form) == NodeKind::Form
                && tree.children(form).any(|slot| {
                    let first = if tree.kind(slot) == NodeKind::Chain { tree.slot(slot, 0) } else { Some(slot) };
                    first.is_some_and(|it| {
                        tree.kind(it) == NodeKind::LetOperand && self.mark(tree.main_token(it)) != self.mark(word)
                    })
                }))
    }

    /// The error of a use no declared form fits, or the phase that brings its form.
    fn undeclared(&self, table: &TemplateTable, word: TokenIndex) -> Result<Diagnostic, &'static str> {
        let used = &self.scratch.used;
        let name = String::from_utf8_lossy(used.leading()).into_owned();
        let declared: Vec<String> = table
            .known_by(used.first_word())
            .filter(|known| known.skeleton.leading() == used.leading())
            .map(|known| format!("`{}`", known.skeleton.written()))
            .collect();
        if declared.is_empty() && self.syntax.tree.tokens.kind(word).is_keyword() {
            // `tail` is a call the backend holds to its promise, R-390, and `unroll for` a macro.
            let is_tail = self.syntax.tree.tokens.kind(word) == TokenKind::Tail;
            return Err(if is_tail { "P3" } else { "P5" });
        }
        if declared.is_empty()
            && let Some(diagnostic) = self.operand_misplaced()
        {
            return Ok(diagnostic);
        }
        let diagnostic = self.error(word, format!("no form `{}` is declared", used.written()), "this form");
        if declared.is_empty() {
            let help = format!("import the scope that declares a form of `{name}`, or declare one");
            return Ok(diagnostic.with_help(help));
        }
        Ok(diagnostic.with_note(format!("the forms of `{name}` are {}", declared.join(", "))))
    }

    /// The error of a use that no form starts like and whose one operand starts one by its spaces alone, R-257: at the
    /// `+` of `left +right` or the `.` of `start .ticks`.
    fn operand_misplaced(&self) -> Option<Diagnostic> {
        let tree = &self.syntax.tree;
        let [operand] = self.scratch.operands[..] else { return None };
        let used = self.scratch.used.written();
        let slot = if operand.to == 0 { None } else { tree.slot(operand.node, operand.from as usize) };
        let first = tree.main_token(slot.unwrap_or(operand.node));
        let symbol = String::from_utf8_lossy(token_text(self.syntax, first));
        let kind = tree.tokens.kind(first);
        if kind != TokenKind::Dot && kind != TokenKind::Symbol {
            return None;
        }
        let (found, help) = if kind == TokenKind::Dot {
            ("starts an operand", "a `.` that touches what stands on its left reads a member".to_owned())
        } else {
            ("is a prefix operator", format!("a space on both sides makes it infix, ` {symbol} `"))
        };
        let message =
            format!("`{symbol}` touches only what follows it, so it {found}, and no form `{used}` is declared");
        Some(self.error(first, message, found).with_help(help))
    }

    /// The call an operand is, alone.
    fn call_of(&self, operand: Piece) -> Option<NodeIndex> {
        let tree = &self.syntax.tree;
        let node = match tree.kind(operand.node) {
            NodeKind::Chain if operand.to == operand.from + 1 => tree.slot(operand.node, operand.from as usize)?,
            _ => operand.node,
        };
        (tree.kind(node) == NodeKind::Call).then_some(node)
    }

    /// The macro a call expands, looked up in the scope that wrote its callee.
    fn macro_of(&mut self, call: NodeIndex) -> Option<Declaration> {
        let callee = self.syntax.tree.slot(call, 0)?;
        let scope = self.scope_of(self.syntax.tree.main_token(callee));
        let known = self.macros.take().filter(|known| known.0 == scope);
        let (_, macros) = self.macros.insert(known.unwrap_or_else(|| (scope, queries::macro_names(self.db, scope))));
        macro_called(self.db, scope, macros, self.syntax, call)
    }

    /// `twice(part)` of a macro called by its name, R-255; any other call is the checker's.
    fn call(&mut self, node: NodeIndex) {
        let tree = &self.syntax.tree;
        let (Some(callee), Some(list)) = (tree.slot(node, 0), tree.slot(node, 1)) else { return };
        let Some(declaration) = self.macro_of(node) else { return };
        let Some(template) = queries::template(self.db, declaration) else { return };
        self.begin();
        for argument in tree.children(list) {
            let argument = piece_of(tree, argument);
            // `name = value`, R-063.
            if tree.kind(argument.node) == NodeKind::Chain && assigned_from(self.syntax, argument).is_some() {
                self.waits("P5");
                return;
            }
            self.scratch.operands.push(argument);
        }
        let word = tree.main_token(callee);
        let (given, taken) = (self.scratch.operands.len(), template.parameters.len());
        if template.fault.is_none() && given != taken {
            // One a template wrote whole is its declaration's error.
            let is_repeated =
                matches!(self.reading, Reading::Again(..)) && self.mark(word) == self.mark(tree.main_token(list));
            if !is_repeated {
                let message = format!("this macro takes {taken} arguments, given {given}");
                let mut diagnostic = self.error(word, message, "called here");
                diagnostic.code = Code::ArgumentsInvalid;
                self.expansion.diagnostics.push(diagnostic);
            }
            self.expansion.incomplete = true;
            return;
        }
        if self.depth_fits(tree.main_token(list), &template) && self.expands(declaration, &template, word) {
            self.use_push(piece_of(tree, node), word, declaration, &template);
        }
    }

    /// Whether a call of the template, by its opening parenthesis, stands at most `CALL_DEPTH_MAX` calls deep, each in
    /// what the one before returned, or the error that shows them, R-274.
    fn depth_fits(&mut self, opening: TokenIndex, template: &Template) -> bool {
        let Reading::Again(core, _) = self.reading else { return true };
        let around = std::iter::successors(core.expansion(self.mark(opening)), |inner| core.expansion(inner.outer));
        let mut calls: Vec<Declaration> =
            around.map(|expanded| expanded.template).filter(|&outer| queries::is_macro(self.db, outer)).collect();
        if calls.len() < CALL_DEPTH_MAX {
            return true;
        }
        let place = core.place(opening);
        self.expansion.incomplete = true;
        // A macro that places a call twice passes the bound twice, at one call of the source.
        let is_same = |known: &Diagnostic| {
            known.code == Code::NestingTooDeep && known.primary().is_some_and(|label| label.span == place)
        };
        if self.expansion.diagnostics.iter().any(is_same) {
            return false;
        }
        calls.reverse();
        let message =
            format!("calls of macros expand past {CALL_DEPTH_MAX} levels, each in what the one before returned");
        let mut diagnostic = Diagnostic::error(Code::NestingTooDeep, message).with_primary(place, "called here");
        for (index, &call) in calls.iter().enumerate() {
            let name = queries::template(self.db, call).map(|template| template.written()).unwrap_or_default();
            diagnostic = diagnostic.with_note(format!("level {} is `{name}`", index + 1));
        }
        let refused = format!("level {} would be `{}`", calls.len() + 1, template.written());
        self.expansion.diagnostics.push(diagnostic.with_note(refused));
        false
    }

    /// `if a { } else { }`, and every form its leading word opens, R-270.
    fn form(&mut self, node: NodeIndex) {
        let syntax = self.syntax;
        let tree = &syntax.tree;
        self.begin();
        let mut index = 0;
        while let Some(slot) = tree.slot(node, index) {
            index += 1;
            match tree.kind(slot) {
                NodeKind::Word => {
                    let word = token_text(syntax, tree.main_token(slot));
                    self.word(word);
                    if let Some(label) = tree.slot(slot, 0) {
                        self.word(b":");
                        self.operand(PartKind::Operand, piece_of(tree, label));
                    }
                    if word == b"else" && !self.else_takes(tree.slot(node, index)) {
                        let taken = tree.slot(node, index).unwrap_or(slot);
                        let message = "an `else` takes a block or another `if`";
                        let diagnostic = self.error(tree.main_token(taken), message, "neither a block nor an `if`");
                        self.expansion.diagnostics.push(diagnostic);
                        return;
                    }
                }
                NodeKind::LetOperand => self.let_operand(slot),
                NodeKind::Chain if holds_let(tree, slot) => {
                    let entries = piece_of(tree, slot);
                    let is_and = |&at: &u32| {
                        let word = tree.slot(slot, at as usize).and_then(|node| boolean_word(tree, node));
                        word == Some(TokenKind::And)
                    };
                    // Without an `and` the `let` stands inside its condition, which `let_chain` reported.
                    let Some(and) = (entries.from..entries.to).find(is_and) else { return };
                    let first = Piece { to: and, ..entries };
                    match tree.slot(slot, 0).filter(|&first| tree.kind(first) == NodeKind::LetOperand) {
                        _ if let_misplaced(tree, first).is_some() => return,
                        Some(binding) => self.let_operand(binding),
                        None => self.operand(PartKind::Operand, first),
                    }
                    self.word(b"and");
                    self.operand(PartKind::Operand, Piece { from: and + 1, ..entries });
                }
                NodeKind::Chain if tree.tokens.kind(tree.main_token(node)) == TokenKind::With => {
                    self.replacement(piece_of(tree, slot));
                }
                NodeKind::Limit => {
                    self.word(b"limit");
                    let to = tree.children(slot).count() as u32;
                    self.operand(PartKind::Operand, Piece { node: slot, from: 0, to });
                }
                NodeKind::Block if !tree.is_short_body(slot) => self.operand(PartKind::Block, piece_of(tree, slot)),
                _ => self.operand(PartKind::Operand, piece_of(tree, slot)),
            }
        }
        self.record(piece_of(tree, node), tree.main_token(node));
    }

    /// `place = value` of a `with`, R-200; a run without a `=` is one operand, which no template takes.
    fn replacement(&mut self, run: Piece) {
        let syntax = self.syntax;
        let tree = &syntax.tree;
        let is_assignment = |&at: &u32| {
            let node = tree.slot(run.node, at as usize);
            node.is_some_and(|node| {
                tree.kind(node) == NodeKind::Operator && token_text(syntax, tree.main_token(node)) == b"="
            })
        };
        let Some(assignment) = (run.from..run.to).find(is_assignment) else {
            return self.operand(PartKind::Operand, run);
        };
        self.operand(PartKind::Operand, Piece { to: assignment, ..run });
        self.word(b"=");
        self.operand(PartKind::Operand, Piece { from: assignment + 1, ..run });
    }

    /// `let pattern := value` of a form.
    fn let_operand(&mut self, node: NodeIndex) {
        let tree = &self.syntax.tree;
        let (Some(pattern), Some(value)) = (tree.slot(node, 0), tree.slot(node, 1)) else { return };
        self.word(b"let");
        self.operand(PartKind::Operand, Piece { node: pattern, from: 0, to: 0 });
        self.word(b":=");
        self.operand(PartKind::Operand, piece_of(tree, value));
    }

    /// Whether an `else` takes this operand, R-061: a block or another `if`, which stands as its `switch` once an
    /// earlier pass wrote it. What any other form became is neither, whatever its template wrote. A template's own
    /// operand is judged at each use.
    fn else_takes(&self, operand: Option<NodeIndex>) -> bool {
        let tree = &self.syntax.tree;
        operand.is_some_and(|operand| {
            let written_by_if = match self.reading {
                Reading::Again(core, _) => core.stands_for_if(tree.main_token(operand)),
                _ => None,
            };
            match tree.kind(operand) {
                NodeKind::Block => written_by_if != Some(false),
                NodeKind::CompileTime => true,
                NodeKind::Form => {
                    tree.tokens.kind(tree.main_token(operand)) == TokenKind::If && written_by_if != Some(false)
                }
                NodeKind::Switch => written_by_if == Some(true),
                _ => false,
            }
        })
    }

    /// `let pattern := value else { ... };`.
    fn let_else(&mut self, node: NodeIndex) {
        let tree = &self.syntax.tree;
        let part = |slot: usize| tree.slot(node, slot);
        let (Some(pattern), Some(value), Some(otherwise)) = (part(0), part(2), part(4)) else { return };
        if let Some(declared) = part(1) {
            let message = "a `let` with an `else` takes its type from its value";
            let diagnostic = self.error(tree.main_token(declared), message, "a type beside a pattern");
            self.expansion.diagnostics.push(diagnostic);
            return;
        }
        self.begin();
        self.word(b"let");
        self.operand(PartKind::Operand, Piece { node: pattern, from: 0, to: 0 });
        self.word(b":=");
        self.operand(PartKind::Operand, piece_of(tree, value));
        self.word(b"else");
        self.operand(PartKind::Block, piece_of(tree, otherwise));
        self.record(Piece { node, from: 0, to: 0 }, tree.main_token(node));
    }

    /// The boolean operators at the top of a run of a chain's slots. `and`, `or` and `not` bind loosest of all but
    /// the assignment, R-269, so they split the flat chain without its groups: the last `and` or `or` first, both
    /// associating left, then a leading `not`, which takes the rest. A run holding both `and` and `or` names two
    /// groups without an order, which is the fold's error, and stays as written.
    fn boolean(&mut self, run: Piece) {
        let tree = &self.syntax.tree;
        let mut words = std::mem::take(&mut self.scratch.words);
        words.clear();
        words.extend((run.from..run.to).filter_map(|slot| {
            let node = tree.slot(run.node, slot as usize)?;
            Some(BooleanWord { slot, token: tree.main_token(node), kind: boolean_word(tree, node)? })
        }));
        let holds = |kind| words.iter().any(|word| word.kind == kind);
        if holds(TokenKind::And) && holds(TokenKind::Or) {
            self.scratch.words = words;
            return;
        }
        // Each `and` or `or` with the one after it, whose slot ends its right side; `not`s stand between.
        let mut from = run.from;
        let mut index = 0;
        loop {
            // The `not`s that open this side, each taking the rest of it.
            let joint = (index..words.len()).find(|&at| words[at].kind != TokenKind::Not).unwrap_or(words.len());
            let end = words.get(joint).map_or(run.to, |word| word.slot);
            for word in &words[index..joint] {
                if word.slot != from || from + 1 == end {
                    break;
                }
                self.begin();
                self.word(b"not");
                self.operand(PartKind::Operand, Piece { from: from + 1, to: end, ..run });
                self.record(Piece { from, to: end, ..run }, word.token);
                from += 1;
            }
            let Some(&word) = words.get(joint) else { break };
            index = joint + 1;
            from = word.slot + 1;
            let next = words[index..].iter().find(|word| word.kind != TokenKind::Not);
            let to = next.map_or(run.to, |word| word.slot);
            self.begin();
            self.operand(PartKind::Operand, Piece { to: word.slot, ..run });
            self.word(if word.kind == TokenKind::And { b"and" } else { b"or" });
            self.operand(PartKind::Operand, Piece { from, to, ..run });
            self.record(Piece { to, ..run }, word.token);
        }
        self.scratch.words = words;
    }
}

/// Whether an operand is or holds an entry `let pattern := value`, R-276.
fn piece_holds_let(tree: &SyntaxTree, piece: Piece) -> bool {
    let mut slots = (piece.from..piece.to).filter_map(|slot| tree.slot(piece.node, slot as usize));
    tree.kind(piece.node) == NodeKind::Chain && slots.any(|node| tree.kind(node) == NodeKind::LetOperand)
}

/// Whether a form's chain holds a `let pattern := value`, R-276.
fn holds_let(tree: &SyntaxTree, chain: NodeIndex) -> bool {
    tree.children(chain).any(|child| tree.kind(child) == NodeKind::LetOperand)
}

/// The `let pattern := value` of an entry that holds more than it: under an `or` or a `not` its names may be unbound.
fn let_misplaced(tree: &SyntaxTree, entry: Piece) -> Option<NodeIndex> {
    let mut slots = (entry.from..entry.to).filter_map(|slot| tree.slot(entry.node, slot as usize));
    slots.find(|&node| tree.kind(node) == NodeKind::LetOperand).filter(|_| entry.to != entry.from + 1)
}

/// Whether an operand is a membership test `T: Shape`, R-084, which the parser reads as a whole entry of a clause or in
/// parentheses.
fn is_membership(tree: &SyntaxTree, operand: Piece) -> bool {
    let node = if operand.to == operand.from + 1 { tree.slot(operand.node, operand.from as usize) } else { None };
    tree.kind(node.unwrap_or(operand.node)) == NodeKind::Named
}

/// Fills `conditions` with what stands between a guard's or a clause's top-level `and`s.
fn guard_conditions(tree: &SyntaxTree, guard: Piece, conditions: &mut Vec<Piece>) {
    conditions.clear();
    scratch_reserve(conditions);
    if guard.to == 0 {
        conditions.push(guard);
        return;
    }
    let mut from = guard.from;
    for slot in guard.from..guard.to {
        let word = tree.slot(guard.node, slot as usize).and_then(|node| boolean_word(tree, node));
        if word == Some(TokenKind::And) {
            conditions.push(Piece { from, to: slot, ..guard });
            from = slot + 1;
        }
    }
    conditions.push(Piece { from, ..guard });
}

// ------------------------------------------------------------------------------------------------------ core tree

/// Where a token of the core tree comes from, R-273.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TokenOrigin {
    /// The token's first byte in the declaration's copy, or in the template's for a template's token.
    pub start: u32,
    /// The expansion whose template wrote it, 0 for the user's own.
    pub expansion: u32,
}

/// The loop or labelled block a `break` or `continue` leaves, R-230, R-271: both nodes of the core tree, the target
/// the root when a diagnostic says why there is none.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Jump {
    pub node: NodeIndex,
    pub target: NodeIndex,
}

/// An operand in the core tree, for the loops a bare `break` in it reaches.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Placed {
    node: NodeIndex,
    expansion: u32,
    /// Whether the template's loop owns it, `meta.LoopBody`.
    owned: bool,
    /// Its `Template::placed_type`.
    declared: NodeIndex,
}

/// What a block whose end no path reaches stands behind: the `else` of a `let`, R-212, or the `:` of a form, R-270, as
/// the block of its one statement.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LeavingBehind {
    LetElse,
    Colon,
}

/// A block of the core tree whose end no path reaches: the checker's to hold, since only it knows which calls do not
/// return. Its error points in the declaration's copy at `word`, the `else` or the `:`, or the use's word when a template
/// wrote it. The block ends there at `end`, `None` when a template wrote it or when a name behind it on its line would go
/// on with a form in braces; in an arm those braces need a `;` of their own behind them, R-046.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LeavingBlock {
    pub block: NodeIndex,
    pub behind: LeavingBehind,
    pub word: [u32; 2],
    pub end: Option<NonZeroU32>,
    pub is_in_arm: bool,
}

const _: () = assert!(size_of::<TokenOrigin>() == 8);
const _: () = assert!(size_of::<Jump>() == 8);
const _: () = assert!(size_of::<LeavingBlock>() == 20);
const _: () = assert!(size_of::<JumpPlace>() == 24);
const _: () = assert!(size_of::<Placed>() == 16);

/// One expansion of a core tree, its id its position from 1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ExpandedUse {
    pub template: Declaration,
    /// The bytes of the use's word in the declaration's copy, or of the outermost use around one a template wrote.
    pub word: [u32; 2],
    /// The bytes of the whole use as written, as `word`.
    written: [u32; 2],
    /// The expansion whose template wrote the use, a call its parentheses and not its callee, 0 for one the user wrote.
    pub outer: u32,
    /// The name a `for` binds, its loop's second label: its bytes in `Expanded::variables` and its mark.
    variable: [u32; 2],
    variable_mark: u32,
    /// Where the use's word starts in the copy `outer` wrote it from.
    word_start: u32,
    /// Where the template's quote and its first statement start: what begins at either stands for the whole use.
    starts: [u32; 2],
    /// Whether the use is an `if`, which an `else` takes, R-061.
    is_if: bool,
    /// Whether the use is an `and`, an `or` or a `not`, which folds over untyped booleans, R-261.
    is_logic: bool,
}

const _: () = assert!(size_of::<ExpandedUse>() == 52);

/// A declaration in core forms alone, what the checker reads.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Expanded {
    pub syntax: DeclarationSyntax,
    /// One per token of `syntax`.
    pub origins: Vec<TokenOrigin>,
    pub expansions: Vec<ExpandedUse>,
    /// Every `break` and `continue`, by node.
    pub jumps: Vec<Jump>,
    /// The declarations that hold an eager operand's value, by node. Where the operand is a place the name is that
    /// place and no copy of its value, R-268.
    pub temporaries: Vec<NodeIndex>,
    /// The blocks whose end no path may reach, by node.
    pub leaving_blocks: Vec<LeavingBlock>,
    /// Those of the expansion and the jumps', positioned in the declaration's copy.
    pub diagnostics: Vec<Diagnostic>,
    /// The tokens the outermost expansions wrote or placed, in order.
    pub regions: Vec<[u32; 2]>,
    /// Whether a form or operator stays as written, for a diagnostic of this declaration, of a template or of a file:
    /// it needs no other.
    pub incomplete: bool,
    /// Whether a bound cut the tree off, which leaves an `Error` node in any place: its diagnostic is the body's only
    /// one, and nothing reads the rest.
    pub is_cut: bool,
    variables: Vec<u8>,
    /// The operands, by node, until the jumps are resolved.
    placed: Vec<Placed>,
}

impl Expanded {
    /// The mark of the node's first token, which with its text is the name's identity, R-271.
    pub fn mark(&self, node: NodeIndex) -> u32 {
        self.origins.get(self.syntax.tree.main_token(node).0 as usize).map_or(0, |origin| origin.expansion)
    }

    fn expansion(&self, id: u32) -> Option<&ExpandedUse> {
        self.expansions.get((id as usize).checked_sub(1)?)
    }

    /// Whether the expansion of this mark is a `for` that binds a name, its variable.
    pub(crate) fn binds_variable(&self, mark: u32) -> bool {
        self.expansion(mark).is_some_and(|used| used.variable[0] != used.variable[1])
    }

    /// Whether a `for` binds a name.
    pub(crate) fn has_variables(&self) -> bool {
        !self.variables.is_empty()
    }

    /// Whether the node is the variable of the `for` of this mark, by text and mark.
    pub(crate) fn is_variable(&self, mark: u32, name: NodeIndex) -> bool {
        self.expansion(mark).is_some_and(|used| {
            let [start, end] = used.variable;
            let text = self.variables.get(start as usize..end as usize);
            used.variable_mark == self.mark(name)
                && text.is_some_and(|text| !text.is_empty() && text == node_text(&self.syntax, name))
        })
    }

    /// Whether a use of `and`, `or` or `not` wrote the node's first token.
    pub fn is_logic(&self, node: NodeIndex) -> bool {
        self.expansion(self.mark(node)).is_some_and(|used| used.is_logic)
    }

    /// The template that wrote the node's first token, whose scope a name without a binding is of, R-271; `None` for
    /// the declaration's own scope.
    pub fn definition(&self, node: NodeIndex) -> Option<Declaration> {
        self.expansion(self.mark(node)).map(|expanded| expanded.template)
    }

    /// The template that wrote the node's last token, `None` for the user. It is who wrote a call: its `)` is the
    /// writer's own, where its first token may be an operand's, as in `$module.embed("a.txt")`.
    pub(crate) fn call_template(&self, call: NodeIndex) -> Option<Declaration> {
        let origin = self.origins.get(self.syntax.tree.last_token(call).0 as usize)?;
        self.expansion(origin.expansion).map(|expanded| expanded.template)
    }

    /// The type the parameter of the eager operand at the node declares: the template and the type's node in it.
    pub fn operand_declared(&self, node: NodeIndex) -> Option<(Declaration, NodeIndex)> {
        let from = self.placed.partition_point(|placed| placed.node < node);
        let placed = self.placed.get(from).filter(|placed| placed.node == node)?;
        self.expansion(placed.expansion).map(|expanded| (expanded.template, placed.declared))
    }

    /// The bytes of the use a template expanded to the node's last token, `None` for the user's own.
    pub(crate) fn use_around(&self, node: NodeIndex) -> Option<Span> {
        let origin = self.origins.get(self.syntax.tree.last_token(node).0 as usize)?;
        self.expansion(origin.expansion).map(|expanded| Span::new(FileId(0), expanded.written[0], expanded.written[1]))
    }

    /// Where a diagnostic about the node's first token points in the declaration's copy: the token when the user wrote
    /// it, the use's word when a template did, R-272.
    pub fn token_span(&self, node: NodeIndex) -> Span {
        self.place(self.syntax.tree.main_token(node))
    }

    /// Where a diagnostic about the token points, as `token_span` says.
    pub(crate) fn place(&self, token: TokenIndex) -> Span {
        self.place_by(&self.expansions, token)
    }

    /// `place` by expansions that stand elsewhere, as the next pass takes them over.
    fn place_by(&self, expansions: &[ExpandedUse], token: TokenIndex) -> Span {
        let range = self.syntax.tree.tokens.range(token);
        let origin = self.origins.get(token.0 as usize).copied().unwrap_or(TokenOrigin { start: 0, expansion: 0 });
        match expansions.get((origin.expansion as usize).wrapping_sub(1)) {
            Some(expanded) => Span::new(FileId(0), expanded.word[0], expanded.word[1]),
            None => Span::new(FileId(0), origin.start, origin.start + (range.end - range.start)),
        }
    }

    /// The node a `break` or `continue` leaves, `None` when it leaves none.
    pub fn jump_target(&self, node: NodeIndex) -> Option<NodeIndex> {
        let found = self.jumps.binary_search_by_key(&node, |jump| jump.node).ok()?;
        Some(self.jumps[found].target).filter(|&target| target != SyntaxTree::ROOT)
    }

    /// What is known of this block when no path may reach its end.
    pub fn leaving_block(&self, block: NodeIndex) -> Option<LeavingBlock> {
        let found = self.leaving_blocks.binary_search_by_key(&block, |known| known.block).ok()?;
        Some(self.leaving_blocks[found])
    }

    /// The tokens of the outermost expansions but their trivia, in order, each with its origin.
    pub fn expansion_tokens(&self) -> impl Iterator<Item = (TokenIndex, TokenOrigin)> {
        let tokens = self.regions.iter().flat_map(|&[from, to]| from..to).map(TokenIndex);
        tokens
            .filter(|&token| !self.syntax.tree.tokens.kind(token).is_trivia())
            .map(|token| (token, self.origins[token.0 as usize]))
    }

    /// The function's body in the canonical layout, `None` for a declaration without one.
    pub fn body_text(&self) -> Option<String> {
        self.body_layout().map(|layout| layout.text)
    }

    /// `body_text` with where its jumps and the `else` blocks of its `let`s stand in it.
    pub fn body_layout(&self) -> Option<BodyLayout> {
        let tree = &self.syntax.tree;
        let function = tree.slot(declaration_in(tree)?, 2).filter(|&value| tree.kind(value) == NodeKind::Function)?;
        let body = tree.main_token(tree.slot(function, 5)?).0 as usize;
        // The layout moves the body, never the braces before it.
        let is_brace = |kind: &TokenKind| *kind == TokenKind::BraceOpen;
        let before = tree.tokens.kinds[..body].iter().filter(|kind| is_brace(kind)).count();
        let mut laid_out = format::tree_text(tree, &self.syntax.source);
        let mut tokens = lex(&laid_out);
        if !tokens.joined.is_empty() {
            laid_out = tokens.joined.text().to_vec();
            tokens = lex(&laid_out);
        }
        let open = (0..tokens.kinds.len()).filter(|&token| is_brace(&tokens.kinds[token])).nth(before)?;
        let close = tokens.kinds.iter().rposition(|&kind| kind == TokenKind::BraceClose)?;
        let range = tokens.starts[open] as usize..tokens.range(TokenIndex(close as u32)).end as usize;
        let text = laid_out.get(range)?;
        // Nor does it add or drop one of these words, so the nth in the tree is the nth in the text.
        const WORDS: [TokenKind; 5] =
            [TokenKind::Break, TokenKind::Continue, TokenKind::Loop, TokenKind::Block, TokenKind::BraceOpen];
        let words = |kinds: &[TokenKind], from: usize| {
            WORDS.map(|word| (from..kinds.len()).filter(|&token| kinds[token] == word).collect::<Vec<usize>>())
        };
        let [in_tree, in_text] = [words(&tree.tokens.kinds, body), words(&tokens.kinds, open)];
        let lines = LineIndex::new(text);
        let position = |node: NodeIndex| {
            let token = tree.main_token(node).0 as usize;
            let word = WORDS.iter().position(|&word| word == tree.tokens.kinds[token])?;
            let nth = in_tree[word].binary_search(&token).ok()?;
            Some(lines.position(tokens.starts[*in_text[word].get(nth)?] - tokens.starts[open]))
        };
        let jump = |jump: &Jump| {
            let target = Some(jump.target).filter(|&target| target != SyntaxTree::ROOT);
            Some(JumpPlace { kind: tree.kind(jump.node), at: position(jump.node)?, target: target.and_then(position) })
        };
        Some(BodyLayout {
            text: String::from_utf8_lossy(text).into_owned(),
            jumps: self.jumps.iter().filter_map(jump).collect(),
            leaving_blocks: self.leaving_blocks.iter().filter_map(|known| position(known.block)).collect(),
        })
    }
}

/// A body's core text and what the text alone does not say, places counted in it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct BodyLayout {
    pub text: String,
    pub jumps: Vec<JumpPlace>,
    /// The blocks whose end no path may reach, `Expanded::leaving_blocks`.
    pub leaving_blocks: Vec<Position>,
}

/// A `break` or `continue`, by its kind, and the loop or labelled block it leaves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct JumpPlace {
    pub kind: NodeKind,
    pub at: Position,
    pub target: Option<Position>,
}

/// One step of the writer, on its own stack, since a chain's uses nest as deep as it is long.
#[derive(Clone, Copy)]
enum Step {
    /// A subtree of the declaration, or of the template of `expansion`.
    Node { expansion: u32, node: NodeIndex, depth: u32 },
    /// A piece of the declaration.
    Piece { piece: Piece, depth: u32 },
    /// An empty child slot.
    Absent,
    /// Tokens `from..to` as they stand.
    Tokens { expansion: u32, from: u32, to: u32 },
    /// A token the copy adds for the splice at `at`.
    Added { expansion: u32, kind: TokenKind, at: u32 },
    /// The declaration of a template's temporary, by its position.
    Temporary { expansion: u32, index: u32, depth: u32 },
    /// The name of a parameter's temporary, for the splice at `at`.
    TemporaryName { expansion: u32, parameter: u32, at: u32 },
    /// The result before this declares a temporary.
    Declares,
    /// A node over the results since `mark`.
    Close { kind: NodeKind, first: u32, mark: u32, leaf: [u32; 2] },
    /// The result before this is an operand of `expansion`, an id of the output.
    Placed { expansion: u32, owned: bool, declared: NodeIndex },
    /// The result before this is a block whose end no path may reach, the rest as `LeavingBlock` has it.
    Leaving { behind: LeavingBehind, word: [u32; 2], end: Option<NonZeroU32>, is_in_arm: bool },
    /// The result before this is an outermost expansion begun at token `first`.
    Region { first: u32 },
}

const _: () = assert!(size_of::<Step>() == 20);

/// Tokens `from..to` side by side in the tree of the declaration, or of the template of `expansion`.
#[derive(Clone, Copy, Default)]
struct TokenRun {
    expansion: u32,
    from: u32,
    to: u32,
}

/// Writes one pass of the core tree. Its steps name an expansion by its position in the pass from 1, 0 being the tree
/// the pass reads; `mark` gives the id in the output.
struct Writer<'syntax> {
    syntax: &'syntax DeclarationSyntax,
    /// The pass before, whose tree this one reads.
    before: Option<&'syntax Expanded>,
    expansion: &'syntax Expansion,
    copies: &'syntax [Arc<TemplateCopy>],
    output: Expanded,
    /// Tokens still to copy to the end of the output: what is copied next most often follows them in their source.
    pending: TokenRun,
    /// The tokens written, the pending ones among them.
    token_count: u32,
    scratch: Scratch,
    /// How many expansions are open, so a region is an outermost one.
    open: u32,
    /// The most tokens the passes write together, `TOKENS_MAX`, and what of them is left to this one.
    tokens_max: u32,
    tokens_left: u32,
    has_padded_names: bool,
}

/// The passes over a declaration write at most this many tokens together, or 16 times the declaration's own: templates
/// that each splice an operand twice double it at every step, and a chain of templates takes one pass for each.
const TOKENS_MAX: u32 = 1 << 20;

/// The declaration in core forms, `None` where it has no `Expansion`.
pub fn expanded_build(db: Db<'_>, declaration: Declaration) -> Option<Expanded> {
    let expansion = queries::expansion(db, declaration)?;
    let syntax = queries::declaration_syntax(db, declaration)?;
    Some(copy_expanded_build(db, declaration.file(db), &syntax, &expansion))
}

/// A copy of a declaration of `file` in core forms, by the uses `expansion` found in it. The one function the checker
/// calls.
pub(crate) fn copy_expanded_build(
    db: Db<'_>,
    file: SourceFile,
    syntax: &DeclarationSyntax,
    expansion: &Expansion,
) -> Expanded {
    let _span = harness::probe!("expand.write");
    let copies = |expansion: &Expansion| -> Vec<Arc<TemplateCopy>> {
        expansion.uses.iter().map(|found| queries::template_copy(db, found.copy)).collect()
    };
    let holds_uses = |copies: &[Arc<TemplateCopy>]| copies.iter().any(|copy| copy.template.holds_uses);
    let mut used = copies(expansion);
    let tokens_max = TOKENS_MAX.max(syntax.tree.tokens.count().saturating_mul(16));
    let mut core = expanded_write(syntax, None, expansion, &used, [tokens_max, tokens_max]);
    let mut tokens_left = tokens_max;
    let mut before = 0;
    // The forms the last pass's templates wrote, a step nearer to the core each time.
    while holds_uses(&used) && !core.too_large() {
        let mut finder = UseFinder::new(db, file, &core.syntax, Reading::Again(&core, before));
        finder.uses_find();
        let expansion = finder.finish();
        before = core.expansions.len() as u32;
        used = copies(&expansion);
        tokens_left = tokens_left.saturating_sub(core.syntax.tree.tokens.count());
        let bound = [tokens_max, tokens_left];
        // Taken over, never copied: a chain of templates takes as many passes as it has expansions.
        let expansions = std::mem::take(&mut core.expansions);
        let variables = std::mem::take(&mut core.variables);
        core = expanded_write(&core.syntax, Some((&core, expansions, variables)), &expansion, &used, bound);
    }
    if core.is_cut {
        return core;
    }
    let mut scratch = SCRATCH.take();
    core.jumps_resolve(&mut scratch.runs);
    SCRATCH.set(scratch);
    core
}

fn expanded_write(
    syntax: &DeclarationSyntax,
    before: Option<(&Expanded, Vec<ExpandedUse>, Vec<u8>)>,
    expansion: &Expansion,
    copies: &[Arc<TemplateCopy>],
    [tokens_max, tokens_left]: [u32; 2],
) -> Expanded {
    let mut output = Expanded { diagnostics: expansion.diagnostics.clone(), ..Expanded::default() };
    output.incomplete = expansion.incomplete;
    let before = before.map(|(before, expansions, variables)| {
        output.diagnostics.splice(0..0, before.diagnostics.iter().cloned());
        output.incomplete |= before.incomplete;
        output.expansions = expansions;
        output.variables = variables;
        before
    });
    output.expansions.reserve(expansion.uses.len());
    output.placed.reserve(expansion.operands.len());
    for (found, copy) in expansion.uses.iter().zip(copies) {
        let place = |token: TokenIndex| match before {
            Some(before) => {
                let span = before.place_by(&output.expansions, token);
                [span.start, span.end]
            }
            None => {
                let range = syntax.tree.tokens.range(token);
                [range.start, range.end]
            }
        };
        let mark = |token: TokenIndex| before.map_or(0, |before| before.origins[token.0 as usize].expansion);
        let start = output.variables.len() as u32;
        let mut variable_mark = 0;
        if found.variable != SyntaxTree::ROOT {
            output.variables.extend_from_slice(bound_text(syntax, found.variable));
            variable_mark = mark(syntax.tree.last_token(found.variable));
        }
        // A call is its parentheses' writer's, and what a template wrote stands for the outermost use around it.
        let list = Some(found.piece.node).filter(|&node| syntax.tree.kind(node) == NodeKind::Call);
        let list = list.and_then(|call| syntax.tree.slot(call, 1));
        let outer = mark(list.map_or(found.word, |list| syntax.tree.main_token(list)));
        let around = output.expansions.get((outer as usize).wrapping_sub(1)).map(|expanded| expanded.word);
        let around = around.filter(|_| list.is_some());
        let quoted = &copy.template.syntax.tree;
        let starts = [Some(copy.template.quote), quoted.children(copy.template.quote).next()];
        output.expansions.push(ExpandedUse {
            word_start: match before {
                Some(before) => before.origins[found.word.0 as usize].start,
                None => syntax.tree.tokens.range(found.word).start,
            },
            starts: starts.map(|node| quoted.byte_range(node.unwrap_or(copy.template.quote)).start),
            is_if: copy.template.skeleton.leading() == b"if",
            is_logic: copy.template.skeleton.is_logic(),
            template: copy.declaration,
            word: around.unwrap_or_else(|| place(found.word)),
            written: around.unwrap_or_else(|| {
                let last = syntax.tree.slot(found.piece.node, (found.piece.to as usize).wrapping_sub(1));
                let last = syntax.tree.last_token(last.unwrap_or(found.piece.node));
                [place(piece_token(&syntax.tree, found.piece))[0], place(last)[1]]
            }),
            outer,
            variable: [start, output.variables.len() as u32],
            variable_mark,
        });
    }
    let mut scratch = SCRATCH.take();
    let Scratch { runs, steps, results, .. } = &mut scratch;
    steps.clear();
    scratch_reserve(steps);
    results.clear();
    scratch_reserve(results);
    runs.find(&syntax.tree);
    for found in &expansion.uses {
        runs.split_at(found.piece.node);
    }
    let mut writer = Writer {
        syntax,
        before,
        expansion,
        copies,
        output,
        pending: TokenRun::default(),
        token_count: 0,
        scratch,
        open: 0,
        tokens_max,
        tokens_left,
        has_padded_names: false,
    };
    writer.reserve();
    // Node 0 is the root, which closes last.
    writer.node_push(NodeKind::Error, 0, [0, 0]);
    writer.scratch.steps.push(Step::Node { expansion: 0, node: SyntaxTree::ROOT, depth: 0 });
    while let Some(step) = writer.scratch.steps.pop() {
        writer.step(step);
    }
    writer.finish()
}

impl<'syntax> Writer<'syntax> {
    /// The tree of the declaration, or of the template of `expansion`.
    fn source(&self, expansion: u32) -> &'syntax DeclarationSyntax {
        match self.copies.get((expansion as usize).wrapping_sub(1)) {
            Some(copy) => &copy.template.syntax,
            None => self.syntax,
        }
    }

    /// Makes room for the declaration and every use's copy, so that no array grows but where an operand is spliced
    /// twice.
    fn reserve(&mut self) {
        let templates = || self.copies.iter().map(|copy| &copy.template.syntax);
        let own = self.syntax;
        let sum = |count: fn(&DeclarationSyntax) -> usize| {
            count(own) + templates().map(|syntax| count(syntax)).sum::<usize>()
        };
        let tokens = sum(|syntax| syntax.tree.tokens.kinds.len());
        let nodes = sum(|syntax| syntax.tree.kinds.len()) + 1;
        let extra = sum(|syntax| syntax.tree.extra.len());
        let bytes = sum(|syntax| syntax.source.len());
        let tree = &mut self.output.syntax.tree;
        tree.tokens.kinds.reserve_exact(tokens);
        tree.tokens.starts.reserve_exact(tokens);
        tree.kinds.reserve_exact(nodes);
        tree.main_token.reserve_exact(nodes);
        tree.last_token.reserve_exact(nodes);
        tree.data.reserve_exact(nodes);
        tree.extra.reserve_exact(extra);
        self.output.syntax.source.reserve_exact(bytes);
        self.output.origins.reserve_exact(tokens);
    }

    /// Copies tokens `from..to`, in one block with the pending ones where they follow them.
    fn tokens_copy(&mut self, expansion: u32, from: u32, to: u32) {
        if from >= to {
            return;
        }
        self.token_count += to - from;
        if self.pending.expansion == expansion && self.pending.to == from {
            self.pending.to = to;
            return;
        }
        self.pending_write();
        self.pending = TokenRun { expansion, from, to };
    }

    /// Writes the pending tokens to the output.
    fn pending_write(&mut self) {
        let TokenRun { expansion, from, to } = std::mem::take(&mut self.pending);
        if from == to {
            return;
        }
        let source = self.source(expansion);
        let [from, to] = [from as usize, to as usize];
        let start = source.tree.tokens.starts[from];
        let end = source.tree.tokens.range(TokenIndex(to as u32 - 1)).end;
        let output = &mut self.output;
        let shift = (output.syntax.source.len() as u32).wrapping_sub(start);
        let starts = &source.tree.tokens.starts[from..to];
        self.has_padded_names |= !source.tree.tokens.joined.is_empty();
        output.syntax.tree.tokens.kinds.extend_from_slice(&source.tree.tokens.kinds[from..to]);
        output.syntax.tree.tokens.starts.extend(starts.iter().map(|start| start.wrapping_add(shift)));
        output.syntax.source.extend_from_slice(&source.source[start as usize..end as usize]);
        match self.before.filter(|_| expansion == 0) {
            Some(before) => output.origins.extend_from_slice(&before.origins[from..to]),
            None => {
                let expansion = self.mark(expansion);
                self.output.origins.extend(starts.iter().map(|&start| TokenOrigin { start, expansion }));
            }
        }
        if let Some(before) = self.before {
            let written = self.output.origins.len() as u32 - (to - from) as u32;
            if expansion != 0 {
                self.region_extend(written, written + (to - from) as u32);
                return;
            }
            let first = before.regions.partition_point(|region| region[1] as usize <= from);
            for region in before.regions[first..].iter().take_while(|region| (region[0] as usize) < to) {
                let [start, end] = [region[0].max(from as u32), region[1].min(to as u32)];
                self.region_extend(written + start - from as u32, written + end - from as u32);
            }
        }
    }

    /// The id in the output of an expansion of this pass.
    fn mark(&self, expansion: u32) -> u32 {
        match expansion {
            0 => 0,
            // This pass's stand behind those of the passes before.
            _ => (self.output.expansions.len() - self.expansion.uses.len()) as u32 + expansion,
        }
    }

    /// Tokens `from..to` of the output are an outermost expansion's.
    fn region_extend(&mut self, from: u32, to: u32) {
        match self.output.regions.last_mut() {
            Some(last) if last[1] == from => last[1] = to,
            _ => self.output.regions.push([from, to]),
        }
    }

    /// Copies a whole subtree, its nodes `first..=node` stored side by side, R-378.
    fn run_copy(&mut self, expansion: u32, first: u32, node: NodeIndex) {
        let tree = &self.source(expansion).tree;
        let from = tree.main_token(node).0;
        let token_shift = self.token_count.wrapping_sub(from);
        self.tokens_copy(expansion, from, tree.last_token(node).0 + 1);
        let output = &mut self.output.syntax.tree;
        let node_shift = output.count().wrapping_sub(first);
        let moved = |child: u32| if child == 0 { 0 } else { child.wrapping_add(node_shift) };
        let nodes = first as usize..node.0 as usize + 1;
        output.kinds.extend_from_slice(&tree.kinds[nodes.clone()]);
        output.main_token.extend(tree.main_token[nodes.clone()].iter().map(|token| token.wrapping_add(token_shift)));
        output.last_token.extend(tree.last_token[nodes.clone()].iter().map(|token| token.wrapping_add(token_shift)));
        for (kind, &data) in tree.kinds[nodes.clone()].iter().zip(&tree.data[nodes]) {
            output.data.push(match kind.shape() {
                Shape::Leaf => data,
                Shape::Pair => data.map(moved),
                Shape::Range => {
                    let start = output.extra.len() as u32;
                    output
                        .extra
                        .extend(tree.extra[data[0] as usize..data[1] as usize].iter().map(|&child| moved(child)));
                    [start, output.extra.len() as u32]
                }
            });
        }
        self.scratch.results.push(node.0.wrapping_add(node_shift));
        // What the pass before placed and declared below the node moves with it; `carry` has the node's own.
        if let Some(before) = self.before.filter(|_| expansion == 0) {
            let moved = |inner: NodeIndex| NodeIndex(inner.0.wrapping_add(node_shift));
            let [from, to] = [NodeIndex(first), node].map(|at| before.placed.partition_point(|it| it.node < at));
            let placed = before.placed[from..to].iter().map(|it| Placed { node: moved(it.node), ..*it });
            self.output.placed.extend(placed);
            let [from, to] = [NodeIndex(first), node].map(|at| before.temporaries.partition_point(|&it| it < at));
            self.output.temporaries.extend(before.temporaries[from..to].iter().map(|&it| moved(it)));
            let [from, to] =
                [NodeIndex(first), node].map(|at| before.leaving_blocks.partition_point(|it| it.block < at));
            let blocks = before.leaving_blocks[from..to].iter();
            self.output.leaving_blocks.extend(blocks.map(|it| LeavingBlock { block: moved(it.block), ..*it }));
        }
    }

    fn node_push(&mut self, kind: NodeKind, first: u32, data: [u32; 2]) -> u32 {
        let tree = &mut self.output.syntax.tree;
        let index = tree.count();
        tree.kinds.push(kind);
        tree.main_token.push(first);
        tree.last_token.push(self.token_count.saturating_sub(1).max(first));
        tree.data.push(data);
        index
    }

    fn token_push(&mut self, kind: TokenKind, text: &[u8], origin: TokenOrigin) {
        self.pending_write();
        self.token_count += 1;
        let output = &mut self.output;
        output.syntax.tree.tokens.kinds.push(kind);
        output.syntax.tree.tokens.starts.push(output.syntax.source.len() as u32);
        output.syntax.source.extend_from_slice(text);
        output.origins.push(origin);
        if self.before.is_some() && kind != TokenKind::Eof {
            let count = self.output.origins.len() as u32;
            self.region_extend(count - 1, count);
        }
    }

    /// Pushes `steps` so that the first runs first.
    fn schedule(&mut self, steps: impl DoubleEndedIterator<Item = Step>) {
        self.scratch.steps.extend(steps.rev());
    }

    fn step(&mut self, step: Step) {
        match step {
            Step::Node { expansion, node, .. } if self.token_count > self.tokens_left => {
                let first = self.source(expansion).tree.main_token(node).0;
                self.size_error(expansion, first);
            }
            Step::Node { expansion: 0, node, depth } => {
                self.carry(node);
                self.user_node(node, depth);
            }
            Step::Node { expansion, node, depth } => self.template_node(expansion, node, depth),
            Step::Piece { piece, depth } => {
                if piece == piece_of(&self.syntax.tree, piece.node) {
                    self.carry(piece.node);
                }
                self.piece(piece, depth);
            }
            Step::Absent => self.scratch.results.push(0),
            Step::Tokens { expansion, from, to } => self.tokens_copy(expansion, from, to),
            Step::Added { expansion, kind, at } => {
                let start = self.source(expansion).tree.tokens.range(TokenIndex(at)).start;
                let expansion = self.mark(expansion);
                let text: &[u8] = match kind {
                    TokenKind::ParenOpen => b"(",
                    TokenKind::ParenClose => b")",
                    TokenKind::BraceOpen => b"{",
                    TokenKind::BraceClose => b"}",
                    TokenKind::Comma => b",",
                    TokenKind::Let => b"let",
                    TokenKind::Colon => b":",
                    TokenKind::ColonEqual => b":=",
                    TokenKind::Symbol => b"=",
                    TokenKind::Semicolon => b";",
                    _ => b" ",
                };
                self.token_push(kind, text, TokenOrigin { start, expansion });
            }
            Step::Temporary { expansion, index, depth } => self.temporary_declare(expansion, index as usize, depth),
            Step::TemporaryName { expansion, parameter, at } => {
                let template = &self.copies[expansion as usize - 1].template;
                let start = template.syntax.tree.tokens.range(TokenIndex(at)).start;
                let temporary = template.temporaries.iter().find(|temporary| temporary.parameter == parameter);
                let name = temporary.map_or(&[][..], |temporary| &temporary.name);
                let first = self.token_count;
                let origin = TokenOrigin { start, expansion: self.mark(expansion) };
                self.token_push(TokenKind::Identifier, name, origin);
                let node = self.node_push(NodeKind::Identifier, first, [0, 0]);
                self.scratch.results.push(node);
            }
            Step::Declares => {
                if let Some(&node) = self.scratch.results.last() {
                    self.output.temporaries.push(NodeIndex(node));
                }
            }
            Step::Close { kind, first, mark, leaf } => self.close(kind, first, mark as usize, leaf),
            Step::Placed { expansion, owned, declared } => {
                if let Some(&node) = self.scratch.results.last() {
                    self.output.placed.push(Placed { node: NodeIndex(node), expansion, owned, declared });
                }
            }
            Step::Leaving { behind, word, end, is_in_arm } => {
                if let Some(&block) = self.scratch.results.last() {
                    self.output.leaving_blocks.push(LeavingBlock {
                        block: NodeIndex(block),
                        behind,
                        word,
                        end,
                        is_in_arm,
                    });
                }
            }
            Step::Region { first } => {
                self.open -= 1;
                if self.open == 0 && self.before.is_none() {
                    self.output.regions.push([first, self.token_count]);
                }
            }
        }
    }

    /// What the pass before knew of a node holds for what this one writes for it.
    fn carry(&mut self, node: NodeIndex) {
        let Some(before) = self.before else { return };
        if before.temporaries.binary_search(&node).is_ok() {
            self.scratch.steps.push(Step::Declares);
        }
        let from = before.placed.partition_point(|placed| placed.node < node);
        let here = before.placed[from..].iter().take_while(|placed| placed.node == node);
        self.scratch.steps.extend(here.map(|&Placed { expansion, owned, declared, .. }| Step::Placed {
            expansion,
            owned,
            declared,
        }));
        if let Ok(found) = before.leaving_blocks.binary_search_by_key(&node, |known| known.block) {
            let LeavingBlock { behind, word, end, is_in_arm, .. } = before.leaving_blocks[found];
            self.scratch.steps.push(Step::Leaving { behind, word, end, is_in_arm });
        }
    }

    /// `let name: T = operand;`, or `:=` where the type binds a name of its own, `$T`.
    fn temporary_declare(&mut self, expansion: u32, index: usize, depth: u32) {
        let template = &self.copies[expansion as usize - 1].template;
        let Temporary { parameter, declared, .. } = template.temporaries[index];
        let Some(piece) = self.expansion.operand(expansion, parameter) else { return };
        let tree = &template.syntax.tree;
        let at = tree.main_token(declared).0;
        let is_open = tokens_of(tree, declared).any(|token| tree.tokens.kind(TokenIndex(token)) == TokenKind::Dollar);
        let added = |kind| Step::Added { expansion, kind, at };
        let close = self.close_step(NodeKind::Declaration, [0, 0]);
        let below = self.scratch.steps.len();
        let steps = &mut self.scratch.steps;
        steps.extend([added(TokenKind::Let), added(TokenKind::Whitespace)]);
        steps.push(Step::TemporaryName { expansion, parameter, at });
        if is_open {
            steps.extend([added(TokenKind::Whitespace), Step::Absent, added(TokenKind::ColonEqual)]);
        } else {
            let declared = Step::Node { expansion, node: declared, depth: depth + 1 };
            steps.extend([added(TokenKind::Colon), added(TokenKind::Whitespace), declared]);
            steps.extend([added(TokenKind::Whitespace), added(TokenKind::Symbol)]);
        }
        steps.extend([added(TokenKind::Whitespace), Step::Piece { piece, depth: depth + 1 }]);
        let placed = Step::Placed { expansion: self.mark(expansion), owned: false, declared: SyntaxTree::ROOT };
        let ending = [placed, Step::Absent, Step::Absent, added(TokenKind::Semicolon), close, Step::Declares];
        self.scratch.steps.extend(ending);
        self.scratch.steps.push(added(TokenKind::Whitespace));
        self.scratch.steps[below..].reverse();
    }

    fn close(&mut self, kind: NodeKind, first: u32, mark: usize, leaf: [u32; 2]) {
        let tree = &mut self.output.syntax.tree;
        let data = match kind.shape() {
            Shape::Leaf => leaf,
            Shape::Pair => {
                let child = |slot: usize| self.scratch.results.get(mark + slot).copied().unwrap_or(0);
                [child(0), child(1)]
            }
            Shape::Range => {
                let start = tree.extra.len() as u32;
                tree.extra.extend_from_slice(&self.scratch.results[mark..]);
                [start, tree.extra.len() as u32]
            }
        };
        self.scratch.results.truncate(mark);
        let node = self.node_push(kind, first, data);
        self.scratch.results.push(node);
    }

    fn close_step(&self, kind: NodeKind, leaf: [u32; 2]) -> Step {
        let first = self.token_count;
        Step::Close { kind, first, mark: self.scratch.results.len() as u32, leaf }
    }

    /// Copies a node, its own tokens and its children in order.
    fn copy(&mut self, expansion: u32, node: NodeIndex, depth: u32) {
        let tree = &self.source(expansion).tree;
        let kind = tree.kind(node);
        let last = tree.last_token(node).0;
        let eof = tree.tokens.count() - 1;
        // The root's last token is the `Eof`, which the core tree gets of its own.
        let end = if last == eof { eof } else { last + 1 };
        if depth > CORE_NESTING_MAX {
            let range = tree.main_token(node).0..end;
            self.nesting_error(expansion, range);
            return;
        }
        // The one step per node of the tree, so it writes to the stack in place.
        let close = self.close_step(kind, tree.data(node));
        let below = self.scratch.steps.len();
        let mut cursor = tree.main_token(node).0;
        if expansion != 0 && node == self.copies[expansion as usize - 1].template.quote {
            // The temporaries come first in the quote's block.
            let count = self.copies[expansion as usize - 1].template.temporaries.len() as u32;
            if count > 0 {
                self.scratch.steps.push(Step::Tokens { expansion, from: cursor, to: cursor + 1 });
                let temporary = |index| Step::Temporary { expansion, index, depth: depth + 1 };
                self.scratch.steps.extend((0..count).map(temporary));
                cursor += 1;
            }
        }
        for slot in tree.slots(node) {
            let Some(child) = slot else {
                self.scratch.steps.push(Step::Absent);
                continue;
            };
            let first = tree.main_token(child).0;
            if cursor < first {
                self.scratch.steps.push(Step::Tokens { expansion, from: cursor, to: first });
            }
            self.scratch.steps.push(Step::Node { expansion, node: child, depth: depth + 1 });
            cursor = tree.last_token(child).0 + 1;
        }
        self.scratch.steps.push(Step::Tokens { expansion, from: cursor, to: end });
        self.scratch.steps.push(close);
        self.scratch.steps[below..].reverse();
    }

    /// The bound on the tree's size, as the one on its depth.
    fn size_error(&mut self, expansion: u32, token: u32) {
        let message = format!("the forms and operators here take more than {} tokens to expand", self.tokens_max);
        self.bound_error(expansion, token..token + 1, message, "expands too far");
    }

    fn nesting_error(&mut self, expansion: u32, tokens: Range<u32>) {
        let message = format!("the forms and operators here expand to more than {CORE_NESTING_MAX} levels");
        self.bound_error(expansion, tokens, message, "nested too deep");
    }

    /// N0004 once, and the tokens as an `Error` node in a tree the checker does not read.
    fn bound_error(&mut self, expansion: u32, tokens: Range<u32>, message: String, label: &str) {
        let token = TokenIndex(tokens.start);
        let written_by = self.output.expansion(self.mark(expansion)).map(|expanded| expanded.word);
        let [start, end] = written_by.unwrap_or_else(|| match self.before {
            Some(before) => {
                let span = before.place_by(&self.output.expansions, token);
                [span.start, span.end]
            }
            None => {
                let range = self.source(expansion).tree.tokens.range(token);
                [range.start, range.end]
            }
        });
        if !self.output.too_large() {
            let diagnostic = Diagnostic::error(Code::NestingTooDeep, message)
                .with_primary(Span::new(FileId(0), start, end), label)
                .with_help("name a part of it with `let`");
            self.output.diagnostics.push(diagnostic);
        }
        self.output.is_cut = true;
        let close = self.close_step(NodeKind::Error, [0, 0]);
        self.schedule([Step::Tokens { expansion, from: tokens.start, to: tokens.end }, close].into_iter());
    }

    fn user_node(&mut self, node: NodeIndex, depth: u32) {
        if let Some(first) = self.scratch.runs.get(node).filter(|_| depth <= RUN_DEPTH_MAX) {
            self.run_copy(0, first, node);
            return;
        }
        let piece = piece_of(&self.syntax.tree, node);
        match self.syntax.tree.kind(node) {
            NodeKind::Chain | NodeKind::Form | NodeKind::Declaration | NodeKind::Call => self.piece(piece, depth),
            NodeKind::ExpressionStatement if self.statement_use(node, depth) => {}
            _ => self.copy(0, node, depth),
        }
    }

    /// Writes a statement that is one use where the use needs more than its expression's place: a quote of one
    /// `let` or `return` takes the statement's, and an expression that needs a `;` the use has not, a block.
    fn statement_use(&mut self, node: NodeIndex, depth: u32) -> bool {
        let tree = &self.syntax.tree;
        let Some(used) = tree.slot(node, 0) else { return false };
        let Some(expansion) = self.expansion.find(piece_of(tree, used)) else { return false };
        let copy = &self.copies[expansion as usize - 1];
        let first = self.token_count;
        let quote = &copy.template.syntax.tree;
        match copy.root {
            Root::Statement(statement) => {
                self.open += 1;
                let count = copy.template.temporaries.len() as u32;
                let below = self.scratch.steps.len();
                self.scratch.steps.extend((0..count).map(|index| Step::Temporary { expansion, index, depth }));
                self.scratch.steps.extend([Step::Node { expansion, node: statement, depth }, Step::Region { first }]);
                self.scratch.steps[below..].reverse();
                true
            }
            Root::Expression(value)
                if !quote.ends_in_block(value) && tree.tokens.kind(tree.last_token(node)) != TokenKind::Semicolon =>
            {
                self.open += 1;
                let close = self.close_step(NodeKind::ExpressionStatement, [0, 0]);
                let block = Step::Node { expansion, node: copy.template.quote, depth: depth + 1 };
                self.schedule([block, Step::Region { first }, close].into_iter());
                true
            }
            _ => false,
        }
    }

    /// Whether what stands for a use needs parentheses where the use stood: what a macro returns as an operand of what
    /// binds tighter, and any use where the parser reads operands alone, `holds_operands_alone`.
    fn needs_parentheses(&self, copy: &TemplateCopy, root: NodeIndex, used: NodeIndex) -> bool {
        let is_single = matches!(
            copy.template.syntax.tree.kind(root),
            NodeKind::Identifier
                | NodeKind::Number
                | NodeKind::Boolean
                | NodeKind::String
                | NodeKind::EnumLiteral
                | NodeKind::Member
                | NodeKind::Call
                | NodeKind::Index
                | NodeKind::Paren
                | NodeKind::Tuple
        );
        if is_single {
            return false;
        }
        let tree = &self.syntax.tree;
        let around = NodeIndex(self.scratch.runs.parents[used.0 as usize]);
        let is_macro = tree.kind(used) == NodeKind::Call;
        holds_operands_alone(tree, around, used) || is_macro && binds_tight(tree.kind(around))
    }

    /// The expansion at the piece, or the piece as written.
    fn piece(&mut self, piece: Piece, depth: u32) {
        let syntax = self.syntax;
        let tree = &syntax.tree;
        if let Some(expansion) = self.expansion.find(piece) {
            let copy = &self.copies[expansion as usize - 1];
            let is_statement = tree.kind(piece.node) == NodeKind::Declaration;
            let root = match copy.root {
                Root::Expression(value) if copy.template.temporaries.is_empty() => value,
                Root::Statement(statement) if is_statement => statement,
                _ => copy.template.quote,
            };
            self.open += 1;
            let first = self.token_count;
            if self.needs_parentheses(copy, root, piece.node) {
                let at = copy.template.syntax.tree.main_token(root).0;
                let added = |kind| Step::Added { expansion, kind, at };
                let steps = [
                    added(TokenKind::ParenOpen),
                    Step::Node { expansion, node: root, depth: depth + 1 },
                    added(TokenKind::ParenClose),
                    self.close_step(NodeKind::Paren, [0, 0]),
                    Step::Region { first },
                ];
                self.schedule(steps.into_iter());
                return;
            }
            self.schedule([Step::Node { expansion, node: root, depth }, Step::Region { first }].into_iter());
            return;
        }
        if piece.to == 0 {
            self.copy(0, piece.node, depth);
            return;
        }
        if piece.to == piece.from + 1 {
            if let Some(node) = tree.slot(piece.node, piece.from as usize) {
                self.scratch.steps.push(Step::Node { expansion: 0, node, depth });
            }
            return;
        }
        let close = self.close_step(tree.kind(piece.node), [0, 0]);
        // What of a flat chain is a use of its own: an assignment's right side, or an entry of a clause, R-240.
        let mut parts = std::mem::take(&mut self.scratch.conditions);
        match assigned_from(syntax, piece) {
            Some(from) => {
                parts.clear();
                parts.push(Piece { from, ..piece });
            }
            None => guard_conditions(tree, piece, &mut parts),
        }
        parts.retain(|&part| self.expansion.find(part).is_some());
        let below = self.scratch.steps.len();
        self.slots(piece, &parts, None, depth + 1);
        self.scratch.steps.push(close);
        self.scratch.steps[below..].reverse();
        self.scratch.conditions = parts;
    }

    /// Pushes, first to last, the slots of a piece and the tokens between them, each of `parts` as the use it is and
    /// each followed by `placed`.
    fn slots(&mut self, piece: Piece, parts: &[Piece], placed: Option<Step>, depth: u32) {
        let tree = &self.syntax.tree;
        let mut parts = parts.iter().peekable();
        let mut cursor = piece_token(tree, piece).0;
        let mut slot = piece.from;
        while slot < piece.to {
            let part = parts.next_if(|part| part.from == slot);
            let last = part.map_or(slot, |part| part.to - 1);
            let (Some(first), Some(last_node)) =
                (tree.slot(piece.node, slot as usize), tree.slot(piece.node, last as usize))
            else {
                slot = last + 1;
                continue;
            };
            let step = match part {
                Some(&piece) => Step::Piece { piece, depth },
                None => Step::Node { expansion: 0, node: first, depth },
            };
            let between = Step::Tokens { expansion: 0, from: cursor, to: tree.main_token(first).0 };
            self.scratch.steps.extend([between, step]);
            self.scratch.steps.extend(placed);
            cursor = tree.last_token(last_node).0 + 1;
            slot = last + 1;
        }
    }

    fn template_node(&mut self, expansion: u32, node: NodeIndex, depth: u32) {
        let copy = &self.copies[expansion as usize - 1];
        if let Some(first) = copy.runs.get(node).filter(|_| depth <= RUN_DEPTH_MAX) {
            self.run_copy(expansion, first, node);
            return;
        }
        let Ok(found) = copy.sites.binary_search_by_key(&node, |site| site.node) else {
            self.copy(expansion, node, depth);
            return;
        };
        let site = copy.sites[found];
        let Some(piece) = self.expansion.operand(expansion, site.parameter) else { return };
        let template = &copy.template.syntax.tree;
        let at = template.main_token(node).0;
        let kind = copy.template.parameters[site.parameter as usize];
        let declared = if kind == ParameterKind::Eager { copy.template.placed_type } else { SyntaxTree::ROOT };
        let owned = kind == ParameterKind::LoopBody;
        let placed = Step::Placed { expansion: self.mark(expansion), owned, declared };
        let site_kind = match site.kind {
            SiteKind::Operand if is_membership(&self.syntax.tree, piece) => SiteKind::Parenthesized,
            kind => kind,
        };
        match site_kind {
            SiteKind::Temporary => {
                self.scratch.steps.push(Step::TemporaryName { expansion, parameter: site.parameter, at });
            }
            SiteKind::Operand | SiteKind::Block => {
                self.scratch.steps.extend(self.leaving_of(expansion, piece));
                self.scratch.steps.push(placed);
                let short = Some(piece.node).filter(|&node| self.syntax.tree.is_short_body(node));
                match short.and_then(|body| self.syntax.tree.slot(body, 0)) {
                    Some(statement) if site_kind == SiteKind::Block => {
                        let brace = |from| Step::Tokens { expansion, from, to: from + 1 };
                        let space = Step::Added { expansion, kind: TokenKind::Whitespace, at };
                        let steps = [
                            brace(at),
                            space,
                            Step::Node { expansion: 0, node: statement, depth: depth + 1 },
                            space,
                            brace(template.last_token(node).0),
                            self.close_step(NodeKind::Block, [0, 0]),
                        ];
                        self.schedule(steps.into_iter());
                    }
                    _ => self.scratch.steps.push(Step::Piece { piece, depth }),
                }
            }
            SiteKind::Parenthesized => {
                let added = |kind| Step::Added { expansion, kind, at };
                let steps = [
                    added(TokenKind::ParenOpen),
                    Step::Piece { piece, depth: depth + 1 },
                    placed,
                    added(TokenKind::ParenClose),
                    self.close_step(NodeKind::Paren, [0, 0]),
                ];
                self.schedule(steps.into_iter());
            }
            SiteKind::Guard => {
                let tree = &self.syntax.tree;
                let mut conditions = std::mem::take(&mut self.scratch.conditions);
                guard_conditions(tree, piece, &mut conditions);
                let below = self.scratch.steps.len();
                let mut previous: Option<Piece> = None;
                for &condition in &conditions {
                    if let Some(previous) = previous {
                        let last = tree.slot(previous.node, previous.to as usize - 1).unwrap_or(previous.node);
                        let from = tree.last_token(last).0 + 1;
                        let to = piece_token(tree, condition).0;
                        self.scratch.steps.push(Step::Tokens { expansion: 0, from, to });
                    }
                    self.scratch.steps.extend([Step::Piece { piece: condition, depth }, placed]);
                    previous = Some(condition);
                }
                self.scratch.steps[below..].reverse();
                self.scratch.conditions = conditions;
            }
            SiteKind::Limit => {
                let below = self.scratch.steps.len();
                self.slots(piece, &[], Some(placed), depth);
                self.scratch.steps[below..].reverse();
            }
            SiteKind::Entries if piece.to == 0 => {
                self.schedule([Step::Piece { piece, depth }, placed].into_iter());
            }
            SiteKind::Entries => {
                let mut entries = std::mem::take(&mut self.scratch.conditions);
                guard_conditions(&self.syntax.tree, piece, &mut entries);
                entries.retain(|&entry| self.expansion.find(entry).is_some());
                let below = self.scratch.steps.len();
                self.slots(piece, &entries, Some(placed), depth);
                self.scratch.steps[below..].reverse();
                self.scratch.conditions = entries;
            }
            SiteKind::NamesDeclared | SiteKind::NamesRead => {
                self.names(expansion, node, piece.node, site.kind, depth);
            }
            SiteKind::ValueOnly => {
                let Some(value) = template.slot(node, 2) else { return };
                let end = template.last_token(node).0 + 1;
                let steps = [
                    Step::Node { expansion, node: value, depth: depth + 1 },
                    Step::Tokens { expansion, from: template.last_token(value).0 + 1, to: end },
                    self.close_step(NodeKind::ExpressionStatement, [0, 0]),
                ];
                self.schedule(steps.into_iter());
            }
        }
    }

    /// The step that notes what the operand stands behind, where no path may reach its end: the `else` of the `let` this
    /// expansion is of, or the `:` of its form.
    fn leaving_of(&self, expansion: u32, operand: Piece) -> Option<Step> {
        let tree = &self.syntax.tree;
        let used = self.expansion.get(expansion)?.piece.node;
        let behind = if tree.kind(used) == NodeKind::Declaration && tree.slot(used, 4) == Some(operand.node) {
            LeavingBehind::LetElse
        } else if tree.is_short_body(operand.node) {
            LeavingBehind::Colon
        } else {
            return None;
        };
        let word_kind = match behind {
            LeavingBehind::LetElse => TokenKind::Else,
            LeavingBehind::Colon => TokenKind::Colon,
        };
        let mut before = (0..tree.main_token(operand.node).0).rev().map(TokenIndex);
        let word = before.find(|&token| tree.tokens.kind(token) == word_kind)?;
        let span = match self.before {
            Some(before) => before.place_by(&self.output.expansions, word),
            None => {
                let range = tree.tokens.range(word);
                Span::new(FileId(0), range.start, range.end)
            }
        };
        let last = tree.last_token(operand.node);
        let end = match self.before.map(|before| before.origins[last.0 as usize]) {
            Some(origin) if origin.expansion != 0 => None,
            Some(origin) => NonZeroU32::new(origin.start + tree.tokens.range(last).end - tree.tokens.range(last).start),
            None => NonZeroU32::new(tree.tokens.range(last).end),
        };
        let text = |token| tree.tokens.text(token, &self.syntax.source);
        let next = (last.0 + 1..tree.tokens.count())
            .map(TokenIndex)
            .find(|&token| !tree.tokens.kind(token).is_trivia() || text(token).contains(&b'\n'));
        let end = end.filter(|_| next.is_none_or(|token| tree.tokens.kind(token) != TokenKind::Identifier));
        let mut before_form = (0..tree.main_token(used).0).rev().map(TokenIndex);
        let previous = before_form.find(|&token| !tree.tokens.kind(token).is_trivia());
        let is_in_arm = previous.is_some_and(|token| tree.tokens.kind(token) == TokenKind::Colon);
        Some(Step::Leaving { behind, word: [span.start, span.end], end, is_in_arm })
    }

    /// The names a pattern binds in place of its splice: one as itself, several as a tuple, and none as the empty
    /// block the splice stood in. The `mut` before the whole pattern stands before them where they are declared.
    fn names(&mut self, expansion: u32, node: NodeIndex, pattern: NodeIndex, kind: SiteKind, depth: u32) {
        let tree = &self.syntax.tree;
        let template = &self.source(expansion).tree;
        let at = template.main_token(node).0;
        let end = template.last_token(node).0;
        let used = self.expansion.get(expansion).map_or(SyntaxTree::ROOT, |found| found.piece.node);
        let is_mutable =
            kind == SiteKind::NamesDeclared && tree.kind(used) == NodeKind::Declaration && declares_mutable(tree, used);
        if is_mutable && !self.expansion.names_of(pattern).is_empty() {
            // The declaration's own token, before the node of the names starts.
            let start = template.tokens.range(TokenIndex(at)).start;
            let origin = TokenOrigin { start, expansion: self.mark(expansion) };
            self.token_push(TokenKind::Mut, b"mut", origin);
            self.token_push(TokenKind::Whitespace, b" ", origin);
        }
        let names = self.expansion.names_of(pattern);
        let added = |kind| Step::Added { expansion, kind, at };
        let is_tuple = names.len() > 1;
        let below = self.scratch.steps.len();
        if names.is_empty() {
            let close = self.close_step(NodeKind::Block, [0, 0]);
            if template.kind(node) == NodeKind::Block {
                let brace = |from| Step::Tokens { expansion, from, to: from + 1 };
                self.scratch.steps.extend([brace(at), brace(end), close]);
            } else {
                self.scratch.steps.extend([added(TokenKind::BraceOpen), added(TokenKind::BraceClose), close]);
            }
        }
        let close = self.close_step(NodeKind::Tuple, [0, 0]);
        if is_tuple {
            self.scratch.steps.push(added(TokenKind::ParenOpen));
        }
        for (index, bound) in names.iter().enumerate() {
            if index > 0 {
                self.scratch.steps.extend([added(TokenKind::Comma), added(TokenKind::Whitespace)]);
            }
            self.scratch.steps.push(Step::Node { expansion: 0, node: bound.name, depth: depth + u32::from(is_tuple) });
        }
        if is_tuple {
            self.scratch.steps.extend([added(TokenKind::ParenClose), close]);
        }
        self.scratch.steps[below..].reverse();
    }

    /// Moves the root, written last, to node 0, and ends the tokens with `Eof`.
    fn finish(mut self) -> Expanded {
        let end = TokenOrigin { start: self.syntax.source.len() as u32, expansion: 0 };
        let origin = self.before.and_then(|before| before.origins.last().copied()).unwrap_or(end);
        self.token_push(TokenKind::Eof, b"", origin);
        let DeclarationSyntax { source, tree, .. } = &mut self.output.syntax;
        if self.has_padded_names {
            tree.tokens.names_join(source);
        }
        let last = tree.tokens.count() - 1;
        if let (Some(kind), Some(data)) = (tree.kinds.pop(), tree.data.pop()) {
            tree.kinds[0] = kind;
            tree.data[0] = data;
            tree.main_token.pop();
            tree.last_token.pop();
            tree.last_token[0] = last;
        }
        SCRATCH.set(self.scratch);
        self.output.placed.sort_by_key(|placed| placed.node);
        self.output
    }
}

impl Expanded {
    /// Whether a bound on the tree cut it off, its one diagnostic.
    fn too_large(&self) -> bool {
        self.diagnostics.iter().any(|diagnostic| diagnostic.code == Code::NestingTooDeep)
    }

    /// Whether what starts at the token stands for a use of `if` and of nothing around it, `None` where it is no
    /// expansion's whole result.
    fn stands_for_if(&self, token: TokenIndex) -> Option<bool> {
        let mut origin = self.origins.get(token.0 as usize).copied()?;
        let mut found = None;
        while let Some(expanded) = self.expansion(origin.expansion).filter(|it| it.starts.contains(&origin.start)) {
            if !expanded.is_if {
                return Some(false);
            }
            found = Some(true);
            origin = TokenOrigin { start: expanded.word_start, expansion: expanded.outer };
        }
        found
    }

    /// Whether the expansion took code its loops do not own, itself or one whose template wrote its use.
    fn crossed(&self, crossed: &[u32], mut expansion: u32) -> bool {
        while let Some(expanded) = self.expansion(expansion) {
            if crossed.contains(&expansion) {
                return true;
            }
            expansion = expanded.outer;
        }
        false
    }

    /// Finds what each `break` and `continue` leaves. A bare one acts on the innermost loop around it but the one of
    /// an expansion that took it as lazy code, `meta.Code`, whose caller's loop it means, R-271, nor of one such a
    /// template wrote; a named one on the loop or labelled block of that name, wherever it stands, R-230. One in a
    /// loop's own bound is outside that loop. No jump leaves its function.
    fn jumps_resolve(&mut self, runs: &mut Runs) {
        let mut operands = std::mem::take(&mut self.placed);
        let typed = |placed: &Placed| placed.declared != SyntaxTree::ROOT;
        let tree = &self.syntax.tree;
        let is_jump = |node: &NodeIndex| matches!(tree.kind(*node), NodeKind::Break | NodeKind::Continue);
        let jumps: Vec<NodeIndex> = (1..tree.count()).map(NodeIndex).filter(is_jump).collect();
        if jumps.is_empty() {
            operands.retain(typed);
            self.placed = operands;
            return;
        }
        runs.parents_find(tree);
        let parents = &runs.parents;
        let mut crossed: Vec<u32> = Vec::new();
        let mut diagnostics = Vec::new();
        let mut resolved = Vec::with_capacity(jumps.len());
        for node in jumps {
            crossed.clear();
            let label = tree.slot(node, 0);
            let word = if tree.kind(node) == NodeKind::Break { "break" } else { "continue" };
            let mut target = None;
            // A quote's jumps resolve where its macro expands, and those in a form no template fits, whose own error
            // says why, mean a loop nobody knows.
            let mut unknown = false;
            let mut around = node;
            loop {
                let from = operands.partition_point(|placed| placed.node < around);
                let here = operands[from..].iter().take_while(|placed| placed.node == around);
                crossed.extend(here.filter(|placed| !placed.owned).map(|placed| placed.expansion));
                if around == SyntaxTree::ROOT {
                    break;
                }
                let is_bound = tree.kind(around) == NodeKind::Limit;
                around = NodeIndex(parents[around.0 as usize]);
                match (tree.kind(around), label) {
                    // A bound is evaluated before the loop it bounds.
                    (NodeKind::Loop, _) if is_bound => {}
                    (NodeKind::Function, _) => break,
                    (NodeKind::Quote | NodeKind::Form, _) => {
                        unknown = true;
                        break;
                    }
                    (NodeKind::Loop, Some(label)) if self.loop_named(around, label) => target = Some(around),
                    (NodeKind::Loop, None) if !self.crossed(&crossed, self.mark(around)) => target = Some(around),
                    (NodeKind::LabeledBlock, Some(label)) if self.labelled(around, label) => target = Some(around),
                    _ => {}
                }
                if target.is_some() {
                    break;
                }
            }
            let carries_value = tree.slot(node, 1).is_some();
            let refused = target.is_some_and(|target| match tree.kind(target) {
                NodeKind::LabeledBlock => word == "continue",
                _ => carries_value,
            });
            let at = self.token_span(node);
            let diagnostic = match label {
                _ if unknown || (target.is_some() && !refused) => None,
                Some(label) if refused && carries_value => {
                    let name = String::from_utf8_lossy(node_text(&self.syntax, label));
                    let message = format!("`break {name}` leaves a loop, which has no value");
                    Some(
                        Diagnostic::error(Code::JumpInvalid, message)
                            .with_primary(at, "takes no value here")
                            .with_help("a labelled block around the loop, `block:name { ... }`, leaves with one"),
                    )
                }
                Some(label) if refused => {
                    let name = String::from_utf8_lossy(node_text(&self.syntax, label));
                    let message = format!("`continue {name}` names a block, which has no next iteration");
                    Some(
                        Diagnostic::error(Code::JumpInvalid, message)
                            .with_primary(at, "leave the block with `break`")
                            .with_help("`break` leaves a labelled block"),
                    )
                }
                Some(label) => {
                    let name = String::from_utf8_lossy(node_text(&self.syntax, label));
                    let message = format!("no loop around this `{word}` is named `{name}`");
                    Some(
                        Diagnostic::error(Code::JumpInvalid, message)
                            .with_primary(at, format!("`{name}` names no loop here"))
                            .with_help(format!("a loop is named by its `for` variable or a label, `while:{name}`")),
                    )
                }
                None => Some(
                    Diagnostic::error(Code::JumpInvalid, format!("`{word}` stands outside a loop"))
                        .with_primary(at, "no loop of this function is around it"),
                ),
            };
            diagnostics.extend(diagnostic);
            let target = target.filter(|_| !refused).unwrap_or(SyntaxTree::ROOT);
            resolved.push(Jump { node, target });
        }
        operands.retain(typed);
        self.placed = operands;
        self.jumps = resolved;
        self.diagnostics.extend(diagnostics);
    }

    /// Whether the loop answers to the label: its own, or its `for`'s variable, R-230.
    fn loop_named(&self, node: NodeIndex, label: NodeIndex) -> bool {
        self.labelled(node, label) || self.is_variable(self.mark(node), label)
    }

    /// Whether the node's label is this one, by text and mark.
    fn labelled(&self, node: NodeIndex, label: NodeIndex) -> bool {
        self.syntax.tree.slot(node, 0).is_some_and(|own| {
            self.mark(own) == self.mark(label) && node_text(&self.syntax, own) == node_text(&self.syntax, label)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::panic::AssertUnwindSafe;
    use std::path::PathBuf;

    use harness::crash::NotSupported;

    use super::*;
    use crate::database::{Database, SourceText, shaders_refused};
    use crate::loader::{Layout, Library};
    use crate::query::Target;

    const STD_CORE: &str = include_str!("../../../lib/language/core.nl");

    /// A program of `language/core` and one function `main` with this body, and that function.
    fn program(body: &str) -> (Database, Declaration) {
        let mut database = Database::new(
            Layout { library: Library::of_scopes("/", &["engine", "std"]), project: PathBuf::from("/project") },
            1,
            shaders_refused,
        );
        let paths = [PathBuf::from("/project/main.nl"), PathBuf::from("/language/core.nl")];
        let source = format!("scope main;\n\nconst main := fn() {{\n{body}\n}};\n");
        let texts = [source.as_str(), STD_CORE].map(|text| SourceText::read(text.as_bytes().to_vec())).to_vec();
        database.apply_edit(&paths, texts);
        let file = database.file(&paths[0]).expect("main is held");
        let declaration = database.file_summary(file).declarations[0];
        (database, declaration)
    }

    fn expanded(body: &str) -> Expanded {
        let (database, declaration) = program(body);
        let expanded = database.expanded(declaration).expect("main expands");
        expanded.syntax.tree.spans_walk(|_| {}).unwrap_or_else(|error| panic!("{body}: {error}"));
        assert_eq!(expanded.origins.len(), expanded.syntax.tree.tokens.count() as usize, "an origin per token");
        expanded
    }

    /// The body's core text on one line, without the function's braces.
    fn core(body: &str) -> String {
        let expanded = expanded(body);
        assert_eq!(expanded.diagnostics, [], "{body}");
        let text = expanded.body_text().expect("main has a body");
        let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
        words.strip_prefix("{ ").and_then(|words| words.strip_suffix(" }")).expect("a block").to_owned()
    }

    fn codes(body: &str) -> Vec<(Code, String)> {
        let expanded = expanded(body);
        expanded.diagnostics.into_iter().map(|diagnostic| (diagnostic.code, diagnostic.message)).collect()
    }

    #[test]
    fn std_core_declares_every_control_form_once() {
        let (database, _) = program("");
        let table = queries::prelude_templates(&database);
        let mut written: Vec<String> = Vec::new();
        for known in &table.declared {
            let Some(template) = queries::template(&database, known.declaration) else { continue };
            assert_eq!(template.skeleton, known.skeleton, "read from the name alone");
            // The operators of ranges are functions, no template.
            written.extend(template.fault.is_none().then(|| template.skeleton.written()));
        }
        written.sort_unstable();
        let expected = [
            "(_ and _)",
            "(_ or _)",
            "(for _ in _ {_})",
            "(for:_ _ in _ {_})",
            "(if _ and _ {_} else _)",
            "(if _ and _ {_})",
            "(if _ and _: _)",
            "(if _ {_} else _)",
            "(if _ {_})",
            "(if _: _)",
            "(if let _ := _ and _ {_} else _)",
            "(if let _ := _ and _ {_})",
            "(if let _ := _ and _: _)",
            "(if let _ := _ {_} else _)",
            "(if let _ := _ {_})",
            "(if let _ := _: _)",
            "(let _ := _ else {_})",
            "(not _)",
            "(while _ and _ limit _ {_})",
            "(while _ and _ {_})",
            "(while _ limit _ {_})",
            "(while _ {_})",
            "(while let _ := _ and _ limit _ {_})",
            "(while let _ := _ and _ {_})",
            "(while let _ := _ limit _ {_})",
            "(while let _ := _ {_})",
            "(while:_ _ and _ limit _ {_})",
            "(while:_ _ and _ {_})",
            "(while:_ _ limit _ {_})",
            "(while:_ _ {_})",
            "(while:_ let _ := _ and _ limit _ {_})",
            "(while:_ let _ := _ and _ {_})",
            "(while:_ let _ := _ limit _ {_})",
            "(while:_ let _ := _ {_})",
            "(with _ = _ {_})",
        ];
        assert_eq!(written, expected);
    }

    #[test]
    fn forms_expand_to_their_core() {
        let cases = [
            ("if ready { go(); }", "switch ready { case true: { go(); }; case false: {}; }"),
            (
                "if a { b(); } else if c { d(); } else { e(); }",
                "switch a { case true: { b(); }; case false: { switch c { case true: { d(); }; case false: { e(); }; } }; }",
            ),
            (
                "if let .some(port) := found and port > 1024 and open { a(); }",
                "switch found { case .some(port) if port > 1024 and open: { a(); }; case _: {}; }",
            ),
            (
                "if let .some(x) := found and not x { a(); }",
                "switch found { case .some(x) if switch x { case true: { false }; case false: { true }; }: { a(); }; case _: \
                 {}; }",
            ),
            (
                "while count < bound { step(); }",
                "loop limit none { switch count < bound { case true: { step(); }; case false: { break; }; } }",
            ),
            (
                "while more limit iterations 8 { step(); }",
                "loop limit iterations 8 { switch more { case true: { step(); }; case false: { break; }; } }",
            ),
            (
                "while more limit none { step(); }",
                "loop limit none { switch more { case true: { step(); }; case false: { break; }; } }",
            ),
            (
                "while:retry more { step(); }",
                "loop:retry limit none { switch more { case true: { step(); }; case false: { break; }; } }",
            ),
            (
                "while let .some(x) := next() and x > 2 limit iterations 4 { use(x); }",
                "loop limit iterations 4 { switch next() { case .some(x) if x > 2: { use(x); }; case _: { break; }; } }",
            ),
            (
                "for value in values { use(value); }",
                "{ let mut walk := values.walk(); loop limit none { switch walk.next() { case .some(value): { \
                 use(value); }; case .none: { break; }; } } }",
            ),
            (
                "for index in 0..n {}",
                "{ let mut walk := (0 .. n).walk(); loop limit none { switch walk.next() { case .some(index): {}; case \
                 .none: { break; }; } } }",
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(core(source), expected, "{source}");
        }
    }

    #[test]
    fn a_short_if_is_the_switch_of_the_one_with_braces() {
        for (short, braces) in [
            ("if a: return;", "if a { return; }"),
            ("if a < 1: exit(1);", "if a < 1 { exit(1); }"),
            ("if let .some(v) := o(): return v;", "if let .some(v) := o() { return v; }"),
            (
                "if a and let .some(v) := o() and v > 1: return v;",
                "if a and let .some(v) := o() and v > 1 { return v; }",
            ),
            ("if let .some(v) := o() and v > 1: return v;", "if let .some(v) := o() and v > 1 { return v; }"),
        ] {
            assert_eq!(core(short), core(braces), "{short}");
        }
        assert_eq!(core("if a: return;"), "switch a { case true: { return; }; case false: {}; }");
    }

    #[test]
    fn let_else_declares_the_names_its_pattern_binds() {
        let cases = [
            (
                "let .some(v) := choice else { return; }; use(v);",
                "let v := switch choice { case .some(v): { v }; case _: { return; }; }; use(v);",
            ),
            (
                "let .{ left, right = .some(other) } := pair else { return; };",
                "let (left, other) := switch pair { case .{ left, right = .some(other) }: { (left, other) }; case _: { \
                 return; }; };",
            ),
            ("let .none := choice else { return; };", "switch choice { case .none: {}; case _: { return; }; };"),
        ];
        for (source, expected) in cases {
            assert_eq!(core(source), expected, "{source}");
        }
    }

    #[test]
    fn boolean_operators_split_a_flat_chain_loosest_first() {
        let and =
            |left: &str, right: &str| format!("switch {left} {{ case true: {{ {right} }}; case false: {{ false }}; }}");
        let or =
            |left: &str, right: &str| format!("switch {left} {{ case true: {{ true }}; case false: {{ {right} }}; }}");
        let not = |value: &str| format!("switch {value} {{ case true: {{ false }}; case false: {{ true }}; }}");
        let cases = [
            ("a and b", and("a", "b")),
            ("a < 1 or b == c", or("a < 1", "b == c")),
            ("a and b and c", and(&and("a", "b"), "c")),
            ("not a and not b", and(&not("a"), &not("b"))),
            ("not not a", not(&not("a"))),
            ("a and (b or c)", and("a", &format!("({})", or("b", "c")))),
        ];
        for (source, expected) in cases {
            assert_eq!(core(&format!("let x := {source};")), format!("let x := {expected};"), "{source}");
            assert_eq!(core(&format!("x = {source};")), format!("x = {expected};"), "assigned {source}");
            assert_eq!(core(&format!("return {source};")), format!("return {expected};"), "returned {source}");
        }
        // Two groups without an order are the fold's error, and stay as written.
        assert_eq!(core("x = a and b or c;"), "x = a and b or c;");
    }

    /// Per jump in order, the source text its target's use starts with: `None` for a target a template's loop is.
    fn jump_words(body: &str) -> Vec<Option<String>> {
        let expanded = expanded(body);
        assert_eq!(expanded.diagnostics, [], "{body}");
        let start = "const main := fn() {\n".len();
        let user = expanded.jumps.iter().filter(|jump| expanded.mark(jump.node) == 0);
        user.map(|jump| {
            let target = expanded.jump_target(jump.node)?;
            let from = expanded.token_span(target).start as usize - start;
            Some(body[from..].chars().take_while(|character| *character != ' ').collect())
        })
        .collect()
    }

    #[test]
    fn jumps_reach_the_loop_they_mean() {
        let some = |word: &str| Some(word.to_owned());
        // A bare one acts on the form that owns the body, through any `if`.
        assert_eq!(jump_words("for a in b { if c { break; } else { continue; } }"), [some("for"), some("for")]);
        // Lazy code belongs to the caller's loop: the condition of a `while` is not inside it, R-271.
        assert_eq!(jump_words("loop limit none { while (if a { break; } else { b }) { c(); } }"), [some("loop")]);
        assert_eq!(jump_words("for:x a in b { while c and (if d { break; } else { e }) {} }"), [some("for:x")]);
        // A named one takes the loop's variable or its label from any depth, R-230.
        let nested = "for row in rows { while:in_cell a { if b { continue row; } break in_cell; } }";
        assert_eq!(jump_words(nested), [some("for"), some("while:in_cell")]);
        assert_eq!(jump_words("block:done { for a in b { break done; } }"), [some("block:done")]);
    }

    #[test]
    fn a_templates_own_break_leaves_its_own_loop() {
        let expanded = expanded("while a { while b { c(); } }");
        let marks: Vec<(u32, u32)> =
            expanded.jumps.iter().map(|jump| (expanded.mark(jump.node), expanded.mark(jump.target))).collect();
        assert_eq!(marks.len(), 2);
        assert!(marks.iter().all(|&(jump, target)| jump == target && jump != 0), "{marks:?}");
        assert_ne!(marks[0], marks[1], "each use has its own mark");
    }

    #[test]
    fn a_jump_without_a_target_is_one_error() {
        let outside = codes("break;");
        assert_eq!(outside, [(Code::JumpInvalid, "`break` stands outside a loop".to_owned())]);
        assert_eq!(codes("for a in b { const leave := fn() { break; }; }"), outside, "`fn` resets the loop");
        assert_eq!(codes("while (if a { break; } else { b }) {}"), outside, "the condition is outside its loop");
        let unknown = [(Code::JumpInvalid, "no loop around this `continue` is named `cell`".to_owned())];
        assert_eq!(codes("for row in rows { continue cell; }"), unknown);
        assert_eq!(codes("for (cell, other) in rows { continue cell; }"), unknown, "a tuple labels nothing");
        assert_eq!(codes("block:done { continue done; }")[0].0, Code::JumpInvalid);
    }

    #[test]
    fn tokens_keep_their_origin() {
        let body = "    if ready { go(); }\n    if ready { stop(); }";
        let (database, declaration) = program(body);
        let written = database.declaration_syntax(declaration).expect("main has a copy");
        let expanded = database.expanded(declaration).expect("main expands");
        let mut templates: Vec<Vec<(String, u32)>> = vec![Vec::new(); 2];
        for (token, origin) in expanded.expansion_tokens() {
            let text = String::from_utf8_lossy(token_text(&expanded.syntax, token)).into_owned();
            match origin.expansion {
                0 => assert!(written.source[origin.start as usize..].starts_with(text.as_bytes()), "{text}"),
                expansion => templates[expansion as usize - 1].push((text, origin.start)),
            }
        }
        assert_eq!(templates[0], templates[1], "both uses copy one definition's tokens");
        assert_eq!(templates[0][0].0, "switch");
        let tree = &expanded.syntax.tree;
        let switch = (0..tree.count()).map(NodeIndex).find(|&node| tree.kind(node) == NodeKind::Switch);
        let span = expanded.token_span(switch.expect("a switch"));
        assert_eq!(&written.source[span.start as usize..span.end as usize], b"if", "the template's code is at its use");
    }

    #[test]
    fn a_templates_local_has_its_own_mark() {
        let expanded = expanded("let walk := 1; for a in walk { use(walk); }");
        let tree = &expanded.syntax.tree;
        let walks: Vec<u32> = (0..tree.count())
            .map(NodeIndex)
            .filter(|&node| tree.kind(node) == NodeKind::Identifier && node_text(&expanded.syntax, node) == b"walk")
            .map(|node| expanded.mark(node))
            .collect();
        assert_eq!(walks.iter().filter(|&&mark| mark == 0).count(), 3, "the user's three: {walks:?}");
        assert_eq!(walks.iter().filter(|&&mark| mark == 1).count(), 2, "the template's two: {walks:?}");
    }

    #[test]
    fn uses_of_one_shape_share_a_copy() {
        let (database, declaration) = program("if a { b(); } if c { d(); } if e < f { g(); } else { h(); }");
        let expansion = database.expansion(declaration).expect("main expands");
        let copies: Vec<TemplateCopyId> = expansion.uses.iter().map(|found| found.copy).collect();
        assert_eq!(copies.len(), 3);
        assert_eq!(copies[0], copies[1]);
        assert_ne!(copies[0], copies[2]);
    }

    #[test]
    fn a_form_no_template_fits_is_one_error() {
        let one = |body: &str| {
            let found = codes(body);
            assert_eq!(found.len(), 1, "{body}: {found:?}");
            found[0].clone()
        };
        let (code, message) = one("if a { b(); } else 2;");
        assert_eq!((code, message.as_str()), (Code::UnexpectedToken, "an `else` takes a block or another `if`"));
        let (code, message) = one("while let .some(x) := a { break; } else { c(); }");
        assert_eq!(
            (code, message.as_str()),
            (Code::UnexpectedToken, "no form `(while let _ := _ {_} else {_})` is declared")
        );
        assert_eq!(one("if let .some(x) := a or b { c(); }").0, Code::UnexpectedToken);
        assert_eq!(one("let x := a b;").1, "no form `(a _)` is declared");
        for (body, symbol) in [("let x := a -b;", "`-`"), ("let x := a .b;", "`.`")] {
            let (_, message) = one(body);
            assert!(message.starts_with(&format!("{symbol} touches only what follows it")), "{body}: {message}");
        }
        assert_eq!(one("let x: u8 = a else { return; };").0, Code::UnexpectedToken);
    }

    #[test]
    fn a_requires_clause_keeps_its_own_conjunction() {
        assert_eq!(
            core("let mut health: u32 = 100 requires health > 0 and health <= most;"),
            "let mut health: u32 = 100 requires health > 0 and health <= most;"
        );
        assert_eq!(
            core("let mut health: u32 = 100 requires not dead and health > 0 and (a or b);"),
            "let mut health: u32 = 100 requires (switch dead { case true: { false }; case false: { true }; }) and health > 0 \
             and (switch a { case true: { true }; case false: { b }; });"
        );
    }

    #[test]
    fn a_membership_test_is_an_operand_like_any_other() {
        let clauses = [
            ("T: Formattable", "T: Formattable"),
            ("count > 0 and T: Hashable", "count > 0 and T: Hashable"),
            ("(T: Formattable)", "(T: Formattable)"),
            ("not T: Formattable", "(switch (T: Formattable) { case true: { false }; case false: { true }; })"),
            (
                "count > 0 and not T: Formattable and T: Hashable",
                "count > 0 and (switch (T: Formattable) { case true: { false }; case false: { true }; }) and T: Hashable",
            ),
            ("(T: Numeric or T == b8)", "(switch (T: Numeric) { case true: { true }; case false: { T == b8 }; })"),
            (
                "(T == b8 or T: Ordered + Hashable)",
                "(switch T == b8 { case true: { true }; case false: { (T: Ordered + Hashable) }; })",
            ),
        ];
        for (clause, expected) in clauses {
            let written = core(&format!("let mut health: u32 = 100 requires {clause};"));
            assert_eq!(written, format!("let mut health: u32 = 100 requires {expected};"));
        }
    }

    #[test]
    fn a_limit_clause_keeps_its_own_conjunction() {
        assert_eq!(
            core("while a limit iterations 8 and calls 3 { b(); }"),
            "loop limit iterations 8 and calls 3 { switch a { case true: { b(); }; case false: { break; }; } }"
        );
    }

    #[test]
    fn a_form_stands_in_parentheses_where_operands_alone_are_read() {
        let form = "(switch a { case true: { false }; case false: { true }; })";
        assert_eq!(core("loop limit iterations not a { b(); }"), format!("loop limit iterations {form} {{ b(); }}"));
        assert_eq!(core("let x: not a = 1;"), format!("let x: {form} = 1;"));
        assert_eq!(core("const X := struct { y: not a; };"), format!("const X := struct {{ y: {form}; }};"));
        assert_eq!(
            core("const X := fn(y: not a) -> not a {};"),
            format!("const X := fn( y: {form}, ) -> {form} {{}};")
        );
    }

    #[test]
    fn a_constant_in_a_pattern_binds_nothing() {
        let cases = [
            (
                "const LEVEL := 3; let .{ level = LEVEL, port } := found else { return; };",
                "const LEVEL := 3; let port := switch found { case .{ level = LEVEL, port }: { port }; case _: { return; }; };",
            ),
            (
                "const .{ LEVEL, other as PORT } := scope \"x\"; { let .{ level = LEVEL, port = PORT } := found else { \
                 return; }; }",
                "const .{ LEVEL, other as PORT } := scope \"x\"; { switch found { case .{ level = LEVEL, port = PORT }: {}; \
                 case _: { return; }; }; }",
            ),
            // A bare field name binds that field, and `main` is the file's constant.
            (
                "let .{ main, level = main, port } := found else { return; };",
                "let (main, port) := switch found { case .{ main, level = main, port }: { (main, port) }; case _: { \
                 return; }; };",
            ),
            // A new name binds, one of a constant too.
            (
                "let .{ level as depth, port as main } := found else { return; };",
                "let (depth, main) := switch found { case .{ level as depth, port as main }: { (depth, main) }; case _: { \
                 return; }; };",
            ),
            // One of a block that ended is out of sight.
            (
                "{ const LEVEL := 3; } let .some(LEVEL) := found else { return; };",
                "{ const LEVEL := 3; } let LEVEL := switch found { case .some(LEVEL): { LEVEL }; case _: { return; }; };",
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(core(source), expected, "{source}");
        }
    }

    #[test]
    fn a_mut_before_a_pattern_covers_every_name() {
        let cases = [
            (
                "let mut (a, b, _) := pair else { return; };",
                "let mut (a, b) := switch pair { case (a, b, _): { (a, b) }; case _: { return; }; };",
            ),
            (
                "let mut .some(a) := found else { return; };",
                "let mut a := switch found { case .some(a): { a }; case _: { return; }; };",
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(core(source), expected, "{source}");
        }
    }

    #[test]
    fn a_declaration_that_did_not_parse_has_no_expansion() {
        let (database, declaration) = program("if let .some(x) := a and { b(); }");
        let file = declaration.file(&database);
        assert_eq!(database.file_diagnostics(file).len(), 1, "the parser refuses the `and`");
        assert_eq!(database.expanded(declaration), None);
    }

    #[test]
    fn a_later_let_of_a_form_is_an_entry_of_its_guard() {
        assert_eq!(
            core("if let .some(x) := a and x > 2 and let .some(y) := f(x) { b(y); }"),
            "switch a { case .some(x) if x > 2 and let .some(y) := f(x): { b(y); }; case _: {}; }"
        );
    }

    #[test]
    fn a_form_takes_its_conditions_and_lets_in_any_order() {
        let cases = [
            (
                "if a and let .some(x) := b { c(x); } else { d(); }",
                "switch a { case true if let .some(x) := b: { c(x); }; case _: { d(); }; }",
            ),
            // One arm and one `else`, however many entries.
            (
                "if a is .some(_) or b { c(); } else if not a and b and let x := c and x > 2 and let y := f(x) { d(y); } \
                 else { e(); }",
                "switch switch a is .some(_) { case true: { true }; case false: { b }; } { case true: { c(); }; case false: { \
                 switch switch a { case true: { false }; case false: { true }; } { case true if b and let x := c and x > 2 \
                 and let y := f(x): { d(y); }; case _: { e(); }; } }; }",
            ),
            (
                "while a and let .some(x) := next() { b(x); }",
                "loop limit none { switch a { case true if let .some(x) := next(): { b(x); }; case _: { break; }; } }",
            ),
            (
                "while:x a and let y := b limit iterations 3 { break x; }",
                "loop:x limit iterations 3 { switch a { case true if let y := b: { break x; }; case _: { break; }; } }",
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(core(source), expected, "{source}");
        }
        for form in ["if", "while"] {
            for conditions in [
                "a or let .some(x) := b",
                "not let .some(x) := b",
                "a and not let .some(x) := b",
                "a and b or let .some(x) := c",
                "let .some(x) := a and b + let y := c",
                "a or b and let .some(x) := c",
                "let .some(x) := a and b or c",
            ] {
                let body = format!("{form} {conditions} {{ d(); }}");
                assert_eq!(codes(&body).len(), 1, "{body}");
            }
        }
        // The value after `:=` is a value, so the parser refuses a `let` in it.
        let (database, declaration) = program("if let .some(x) := a or let y := b { d(); }");
        assert_eq!(database.file_diagnostics(declaration.file(&database)).len(), 1);
        assert_eq!(codes("if (a or b) and not c and let .some(x) := d { e(x); }"), []);
    }

    #[test]
    fn a_value_leaves_a_labelled_block_alone() {
        for body in ["for x in xs { break x 3; }", "while:x a { break x 3; }", "loop:x { break x 3; }"] {
            let found = codes(body);
            assert_eq!(found.len(), 1, "{body}: {found:?}");
            assert_eq!(found[0].0, Code::JumpInvalid, "{body}");
        }
        assert_eq!(codes("let y := block:x { for a in b { break x 3; } 4 };"), []);
    }

    #[test]
    fn a_core_deeper_than_the_parser_reads_keeps_its_text() {
        let text = core(&format!("x = {};", vec!["a"; 300].join(" and ")));
        assert_eq!(text.matches("switch").count(), 299);
        assert!(text.ends_with("case false: { false }; };"), "{}", &text[text.len() - 60..]);
    }

    #[test]
    fn a_chain_past_the_nesting_bound_is_one_error() {
        let chain = |count: u32| format!("x = {};", vec!["a"; count as usize].join(" and "));
        assert_eq!(codes(&chain(CORE_NESTING_MAX / 2)), []);
        let found = codes(&chain(CORE_NESTING_MAX * 40));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, Code::NestingTooDeep);
    }

    #[test]
    fn a_quote_keeps_its_forms() {
        let text = core("let code := quote { if a { break; } };");
        assert_eq!(text, "let code := quote { if a { break; } };");
    }

    const STD_META: &str = include_str!("../../../lib/std/meta.nl");
    const HEAD: &str = "scope main;\n\nconst meta := scope \"std/meta\";\n\n";

    /// A program of `std` and these files of the project, the first one `main.nl`'s text without its scope line and its
    /// import of `std/meta`.
    fn project(main: &str, others: &[(&str, &str)]) -> (Database, SourceFile) {
        let mut database = Database::new(
            Layout { library: Library::of_scopes("/", &["engine", "std"]), project: PathBuf::from("/project") },
            1,
            shaders_refused,
        );
        let mut files = vec![(PathBuf::from("/project/main.nl"), format!("{HEAD}{main}"))];
        files.extend(others.iter().map(|(path, text)| (PathBuf::from(path), (*text).to_owned())));
        files.push((PathBuf::from("/language/core.nl"), STD_CORE.to_owned()));
        files.push((PathBuf::from("/std/meta.nl"), STD_META.to_owned()));
        files.sort();
        let (paths, texts): (Vec<_>, Vec<_>) = files.into_iter().unzip();
        let texts = texts.into_iter().map(|text| SourceText::read(text.into_bytes())).collect();
        database.apply_edit(&paths, texts);
        let file = database.file(&PathBuf::from("/project/main.nl")).expect("main is held");
        assert_eq!(*database.file_diagnostics(file), [], "{main}");
        (database, file)
    }

    /// The core text of the file's last declaration's body, and what every declaration's signature and expansion
    /// reports.
    fn project_core(main: &str, others: &[(&str, &str)]) -> (String, Vec<Diagnostic>) {
        let (database, file) = project(main, others);
        let mut text = String::new();
        let mut diagnostics = Vec::new();
        for &declaration in &database.file_summary(file).declarations {
            if queries::is_template(&database, declaration) {
                diagnostics.extend(database.declaration_signature(declaration).diagnostics.iter().cloned());
            }
            let Some(expanded) = database.expanded(declaration) else { continue };
            expanded.syntax.tree.spans_walk(|_| {}).unwrap_or_else(|error| panic!("{main}: {error}"));
            assert_eq!(expanded.origins.len(), expanded.syntax.tree.tokens.count() as usize, "an origin per token");
            // One with a diagnostic may still have become its core.
            let holds_form = expanded.syntax.tree.kinds.contains(&NodeKind::Form);
            // Nor is a macro's call a form, which the tree alone does not tell from a function's.
            let may_hold_macro = expanded.incomplete && expanded.syntax.tree.kinds.contains(&NodeKind::Call);
            let is_told = expanded.incomplete == holds_form || may_hold_macro || !expanded.diagnostics.is_empty();
            assert!(is_told, "{main}");
            text = expanded.body_text().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
            diagnostics.extend(expanded.diagnostics);
        }
        (text, diagnostics)
    }

    fn project_expands(main: &str, others: &[(&str, &str)], expected: &str) {
        let (text, diagnostics) = project_core(main, others);
        assert_eq!(diagnostics, [], "{main}");
        assert_eq!(text, expected, "{main}");
    }

    const UNLESS: &str = "const (unless _ {_}) := fn(condition: b8, $body: meta.Code) -> meta.Code {\n    return quote \
                          {\n        switch $condition {\n            case true: {};\n            case false: { $body };\n        \
                          }\n    };\n};\n";

    #[test]
    fn a_form_of_the_file_expands() {
        let main = format!("{UNLESS}const main := fn() {{ unless ready {{ go(); }} }};\n");
        project_expands(&main, &[], "{ switch ready { case true: {}; case false: { go(); }; } }");
    }

    #[test]
    fn a_form_is_seen_where_its_public_declaration_is_imported() {
        let library = |public: &str| format!("scope library;\n\nconst meta := scope \"std/meta\";\n\n{public}{UNLESS}");
        let main = "const library := scope \"library\";\nconst main := fn() { unless ready { go(); } };\n";
        let public = library("pub ");
        project_expands(
            main,
            &[("/project/library.nl", &public)],
            "{ switch ready { case true: {}; case false: { go(); }; } }",
        );
        let private = library("");
        let (_, diagnostics) = project_core(main, &[("/project/library.nl", &private)]);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].message, "no form `(unless _ {_})` is declared");
        // A scope pattern imports the scope as its one name does.
        let library = public.replacen("pub const (", "pub const helper := 1;\npub const (", 1);
        let main = "const .{ helper } := scope \"library\";\nconst main := fn() { unless ready { go(); } };\n";
        project_expands(
            main,
            &[("/project/library.nl", &library)],
            "{ switch ready { case true: {}; case false: { go(); }; } }",
        );
        // An import of an import brings nothing.
        let between = "scope between;\n\npub const library := scope \"library\";\n";
        let main = "const between := scope \"between\";\nconst main := fn() { unless ready { go(); } };\n";
        let (_, diagnostics) =
            project_core(main, &[("/project/library.nl", &public), ("/project/between.nl", between)]);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        let main = "const .{ library } := scope \"between\";\nconst main := fn() { unless ready { go(); } };\n";
        let (_, diagnostics) =
            project_core(main, &[("/project/library.nl", &public), ("/project/between.nl", between)]);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    }

    #[test]
    fn a_pattern_over_a_directory_imports_the_scopes_it_reaches() {
        let forms =
            format!("scope forms;\n\nconst .{{ meta }} := scope \"std\";\n\npub const helper := 1;\npub {UNLESS}");
        for pattern in [".{ forms }", ".{ forms as shapes }", ".{ forms = .{ helper } }"] {
            let main =
                format!("const {pattern} := scope \"kit\";\nconst main := fn() {{ unless ready {{ go(); }} }};\n");
            let (mut database, file) = project(&main, &[("/project/kit/forms.nl", &forms)]);
            let listed =
                [("/project/kit", vec!["forms.nl"]), ("/language", vec!["core.nl"]), ("/std", vec!["meta.nl"])];
            let listed = listed.map(|(directory, names)| {
                let directory = PathBuf::from(directory);
                let held = names.into_iter().map(|name| directory.join(name)).collect();
                (directory, held)
            });
            database.program_set(database.files().to_vec(), listed.into());
            let declaration = *database.file_summary(file).declarations.last().expect("main");
            let expanded = database.expanded(declaration).expect("main expands");
            assert_eq!(expanded.diagnostics, [], "{pattern}");
            assert!(!expanded.syntax.tree.kinds.contains(&NodeKind::Form), "{pattern}: {:?}", expanded.body_text());
        }
    }

    /// The checker's diagnostics of the main file.
    fn project_checks(main: &str) -> Vec<Diagnostic> {
        let (database, file) = project(main, &[]);
        database.file_check_diagnostics(file)
    }

    #[test]
    fn a_boolean_operator_gives_a_local_its_value() {
        for value in ["a and b", "a or b", "not a", "(a and b) or not b"] {
            let main = format!("const main := fn(a: b8, b: b8) -> b8 {{ let both := {value}; return both; }};\n");
            assert_eq!(project_checks(&main), [], "{value}");
        }
    }

    #[test]
    fn a_name_a_let_else_may_not_bind_is_one_error() {
        let main = "const main := fn(found: u32) {
            let mut count: u32 = 1;
            count = 2;
            if count == 2 { let count := found else { return; }; }
        };\n";
        let diagnostics = project_checks(main);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].code, Code::NameTaken);
    }

    #[test]
    fn a_template_of_a_later_phase_hides_no_other_ones_error() {
        let waits =
            used_once("later _", "$v: meta.Code", "unroll for x in $v { }", "a();").replacen("main", "first", 1);
        let main = format!("{waits}{}", used_once("ping {_}", "$body: meta.Code", "ping { $body }", "b();"));
        let (database, file) = project(&main, &[]);
        let (diagnostics, unsupported) = database.file_check(file);
        assert!(diagnostics.iter().any(|diagnostic| diagnostic.message.contains("ping")), "{diagnostics:?}");
        assert_eq!(unsupported, Some(NotSupported("P5")));
        // A use waits for the phase too, of the template itself and of one that needs it.
        let later = used_once("later _", "$v: meta.Code", "unroll for x in $v { }", "later a;");
        let through = used_once("through _", "$v: meta.Code", "later $v", "through a;").replacen("main", "last", 1);
        let (database, file) = project(&format!("{later}{through}"), &[]);
        for name in ["main", "last"] {
            let declarations = &database.file_summary(file).declarations;
            let named = |declaration: &&Declaration| queries::declaration_name(&database, **declaration) == name;
            let declaration = *declarations.iter().find(named).expect("declared");
            let checked = harness::crash::not_supported_catch(AssertUnwindSafe(|| database.body_check(declaration)));
            assert_eq!(checked.err(), Some(NotSupported("P5")), "{name}");
        }
    }

    #[test]
    fn a_quote_that_holds_forms_expands_to_the_core() {
        let main = "const (until _ {_}) := fn($condition: meta.Code, $body: meta.LoopBody) -> meta.Code {
            return quote { while not $condition { $body } };
        };
        const main := fn() { until done or late { if a { break; } } };\n";
        project_expands(
            main,
            &[],
            "{ loop limit none { switch switch (switch done { case true: { true }; case false: { late }; }) { case true: { \
             false }; case false: { true }; } { case true: { switch a { case true: { break; }; case false: {}; } }; case false: { \
             break; }; } } }",
        );
        let (database, file) = project(main, &[]);
        let declaration = *database.file_summary(file).declarations.last().expect("main");
        let expanded = database.expanded(declaration).expect("main expands");
        let looped = expanded.syntax.tree.kinds.iter().position(|&kind| kind == NodeKind::Loop).expect("one loop");
        assert_eq!(expanded.jumps.len(), 2);
        assert!(expanded.jumps.iter().all(|jump| jump.target == NodeIndex(looped as u32)), "{:?}", expanded.jumps);
        // The `while` was written by `until`, which the user wrote, and an error in either is at the user's word.
        let outers: Vec<u32> = expanded.expansions.iter().map(|expanded| expanded.outer).collect();
        let until = expanded.expansions[..].iter().position(|it| it.template.file(&database) == file).expect("until");
        assert_eq!(outers.iter().filter(|&&outer| outer == until as u32 + 1).count(), 2, "{outers:?}");
        let words = expanded.expansions.iter().filter(|it| it.outer != 0).map(|it| it.word);
        assert!(words.into_iter().all(|word| word == expanded.expansions[until].word));
    }

    #[test]
    fn a_break_in_code_reaches_the_callers_loop_through_nested_forms() {
        let forever = |owner: &str| {
            format!(
                "const (forever {{_}}) := fn($body: meta.{owner}) -> meta.Code {{ return quote {{ while true {{ $body }} \
                 }}; }};\nconst main := fn() {{ loop:outer limit none {{ forever {{ break; }} }} }};\n"
            )
        };
        for (owner, is_outer) in [("Code", true), ("LoopBody", false)] {
            let (database, file) = project(&forever(owner), &[]);
            let declaration = *database.file_summary(file).declarations.last().expect("main");
            let expanded = database.expanded(declaration).expect("main expands");
            let written = expanded.jumps.iter().find(|jump| expanded.mark(jump.node) == 0).expect("the user's break");
            assert_eq!(expanded.mark(written.target) == 0, is_outer, "meta.{owner}");
        }
    }

    #[test]
    fn an_eager_operand_runs_once_in_the_written_order() {
        let twice = "const (twice _ and_then _) := fn(first: u32, second: u32) -> meta.Code {
            return quote { use($second, $first, $first); };
        };\n";
        let main = format!("{twice}const main := fn() {{ twice a() and_then b() + 1; }};\n");
        let expected = "{ { let first: u32 = a(); let second: u32 = b() + 1; use(second, first, first); }; }";
        project_expands(&main, &[], expected);
        // A name of the quote's own stays apart from the temporary's.
        let shadowing = "const (twice _) := fn(value: $T) -> meta.Code {
            return quote { let value := $value; use(value, $value); };
        };
        const main := fn() { twice a(); };\n";
        let expected = "{ { let value_operand := a(); let value := value_operand; use(value, value_operand); }; }";
        project_expands(shadowing, &[], expected);
        let (database, file) = project(shadowing, &[]);
        let declaration = *database.file_summary(file).declarations.last().expect("main");
        let expanded = database.expanded(declaration).expect("main expands");
        assert_eq!(expanded.temporaries.len(), 1);
        assert_eq!(expanded.syntax.tree.kind(expanded.temporaries[0]), NodeKind::Declaration);
    }

    #[test]
    fn a_lazy_operand_spliced_twice_runs_twice() {
        let main = "const (twice {_}) := fn($body: meta.Code) -> meta.Code { return quote { $body; $body; }; };
        const main := fn() { twice { a(); } };\n";
        project_expands(main, &[], "{ { { a(); }; { a(); }; } }");
    }

    #[test]
    fn a_templates_free_name_is_of_its_own_scope() {
        let library = "scope library;\n\nconst meta := scope \"std/meta\";\nconst limit_of := fn() -> u32 { return 3; \
                       };\npub const (capped _) := fn($count: meta.Code) -> meta.Code { return quote { $count < \
                       limit_of() }; };\n";
        let main = "const library := scope \"library\";
        const main := fn() { let limit_of := 1; use((capped limit_of)); };\n";
        let (database, file) = project(main, &[("/project/library.nl", library)]);
        let declaration = *database.file_summary(file).declarations.last().expect("main");
        let expanded = database.expanded(declaration).expect("main expands");
        let tree = &expanded.syntax.tree;
        let names = (0..tree.count()).map(NodeIndex).filter(|&node| {
            tree.kind(node) == NodeKind::Identifier && node_text(&expanded.syntax, node) == b"limit_of"
        });
        let scopes: Vec<Option<PathBuf>> = names
            .map(|name| expanded.definition(name).map(|template| database.path(template.file(&database)).to_owned()))
            .collect();
        assert_eq!(scopes, [None, None, Some(PathBuf::from("/project/library.nl"))]);
    }

    #[test]
    fn a_quote_of_one_statement_stands_for_the_statement() {
        let main = "const (bind _ to _) := fn($name: meta.Pattern, value: $T) -> meta.Code {
            return quote { let $name := $value; };
        };
        const (leave _) := fn($value: meta.Code) -> meta.Code { return quote { return $value; }; };
        const main := fn() { bind (a, b) to pair(); use(a, b); leave a; };\n";
        project_expands(main, &[], "{ let (a, b) := pair(); use(a, b); return a; }");
    }

    #[test]
    fn a_quote_of_one_form_declares_with_its_semicolon() {
        let forms = "const (bind _ to _) := fn($p: meta.Pattern, value: $T) -> meta.Code {
            return quote { let $p := $value; };
        };
        const (try _ from _) := fn($p: meta.Pattern, $v: meta.Code) -> meta.Code {
            return quote { let $p := $v else { return; }; };
        };\n";
        let cases = [
            ("bind $p to $v;", "{ let a := f(); use(a); }"),
            ("bind $p to $v", "{ let a := f(); use(a); }"),
            ("try $p from $v;", "{ let a := switch f() { case (a): { a }; case _: { return; }; }; use(a); }"),
        ];
        for (quote, expected) in cases {
            let main = used_once("keep _ of _", "$p: meta.Pattern, $v: meta.Code", quote, "keep (a) of f(); use(a);");
            project_expands(&format!("{forms}{main}"), &[], expected);
        }
        // Where the use is a value, the quote's `;` leaves it none.
        let main = used_once("keep _", "$v: meta.Code", "(if $v { 1 } else { 2 });", "use((keep a));");
        project_expands(&main, &[], "{ use( ({ (switch a { case true: { 1 }; case false: { 2 }; }); }), ); }");
    }

    #[test]
    fn a_semicolon_still_discards_what_a_form_became() {
        let discarded = "let x := switch c { case true: { switch a { case true: { b }; case false: { false }; }; }; case false: \
                         { d }; };";
        assert_eq!(core("let x := if c { a and b; } else { d };"), discarded);
        assert_eq!(core("let x := if c { a and b } else { d };"), discarded.replacen("}; }; };", "}; } };", 1));
        assert_eq!(
            core("let y := block:b { a or b; };"),
            "let y := block:b { switch a { case true: { true }; case false: { b }; }; };"
        );
        // The quote's own `;`, whatever the operand's block ends in.
        let main = used_once("quiet {_}", "$b: meta.Code", "$b;", "use((quiet { 3 }));");
        project_expands(&main, &[], "{ use(({ { 3 }; })); }");
    }

    #[test]
    fn an_operand_runs_before_the_names_a_quote_reads() {
        let parameters = "$p: meta.Pattern, value: u32";
        let body = "let mut x := 1; pair (x) with_ (block:b { x = 2; 3 });";
        let main = used_once("pair _ with_ _", parameters, "use($p, $value)", body);
        let expected = "{ let mut x := 1; { let value: u32 = (block:b { x = 2; 3 }); use(x, value) }; }";
        project_expands(&main, &[], expected);
        // In a pattern it reads none.
        let main = used_once("keep _ of _", parameters, "let $p := $value;", "keep (x) of f();");
        project_expands(&main, &[], "{ let x := f(); }");
    }

    #[test]
    fn the_else_of_a_let_keeps_its_place() {
        let marked = |main: &str| -> Vec<(String, String)> {
            let (database, file) = project(main, &[]);
            let declaration = *database.file_summary(file).declarations.last().expect("main");
            let written = database.declaration_syntax(declaration).expect("main has a copy");
            let expanded = database.expanded(declaration).expect("main expands");
            let text = |source: &[u8], at: Range<u32>| {
                String::from_utf8_lossy(&source[at.start as usize..at.end as usize]).into_owned()
            };
            let place = |known: &LeavingBlock| {
                let [start, end] = expanded.leaving_block(known.block).expect("a block of its own").word;
                let block = text(&expanded.syntax.source, expanded.syntax.tree.byte_range(known.block));
                (block, text(&written.source, start..end))
            };
            expanded.leaving_blocks.iter().map(place).collect()
        };
        let own = |block: &str, word: &str| (block.to_owned(), word.to_owned());
        assert_eq!(marked("const main := fn() { let .some(v) := o() else { 0 }; use(v); };\n"), [own("{ 0 }", "else")]);
        assert_eq!(marked("const main := fn() { let .none := o() else { log(); }; };\n"), [own("{ log(); }", "else")]);
        // Inside an operand of a form that takes two passes, and one inside another.
        let twice = "const (often {_}) := fn($b: meta.Code) -> meta.Code { return quote { if a { $b } }; };\n";
        let body = "often { let .some(v) := o() else { let .none := p() else { 1 }; 2 }; }";
        let found = marked(&format!("{twice}const main := fn() {{ {body} }};\n"));
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0], own("{ 1 }", "else"));
        assert!(found[1].0.starts_with("{ switch p()") && found[1].0.ends_with("2 }"), "{found:?}");
        // A template's own is at its use.
        let main = used_once(
            "try _ from _",
            "$p: meta.Pattern, value: $T",
            "let $p := $value else { 0 };",
            "try (x) from o();",
        );
        assert_eq!(marked(&main), [own("{ 0 }", "try")]);
    }

    #[test]
    fn an_edit_of_a_later_pass_is_in_the_users_text() {
        let quote = "if $c and let .some(x) := o() { $b }";
        let main = used_once("w _ {_}", "$c: meta.Code, $b: meta.Code", quote, "w a and b or c { a(); }");
        let (_, diagnostics) = project_core(&main, &[]);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        let mut written = "const main := fn() { w a and b or c { a(); } };".to_owned();
        assert_eq!(diagnostics[0].edits.len(), 2);
        for edit in diagnostics[0].edits.iter().rev() {
            written.insert_str(edit.span.start as usize, &edit.text);
        }
        assert_eq!(written, "const main := fn() { w a and (b or c) { a(); } };");
    }

    #[test]
    fn a_long_chain_of_templates_ends_at_the_bound_of_its_passes() {
        let chain = |count: u32, body: &str| {
            let mut main = "const (s0 {_}) := fn($b: meta.Code) -> meta.Code { return quote { $b }; };\n".to_owned();
            for step in 1..count {
                let before = step - 1;
                main.push_str(&format!(
                    "const (s{step} {{_}}) := fn($b: meta.Code) -> meta.Code {{ return quote {{ s{before} {{ $b }} }}; }};\n"
                ));
            }
            format!("{main}const main := fn() {{ s{} {{ {body} }} }};\n", count - 1)
        };
        // As deep as the program is long, off the stack.
        assert_eq!(project_core(&chain(3_000, "a();"), &[]), ("{ { a(); } }".to_owned(), Vec::new()));
        let (_, diagnostics) = project_core(&chain(400, &"a(); ".repeat(2_000)), &[]);
        assert_eq!(diagnostics.iter().map(|it| it.code).collect::<Vec<_>>(), [Code::NestingTooDeep]);
    }

    #[test]
    fn the_layout_names_the_loop_each_jump_leaves() {
        let layout = expanded("loop:outer limit none { while (if a { break; } else { b }) { c(); } }");
        let layout = layout.body_layout().expect("main has a body");
        let lines: Vec<&str> = layout.text.lines().collect();
        let word = |at: Position| lines[at.line as usize - 1][at.column as usize - 1..].split([' ', ';']).next();
        let found: Vec<_> = layout.jumps.iter().map(|jump| (word(jump.at), jump.target.and_then(word))).collect();
        assert_eq!(found, [(Some("break"), Some("loop:outer")), (Some("break"), Some("loop"))], "{}", layout.text);
        let layout = expanded("let .some(v) := o() else { 0 };").body_layout().expect("main has a body");
        let at = layout.leaving_blocks[0];
        assert!(
            layout.text.lines().nth(at.line as usize - 1).expect("a line")[at.column as usize - 1..].starts_with('{')
        );
    }

    #[test]
    fn a_cycle_of_templates_is_one_error() {
        let step = |name: &str, next: &str| {
            format!(
                "const ({name} {{_}}) := fn($body: meta.Code) -> meta.Code {{ return quote {{ {next} {{ $body }} }}; }};\n"
            )
        };
        let main = "const main := fn() { ping {} };\n";
        let (_, diagnostics) = project_core(&[&step("ping", "pong"), &step("pong", "ping"), main].concat(), &[]);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].code, Code::NeedsItself);
        assert!(diagnostics[0].message.contains("`(ping {_})`") && diagnostics[0].message.contains("`(pong {_})`"));
        let (_, diagnostics) = project_core(&[&step("ping", "ping"), main].concat(), &[]);
        let message = "`(ping {_})` needs itself to expand: it uses `(ping {_})`";
        assert_eq!(diagnostics.iter().map(|it| it.message.as_str()).collect::<Vec<_>>(), [message]);
        // One that only leads to a cycle is on none.
        let forms = [step("ping", "pong"), step("pong", "pang"), step("pang", "pong"), main.to_owned()].concat();
        let (_, diagnostics) = project_core(&forms, &[]);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert!(!diagnostics[0].message.contains("ping"), "{}", diagnostics[0].message);
    }

    #[test]
    fn a_wrong_template_is_one_error_however_often_it_is_used() {
        let cases = [
            ("$other", "`$other` names no operand"),
            ("missing $body", "no form `(missing _)` is declared"),
            ("if a { $body } else if b { } else $c", "`$c` names no operand"),
        ];
        for (quoted, message) in cases {
            let main = format!(
                "const (odd {{_}}) := fn($body: meta.Code) -> meta.Code {{ return quote {{ {quoted}; }}; }};\nconst main := \
                 fn() {{ odd {{ a(); }}\nodd {{ b(); }} }};\n"
            );
            let (_, diagnostics) = project_core(&main, &[]);
            let messages: Vec<&str> = diagnostics.iter().map(|it| it.message.as_str()).collect();
            assert_eq!(messages, [message], "{quoted}");
        }
    }

    #[test]
    fn an_else_takes_what_a_template_hands_on() {
        let forms = "const (either _ {_} or_else _) := fn(condition: b8, $then: meta.Code, $rest: meta.Code) -> \
                     meta.Code { return quote { if $condition { $then } else $rest }; };\n";
        let main = format!("{forms}const main := fn() {{ either a {{ b(); }} or_else {{ c(); }} }};\n");
        project_expands(
            &main,
            &[],
            "{ { let condition: b8 = a; switch condition { case true: { b(); }; case false: { c(); }; } } }",
        );
        let main = format!("{forms}const main := fn() {{ either a {{ b(); }} or_else c; }};\n");
        let (_, diagnostics) = project_core(&main, &[]);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].message, "an `else` takes a block or another `if`");
        let span = diagnostics[0].primary().expect("a place").span;
        let start = "const main := fn() { either a { b(); } or_else ".len() as u32;
        assert_eq!([span.start, span.end], [start, start + 1], "the user's operand");
    }

    /// `main` beside one operator `skeleton` of these parameters and this quote.
    fn used_once(skeleton: &str, parameters: &str, quote: &str, body: &str) -> String {
        format!(
            "const ({skeleton}) := fn({parameters}) -> meta.Code {{ return quote {{ {quote} }}; }};\nconst main := fn() \
             {{ {body} }};\n"
        )
    }

    const MACROS: &str = "const twice := fn($part: meta.Code) -> meta.Code { return quote { $part; $part; }; };
        const sum := fn($left: meta.Code, $right: meta.Code) -> meta.Code { return quote { $left + $right }; };
        const doubled := fn(value: u32) -> meta.Code { return quote { $value + $value }; };
        const squared := fn(value: meta.Expression) -> meta.Code { return quote { $value * $value }; };
        const bind := fn($name: meta.Pattern, $value: meta.Code) -> meta.Code { return quote { let $name := $value; }; };
        const four := fn($part: meta.Code) -> meta.Code { return quote { twice($part); twice(sum(1, 2)); }; };\n";

    #[test]
    fn a_call_of_a_macro_of_one_quote_expands_where_it_stands() {
        let cases = [
            ("twice(go());", "{ { go(); go(); }; }"),
            ("(twice)(go());", "{ { go(); go(); }; }"),
            // What stands for a call or an argument binds as the one it was.
            ("let x := sum(1, 2 * y) * 3;", "{ let x := (1 + (2 * y)) * 3; }"),
            ("let x := sum(sum(1, 2), 3);", "{ let x := (1 + 2) + 3; }"),
            ("use(sum(a, b));", "{ use(a + b); }"),
            // A plain parameter's argument runs once, a tree's as often as it is placed.
            ("let x := doubled(next());", "{ let x := { let value: u32 = next(); value + value }; }"),
            ("let x := squared(next());", "{ let x := next() * next(); }"),
            // What a quote declares ends with it, and only its caller binds what it returns.
            ("bind(count, 3);", "{ { let count := 3; }; }"),
            // A quote's own calls expand in turn.
            ("four(go());", "{ { { go(); go(); }; { 1 + 2; 1 + 2; }; }; }"),
        ];
        for (body, expected) in cases {
            project_expands(&format!("{MACROS}const main := fn() {{ {body} }};\n"), &[], expected);
        }
    }

    #[test]
    fn a_macro_is_called_through_every_path_to_it() {
        let library = "scope library;\n\nconst meta := scope \"std/meta\";\nconst unit: u32 = 1;\npub const next_of := \
                       fn($value: meta.Code) -> meta.Code { return quote { $value + unit }; };\n";
        let outer = "scope outer;\n\npub const library := scope \"library\";\npub const after := library.next_of;\n";
        let others = [("/project/library.nl", library), ("/project/outer.nl", outer)];
        let cases = [
            ("const library := scope \"library\";", "library.next_of"),
            ("const .{ next_of } := scope \"library\";", "next_of"),
            ("const .{ next_of as following } := scope \"library\";", "following"),
            ("const outer := scope \"outer\";", "outer.after"),
            ("const outer := scope \"outer\";", "outer.library.next_of"),
            ("const outer := scope \"outer\";", "(outer.library.next_of)"),
        ];
        for (import, callee) in cases {
            let main = format!("{import}\nconst main := fn() {{ let x := {callee}(a); }};\n");
            project_expands(&main, &others, "{ let x := a + unit; }");
            // The callee is a use of the macro, which the core tree no longer names.
            let (database, file) = project(&main, &others);
            let declaration = *database.file_summary(file).declarations.last().expect("main");
            let names = database.declaration_names(declaration);
            let is_macro = |target: &Target| matches!(target, Target::Declaration(named) if queries::declaration_name(&database, *named) == "next_of");
            assert!(names.names.iter().any(|name| is_macro(&name.target)), "{callee}: {:?}", names.names);
        }
    }

    #[test]
    fn a_wrong_call_of_a_macro_is_one_error() {
        let ping = "const ping := fn($part: meta.Code) -> meta.Code { return quote { ping($part); }; };\n";
        let cases = [
            ("", "twice();", Code::ArgumentsInvalid, "this macro takes 1 arguments, given 0"),
            ("", "sum(1, 2, 3);", Code::ArgumentsInvalid, "this macro takes 2 arguments, given 3"),
            (ping, "ping(a); ping(b);", Code::NeedsItself, "`ping` needs itself to expand: it uses `ping`"),
        ];
        for (declared, body, code, message) in cases {
            let main = format!("{MACROS}{declared}const main := fn() {{ {body} }};\n");
            let (_, diagnostics) = project_core(&main, &[]);
            let found: Vec<(Code, &str)> = diagnostics.iter().map(|it| (it.code, it.message.as_str())).collect();
            assert_eq!(found, [(code, message)], "{body}");
        }
        let checked = |main: &str| {
            let (database, file) = project(main, &[]);
            let (diagnostics, unsupported) = database.file_check(file);
            (diagnostics.into_iter().map(|it| it.message).collect::<Vec<_>>(), unsupported)
        };
        let second = "const twice := fn(count: u64) {};\nconst main := fn() {};\n";
        let message = "a macro is never overloaded, since what it returns is known only once it expands";
        assert_eq!(checked(&format!("{MACROS}{second}")), (vec![message.to_owned()], None));
        // What is no function is declared twice, and a forward declaration misses its body: each one error.
        let codes = |declared: &str| {
            let main = format!("{MACROS}{declared}const main := fn() {{}};\n");
            project_checks(&main).into_iter().map(|it| it.code).collect::<Vec<_>>()
        };
        assert_eq!(codes("const twice: u32 = 3;\n"), [Code::NameTaken]);
        assert_eq!(codes("const twice: fn(part: u32) -> u32;\n"), [Code::BodyMissing]);
        let injected = "const main := fn() -> u32 { bind(count, 3); return count; };\n";
        assert_eq!(checked(&format!("{MACROS}{injected}")), (vec!["no value named `count`".to_owned()], None));
        let value = format!("{MACROS}const main := fn() {{ let held := twice; }};\n");
        assert_eq!(checked(&value), (vec!["`twice` is a macro, used as a value".to_owned()], None));
        // One that runs code waits with its whole file, one of a body with the value its call would be.
        let runs = "const later := fn() -> meta.Code { let code := quote { 1 }; return code; };
            const main := fn() { later(); };\n";
        assert_eq!(checked(runs), (Vec::new(), Some(NotSupported("P5"))));
        let held = "const main := fn() { const held := fn() -> meta.Code { return quote { 1 }; }; held(); };\n";
        assert_eq!(checked(held), (Vec::new(), None));
        let (database, file) = project(held, &[]);
        let main = database.file_summary(file).declarations[1];
        assert_eq!(database.body_check(main).waits_for, Some("P5"));
    }

    #[test]
    fn calls_of_macros_expand_64_levels_deep() {
        let chain = |count: usize| {
            let mut main = "const m1 := fn() -> meta.Code { return quote { 1 }; };\n".to_owned();
            for step in 2..=count {
                let inner = step - 1;
                main.push_str(&format!("const m{step} := fn() -> meta.Code {{ return quote {{ m{inner}() }}; }};\n"));
            }
            format!("{main}const main := fn() {{ let x := m{count}(); }};\n")
        };
        project_expands(&chain(CALL_DEPTH_MAX), &[], "{ let x := 1; }");
        let past = CALL_DEPTH_MAX + 1;
        let main = chain(past);
        let (_, diagnostics) = project_core(&main, &[]);
        let [diagnostic] = diagnostics.as_slice() else { panic!("{diagnostics:?}") };
        assert_eq!(diagnostic.code, Code::NestingTooDeep);
        let span = diagnostic.primary().expect("a place").span;
        let written = "const main := fn() { let x := ".len() as u32;
        assert_eq!([span.start, span.end], [written, written + format!("m{past}").len() as u32]);
        let named = |level: usize| {
            if level == past {
                format!("level {level} would be `m1`")
            } else {
                format!("level {level} is `m{}`", past + 1 - level)
            }
        };
        let notes: Vec<&str> = diagnostic.notes.iter().map(|note| note.text.as_str()).collect();
        assert_eq!(notes, (1..=past).map(named).collect::<Vec<_>>());
        // One that calls what it is handed needs nothing by name, so the bound alone ends it, at the call written.
        let omega = "const omega := fn($f: meta.Code) -> meta.Code { return quote { $f($f) }; };\n";
        let pair = "const pair := fn($f: meta.Code) -> meta.Code { return quote { $f($f); omega(omega); }; };\n";
        for body in ["omega(omega);", "pair(omega);"] {
            let main = format!("{omega}{pair}const main := fn() {{ {body} }};\n");
            let (_, diagnostics) = project_core(&main, &[]);
            let found: Vec<_> =
                diagnostics.iter().map(|it| (it.code, it.primary().map(|label| label.span.start))).collect();
            assert_eq!(found, [(Code::NestingTooDeep, Some("const main := fn() { ".len() as u32))], "{body}");
            let checked: Vec<Code> = project_checks(&main).iter().map(|it| it.code).collect();
            assert_eq!(checked, [Code::NestingTooDeep], "{body}");
        }
    }

    #[test]
    fn an_eager_operand_runs_before_what_may_leave() {
        // In place where nothing runs before it.
        let in_place = ["$value", "return $value;", "f($value, 1)", "a + $value", "switch $value { case _: {}; }"];
        // Behind a call, a jump or what may stop the run, once and first.
        let before = [
            "",
            "g(); $value",
            "return; $value",
            "g() + $value",
            "a / b + $value",
            "a.b + $value",
            "a and $value",
            "Price.(a) + $value",
            "switch a { case true: { return; }; case _: {}; } $value",
            "loop limit none { $value; }",
        ];
        for (quotes, is_named) in [(&in_place[..], false), (&before[..], true)] {
            for quote in quotes {
                let main = used_once("late _", "value: u32", quote, "late n();");
                let (text, diagnostics) = project_core(&main, &[]);
                assert_eq!(diagnostics, [], "{quote}");
                assert_eq!(text.matches("n()").count(), 1, "{quote}: {text}");
                assert_eq!(text.contains("let value: u32 = n();"), is_named, "{quote}: {text}");
            }
        }
        // A block in place of the quote's own keeps the temporaries.
        let main = used_once("drop _ {_}", "value: u32, $body: meta.Code", "$body", "drop n() { go(); }");
        project_expands(&main, &[], "{ { let value: u32 = n(); { go(); } } }");
    }

    #[test]
    fn a_handed_on_condition_joins_the_entries_it_meets() {
        let parameters = "$binding: meta.Pattern, value: $T, $guard: meta.Code, $body: meta.Code";
        let quote = "if let $binding := $value and $guard { $body }";
        let body = "when let .some(x) := o() and not x and let .some(y) := x and y < 4 { go(); }";
        let main = used_once("when let _ := _ and _ {_}", parameters, quote, body);
        let (text, diagnostics) = project_core(&main, &[]);
        assert_eq!(diagnostics, []);
        let guard =
            "case .some(x) if switch x { case true: { false }; case false: { true }; } and let .some(y) := x and y < 4";
        assert!(text.contains(guard), "{text}");
        // An operand that is no condition of its quote takes no `let`, and its `and`s are the operator.
        let parameters = "$binding: meta.Pattern, value: $T, $guard: meta.Code, $body: meta.Code";
        let quote = "switch $value { case $binding: { use($guard); $body }; case _: {}; }";
        let form = "when let _ := _ and _ {_}";
        let main = used_once(form, parameters, quote, "when let .some(x) := o() and a and b { go(); }");
        let (text, diagnostics) = project_core(&main, &[]);
        assert_eq!(diagnostics, []);
        assert!(text.contains("use( switch a { case true: { b }; case false: { false }; }, );"), "{text}");
        let main = used_once(form, parameters, quote, "when let .some(x) := o() and let .some(y) := x { go(); }");
        let (_, diagnostics) = project_core(&main, &[]);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].message, format!("`({form})` takes no `let pattern := value` here"));
    }

    #[test]
    fn an_else_refuses_what_another_form_became() {
        let forms = "const (either _ {_} or_else _) := fn(condition: b8, $then: meta.Code, $rest: meta.Code) -> \
                     meta.Code { return quote { if $condition { $then } else $rest }; };\n\
                     const (often _) := fn($code: meta.Code) -> meta.Code { return quote { if a { $code } }; };\n";
        let cases = [
            ("if c { d(); }", true),
            ("if c { d(); } else if e { f(); }", true),
            ("if let .some(x) := o() and x { d(); }", true),
            ("{ if c { d(); } }", true),
            ("c and d", false),
            ("not c", false),
            ("while c { d(); }", false),
            ("for x in c { d(); }", false),
            ("(often c)", false),
        ];
        for (rest, is_taken) in cases {
            let main = format!("{forms}const main := fn() {{ either a {{ b(); }} or_else {rest} }};\n");
            let (_, diagnostics) = project_core(&main, &[]);
            let messages: Vec<&str> = diagnostics.iter().map(|it| it.message.as_str()).collect();
            let expected: &[&str] = if is_taken { &[] } else { &["an `else` takes a block or another `if`"] };
            assert_eq!(messages, expected, "{rest}");
        }
    }

    #[test]
    fn a_jump_in_a_bound_leaves_the_loop_around() {
        let bounded = "loop limit iterations (if a { break; } else { 2 }) { b(); }";
        let (database, declaration) = program(&format!("loop:outer limit none {{ {bounded} }}"));
        assert_eq!(database.expanded(declaration).expect("main expands").diagnostics, []);
        let found = codes(bounded);
        assert_eq!(found.len(), 1, "the `break` leaves no loop: {found:?}");
    }

    #[test]
    fn a_pattern_stands_for_its_names_outside_a_pattern() {
        let expands = |quote: &str, pattern: &str, expected: &str| {
            let quote = format!("switch $value {{ case $binding: {{ {quote} }}; case _: {{}}; }}");
            let parameters = "$binding: meta.Pattern, value: $T";
            let main = used_once("take _ from _", parameters, &quote, &format!("take {pattern} from v();"));
            let (text, diagnostics) = project_core(&main, &[]);
            assert_eq!(diagnostics, [], "{quote}");
            assert!(text.contains(&format!("case {pattern}: {{{expected}}};")), "{quote}: {text}");
        };
        expands("log(); $binding", ".none", " log(); {} ");
        expands("log(); $binding", ".some(x)", " log(); x ");
        expands("log(); $binding", "(x, y)", " log(); (x, y) ");
        expands("use($binding);", ".some(x)", " use(x); ");
        expands("use($binding);", "(x, y)", " use((x, y)); ");
        expands("use($binding);", ".none", " use({}); ");
        expands(
            "let $binding := again() else { return; };",
            ".some(x)",
            " let x := switch again() { case .some(x): { x }; case _: { return; }; }; ",
        );
    }

    #[test]
    fn a_name_of_a_bound_type_waits_for_generic_functions() {
        let cases = [
            used_once("pair _ beside _", "a: $T, b: T", "f($b, $a)", "pair x beside y;"),
            used_once("wide _", "a: $T", "size_of(T, $a)", "wide x;"),
        ];
        for main in cases {
            let run = AssertUnwindSafe(|| project_core(&main, &[]));
            let payload = std::panic::catch_unwind(run).expect_err("it waits for P5");
            assert_eq!(payload.downcast_ref(), Some(&NotSupported("P5")), "{main}");
        }
        // A type of its own name, and a field's, is none.
        let main = used_once("pair _ beside _", "a: $T, b: u32", "f($b, $a.T)", "pair x beside y;");
        assert_eq!(project_core(&main, &[]).1, []);
    }

    #[test]
    fn a_cycle_names_the_use_of_each_step_in_its_file() {
        let step = |name: &str, next: &str| {
            format!(
                "pub const ({name} {{_}}) := fn($body: meta.Code) -> meta.Code {{ return quote {{ {next} {{ $body }} }}; }};\n"
            )
        };
        let main = format!("const library := scope \"library\";\n{}", step("ping", "pong"));
        let library = "scope library;\n\nconst meta := scope \"std/meta\";\nconst main := scope \"main\";\n";
        let library = format!("{library}{}", step("pong", "ping"));
        let (database, _) = project(&main, &[("/project/library.nl", &library)]);
        let mut found = Vec::new();
        for &file in database.files() {
            for diagnostic in database.file_check_diagnostics(file) {
                assert_eq!(diagnostic.code, Code::NeedsItself);
                found.extend(diagnostic.labels.iter().map(|label| {
                    let named = database.diagnostic_file(file, label.span.file);
                    let text = &database.text(named).bytes()[label.span.start as usize..label.span.end as usize];
                    let name = database.path(named).file_name().expect("a file").to_string_lossy().into_owned();
                    (name, String::from_utf8_lossy(text).into_owned(), label.text.clone())
                }));
            }
        }
        let expected = [
            ("library.nl", "ping", "`(pong {_})` needs `(ping {_})` here"),
            ("main.nl", "pong", "`(ping {_})` needs `(pong {_})` here"),
        ];
        assert_eq!(found, expected.map(|(file, text, label)| (file.to_owned(), text.to_owned(), label.to_owned())));
    }

    #[test]
    fn templates_that_double_an_operand_stop_at_a_bound() {
        let mut main =
            "const (d0 {_}) := fn($body: meta.Code) -> meta.Code { return quote { $body; $body; }; };\n".to_owned();
        for step in 1..40 {
            let before = step - 1;
            main.push_str(&format!(
                "const (d{step} {{_}}) := fn($body: meta.Code) -> meta.Code {{ return quote {{ d{before} {{ $body }}\n\
                 d{before} {{ $body }} }}; }};\n"
            ));
        }
        main.push_str("const main := fn() { d39 { a(); } };\n");
        let (database, file) = project(&main, &[]);
        let declaration = *database.file_summary(file).declarations.last().expect("main");
        let expanded = database.expanded(declaration).expect("main expands");
        let codes: Vec<Code> = expanded.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
        assert_eq!(codes, [Code::NestingTooDeep]);
    }

    #[test]
    fn an_expansion_past_its_bound_is_the_bodys_one_error() {
        // Neither reaches the depth of 64 before the tokens run out: each step doubles what it is handed.
        let bomb = "const bomb := fn($f: meta.Code) -> meta.Code { return quote { $f($f); $f($f); }; };\n";
        let grow =
            "const grow := fn($f: meta.Code, $x: meta.Code) -> meta.Code { return quote { $f($f, $x + $x) }; };\n";
        let mut chain =
            "const (o0 _) := fn($part: meta.Code) -> meta.Code { return quote { $part; $part; }; };\n".to_owned();
        for step in 1..22 {
            let before = step - 1;
            chain.push_str(&format!(
                "const (o{step} _) := fn($part: meta.Code) -> meta.Code {{ return quote {{ o{before} $part; o{before} $part; }}; }};\n"
            ));
        }
        let long = vec!["a"; CORE_NESTING_MAX as usize * 2].join(" and ");
        let cases = [
            (bomb, "fn() { bomb(bomb); }".to_owned()),
            (bomb, "fn() -> u32 { bomb(bomb); }".to_owned()),
            (grow, "fn() { grow(grow, 1); }".to_owned()),
            (grow, "fn() { let x: u32 = grow(grow, 1); }".to_owned()),
            (&chain, "fn() { o21 1; }".to_owned()),
            ("", format!("fn(a: b8) -> b8 {{ {long} }}")),
        ];
        for (declared, body) in cases {
            let (database, file) = project(&format!("{declared}const main := {body};\n"), &[]);
            let (diagnostics, unsupported) = database.file_check(file);
            let codes: Vec<Code> = diagnostics.iter().map(|it| it.code).collect();
            assert_eq!((codes, unsupported), (vec![Code::NestingTooDeep], None), "{:.60}", body);
        }
    }
}
