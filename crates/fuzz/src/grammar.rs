//! The tree-sitter grammar as the parser's differential oracle, R-007, COMPILER_SPEC, Fuzzing: its tree and the hand
//! parser's each become a flat outline, the node classes both sides know with their byte ranges in source order, and
//! the two must be equal. The grammar keeps chains flat and knows of spacing only whether an operator touches what
//! stands before it, so R-257's fixity and R-238's first line are read here from its tree and the source, by code that
//! shares nothing with the parser. The hand parser's tree has no node for the `mut` of a `let`, a `pub` or an enum's
//! `open`, nor has the grammar's, and none is compared.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::OnceLock;

use frontend::diagnostic::{Code, Diagnostic, FileId};
use frontend::syntax::{Fixity, NodeIndex, NodeKind, SyntaxTree, TokenIndex, TokenKind, lex, name_joined, parse};

/// The named nodes of a tree-sitter tree in source order, a parent before its children, as parallel arrays: the kind's
/// id in the language, the depth below the root and the byte range. A form's word after a block starts at its first
/// non-blank byte and a mark's name after its `@`, where the grammar's token takes both, PROJECT_SPEC, Decisions.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct GrammarTree {
    pub kinds: Vec<u16>,
    pub depths: Vec<u32>,
    pub starts: Vec<u32>,
    pub ends: Vec<u32>,
    /// Where each `mut` but a `let`'s starts, `*mut u8`, which is no node of the grammar's.
    pub mutables: Vec<u32>,
    /// The first error or missing node's bytes, `None` for a tree without one.
    pub error: Option<Range<u32>>,
}

/// What a node is where both sides know it, the vocabulary the two trees are compared in.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Class {
    ScopeLine,
    Constant,
    Let,
    Field,
    Mark,
    Tag,
    Requires,
    Limit,
    Named,
    Aggregate,
    Distinct,
    ScopeLiteral,
    ScopeImport,
    ScopeType,
    Function,
    Parameters,
    Parameter,
    Captures,
    Block,
    CaptureBlock,
    LabeledBlock,
    MarkedBlock,
    Loop,
    Switch,
    Case,
    LetCondition,
    Quote,
    Asm,
    AsmOperands,
    AsmOperand,
    ExpressionStatement,
    Assignment,
    Return,
    Break,
    Continue,
    Defer,
    Form,
    Word,
    Chain,
    /// A symbol operator before its fixity is read; an outline holds one of the four below.
    Operator,
    PrefixOperator,
    PostfixOperator,
    InfixOperator,
    NullaryOperator,
    WordOperator,
    Postfix,
    Call,
    Arguments,
    Index,
    Member,
    ImplicitMember,
    Attached,
    TypedLiteral,
    StructLiteral,
    Rename,
    WholePattern,
    Parenthesized,
    Tuple,
    CompileTime,
    Identifier,
    Number,
    String,
    PrefixedLiteral,
    Character,
    Boolean,
}

/// How a grammar node enters the outline.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rule {
    /// As this class, its children after it.
    Class(Class),
    /// As this class, its children the literal's own text, which the hand parser keeps in one token.
    Whole(Class),
    /// Left out, its children kept: the hand parser has no node there.
    Open,
}

/// Every named node kind of the grammar. A kind missing here fails the first parse, so a new rule of `grammar.js`
/// is placed before the differential runs again.
const RULES: &[(&str, Rule)] = &[
    ("source_file", Rule::Open),
    ("comment", Rule::Open),
    ("doc_comment", Rule::Open),
    ("file_comment", Rule::Open),
    ("scope_line", Rule::Class(Class::ScopeLine)),
    ("const_declaration", Rule::Class(Class::Constant)),
    ("let_declaration", Rule::Class(Class::Let)),
    ("mark", Rule::Class(Class::Mark)),
    ("tag", Rule::Class(Class::Tag)),
    ("requires_clause", Rule::Class(Class::Requires)),
    ("limit_clause", Rule::Class(Class::Limit)),
    ("limit_entry", Rule::Open),
    ("type_requirement", Rule::Class(Class::Named)),
    ("struct_type", Rule::Class(Class::Aggregate)),
    ("union_type", Rule::Class(Class::Aggregate)),
    ("enum_type", Rule::Class(Class::Aggregate)),
    ("field_declaration", Rule::Class(Class::Field)),
    ("variant_declaration", Rule::Class(Class::Field)),
    ("enumerator", Rule::Class(Class::Field)),
    ("distinct_type", Rule::Class(Class::Distinct)),
    ("scope_literal", Rule::Class(Class::ScopeLiteral)),
    ("import_expression", Rule::Class(Class::ScopeImport)),
    ("scope_type", Rule::Class(Class::ScopeType)),
    ("function_literal", Rule::Class(Class::Function)),
    ("parameters", Rule::Class(Class::Parameters)),
    ("parameter", Rule::Class(Class::Parameter)),
    ("captures", Rule::Class(Class::Captures)),
    ("capture", Rule::Open),
    ("block", Rule::Class(Class::Block)),
    ("expression_statement", Rule::Class(Class::ExpressionStatement)),
    ("assignment", Rule::Class(Class::Assignment)),
    ("return_statement", Rule::Class(Class::Return)),
    ("break_statement", Rule::Class(Class::Break)),
    ("continue_statement", Rule::Class(Class::Continue)),
    ("defer_statement", Rule::Class(Class::Defer)),
    ("marked_block", Rule::Class(Class::MarkedBlock)),
    ("switch_expression", Rule::Class(Class::Switch)),
    ("case_arm", Rule::Class(Class::Case)),
    ("loop_expression", Rule::Class(Class::Loop)),
    ("labeled_block", Rule::Class(Class::LabeledBlock)),
    ("label", Rule::Open),
    ("capture_block", Rule::Class(Class::CaptureBlock)),
    ("asm_expression", Rule::Class(Class::Asm)),
    ("asm_operands", Rule::Class(Class::AsmOperands)),
    ("asm_operand", Rule::Class(Class::AsmOperand)),
    ("quote_expression", Rule::Class(Class::Quote)),
    ("form", Rule::Class(Class::Form)),
    ("word", Rule::Whole(Class::Word)),
    ("let_condition", Rule::Class(Class::LetCondition)),
    ("operator_chain", Rule::Class(Class::Chain)),
    ("operator", Rule::Class(Class::Operator)),
    ("word_operator", Rule::Class(Class::WordOperator)),
    ("postfix_expression", Rule::Class(Class::Postfix)),
    ("call_expression", Rule::Class(Class::Call)),
    ("arguments", Rule::Class(Class::Arguments)),
    ("index_expression", Rule::Class(Class::Index)),
    ("member_expression", Rule::Class(Class::Member)),
    ("implicit_member", Rule::Class(Class::ImplicitMember)),
    ("attached_operator", Rule::Class(Class::Attached)),
    ("typed_literal", Rule::Class(Class::TypedLiteral)),
    ("struct_literal", Rule::Class(Class::StructLiteral)),
    ("field_initializer", Rule::Class(Class::Assignment)),
    ("field_rename", Rule::Class(Class::Rename)),
    ("whole_pattern", Rule::Class(Class::WholePattern)),
    ("parenthesized_expression", Rule::Class(Class::Parenthesized)),
    ("let_else_pattern", Rule::Open),
    ("tuple_expression", Rule::Class(Class::Tuple)),
    ("tuple_field", Rule::Class(Class::Named)),
    ("dollar_identifier", Rule::Class(Class::CompileTime)),
    ("identifier", Rule::Class(Class::Identifier)),
    ("number", Rule::Class(Class::Number)),
    ("string", Rule::Whole(Class::String)),
    ("escape_sequence", Rule::Open),
    ("prefixed_literal", Rule::Whole(Class::PrefixedLiteral)),
    ("literal_text", Rule::Open),
    ("hole", Rule::Open),
    ("character", Rule::Class(Class::Character)),
    ("boolean", Rule::Class(Class::Boolean)),
];

/// The nodes of a tree both sides know, in source order, a parent before its children, as parallel arrays.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Outline {
    pub classes: Vec<Class>,
    pub starts: Vec<u32>,
    pub ends: Vec<u32>,
    /// Where each `mut` but a `let`'s starts.
    pub mutables: Vec<u32>,
}

const _: () = assert!(size_of::<Class>() == 1);

impl Outline {
    fn push(&mut self, class: Class, range: Range<u32>) {
        self.classes.push(class);
        self.starts.push(range.start);
        self.ends.push(range.end);
    }

    fn truncate(&mut self, count: usize) {
        self.classes.truncate(count);
        self.starts.truncate(count);
        self.ends.truncate(count);
    }

    /// Moves the ranges to where they stand once a line break is put in at each of `breaks`, which are sorted.
    fn breaks_insert(&mut self, breaks: &[usize]) {
        let count_to = |position: u32| breaks.partition_point(|&at| at <= position as usize) as u32;
        let count_before = |position: u32| breaks.partition_point(|&at| at < position as usize) as u32;
        for start in self.starts.iter_mut().chain(&mut self.mutables) {
            *start += count_to(*start);
        }
        for end in &mut self.ends {
            *end += count_before(*end);
        }
    }

    fn entry(&self, index: usize) -> Option<(Class, u32, u32)> {
        Some((*self.classes.get(index)?, *self.starts.get(index)?, *self.ends.get(index)?))
    }

    /// The first entry the two outlines do not share, each side's as text, `None` when they are equal.
    fn difference(&self, other: &Self) -> Option<(String, String)> {
        let count = self.classes.len().max(other.classes.len());
        let Some(index) = (0..count).find(|&index| self.entry(index) != other.entry(index)) else {
            let shown = |mutables: &[u32]| format!("`mut` at {mutables:?}");
            return (self.mutables != other.mutables).then(|| (shown(&self.mutables), shown(&other.mutables)));
        };
        let shown = |entry: Option<(Class, u32, u32)>| {
            entry.map_or("nothing".to_owned(), |(class, start, end)| format!("{class:?} {start}..{end}"))
        };
        Some((shown(self.entry(index)), shown(other.entry(index))))
    }
}

// ------------------------------------------------------------------------------------------------------- the grammar

fn language() -> &'static tree_sitter::Language {
    static LANGUAGE: OnceLock<tree_sitter::Language> = OnceLock::new();
    LANGUAGE.get_or_init(nya_native::tree_sitter_language)
}

/// Each kind id's rule, `None` for a kind that is not named or never in a tree.
fn rules() -> &'static [Option<Rule>] {
    static KIND_RULES: OnceLock<Vec<Option<Rule>>> = OnceLock::new();
    KIND_RULES.get_or_init(|| {
        let language = language();
        let by_name: BTreeMap<&str, Rule> = RULES.iter().copied().collect();
        (0..language.node_kind_count() as u16)
            .map(|id| {
                if !language.node_kind_is_named(id) || !language.node_kind_is_visible(id) {
                    return None;
                }
                let name = language.node_kind_for_id(id).unwrap_or_default();
                let rule = by_name.get(name).copied();
                assert!(
                    rule.is_some() || name == "ERROR",
                    "the grammar's node `{name}` has no rule in the differential"
                );
                rule
            })
            .collect()
    })
}

/// The characters an operator is made of, R-192.
fn is_symbol(byte: u8) -> bool {
    b"+-*/%<>=!?&|^~".contains(&byte)
}

fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// How many bytes of blanks `source` starts with, on its first line or, with the comments between them, on all.
fn blank_length(source: &[u8], crosses_lines: bool) -> usize {
    let mut length = 0;
    loop {
        let rest = &source[length..];
        match rest.first() {
            Some(b'\n') if !crosses_lines => return length,
            Some(&byte) if is_blank(byte) => length += 1,
            Some(b'/') if crosses_lines && rest.starts_with(b"//") => {
                length += rest.iter().take_while(|&&byte| byte != b'\n').count();
            }
            _ => return length,
        }
    }
}

/// Parses `source` with the grammar of R-007 into its flat summary of named nodes; `Err` when the runtime takes no
/// such language or gives no tree, never for a source it finds an error in.
pub fn tree_sitter_parse(source: &[u8]) -> Result<GrammarTree, String> {
    thread_local! {
        static PARSER: RefCell<Option<tree_sitter::Parser>> = const { RefCell::new(None) };
    }
    let whitespace = |&byte: &u8| matches!(byte, b' ' | b'\t' | b'\n' | b'\r');
    let trimmed = source.iter().rposition(|byte| !whitespace(byte)).map_or(0, |last| last + 1);
    let tree = PARSER.with_borrow_mut(|slot| {
        if slot.is_none() {
            let mut parser = tree_sitter::Parser::new();
            parser.set_language(language()).map_err(|error| format!("the grammar does not load: {error}"))?;
            *slot = Some(parser);
        }
        // The token of a name after a block takes the blanks before it, so tree-sitter gives an error where a source
        // ends in them, `if a { b } `; they carry nothing.
        let parsed = slot.as_mut().and_then(|parser| parser.parse(&source[..trimmed], None));
        parsed.ok_or_else(|| "tree-sitter gave no tree".to_owned())
    })?;
    let mut summary = GrammarTree::default();
    let mut cursor = tree.walk();
    let mut depth = 0;
    loop {
        let node = cursor.node();
        let (mut start, end) = (node.start_byte() as u32, node.end_byte() as u32);
        if (node.is_error() || node.is_missing()) && summary.error.is_none() {
            summary.error = Some(start..end);
        }
        let named = node.is_named();
        if node.kind() == "mut" && node.parent().is_none_or(|parent| parent.kind() != "let_declaration") {
            summary.mutables.push(start);
        }
        // Where no operator may stand the grammar's lexer takes the `=` of a longer run, `=- 1`, which R-257 keeps
        // whole.
        let rest = source.get(end as usize..).unwrap_or_default();
        let splits = rest.first().is_some_and(|&next| is_symbol(next)) && !rest.starts_with(b"//");
        if splits && !named && ASSIGNMENTS.contains(&node.kind().as_bytes()) && summary.error.is_none() {
            summary.error = Some(start..end + 1);
        }
        if named {
            // After a block's `}` on its line a token takes the blanks before it, a form's word among them, R-270.
            let text = source.get(start as usize..end as usize).unwrap_or_default();
            let blank = text.iter().take_while(|&&byte| is_blank(byte)).count();
            start += if blank < text.len() { blank as u32 } else { 0 };
            if node.kind() != "mark" && text.get(blank) == Some(&b'@') && node.child_count() == 0 {
                start += 1;
            }
            summary.kinds.push(node.kind_id());
            summary.depths.push(depth);
            summary.starts.push(start);
            summary.ends.push(end);
        }
        if cursor.goto_first_child() {
            depth += u32::from(named);
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                if tree.root_node().has_error() && summary.error.is_none() {
                    summary.error = Some(0..source.len() as u32);
                }
                return Ok(summary);
            }
            depth -= u32::from(cursor.node().is_named());
        }
    }
}

impl GrammarTree {
    fn rule(&self, index: usize) -> Rule {
        self.kinds.get(index).and_then(|&kind| rules().get(usize::from(kind)).copied().flatten()).unwrap_or(Rule::Open)
    }

    fn name(&self, index: usize) -> &'static str {
        self.kinds.get(index).and_then(|&kind| language().node_kind_for_id(kind)).unwrap_or_default()
    }

    /// The index past the last descendant of the node at `index`.
    fn subtree_end(&self, index: usize) -> usize {
        let deeper = self.depths[index + 1..].iter().take_while(|&&depth| depth > self.depths[index]).count();
        index + 1 + deeper
    }

    fn is_comment(&self, index: usize) -> bool {
        matches!(self.name(index), "comment" | "doc_comment" | "file_comment")
    }

    /// The children of the node at `index`, in source order, the comments between them left out.
    fn children(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        let end = self.subtree_end(index);
        let mut next = index + 1;
        std::iter::from_fn(move || {
            let child = next;
            (child < end).then(|| {
                next = self.subtree_end(child);
                child
            })
        })
        .filter(|&child| !self.is_comment(child))
    }

    fn text<'source>(&self, index: usize, source: &'source [u8]) -> &'source [u8] {
        source.get(self.starts[index] as usize..self.ends[index] as usize).unwrap_or_default()
    }

    fn is_blank_before(&self, index: usize, source: &[u8]) -> bool {
        let start = self.starts[index] as usize;
        start == 0 || is_blank(source[start - 1]) || b"[({,;".contains(&source[start - 1])
    }

    fn is_blank_after(&self, index: usize, source: &[u8]) -> bool {
        match source.get(self.ends[index] as usize..).unwrap_or_default() {
            [] | [b'/', b'/', ..] => true,
            [b':', ..] => !self.is_blank_before(index, source),
            [next, ..] => is_blank(*next) || b"])},;".contains(next),
        }
    }

    /// Whether the chain at `index`, a child of `parent`, is a form: a name standing whole that a prefix operator
    /// follows, `assert -x;`, opens one by R-257's spacing and R-270, where the grammar, which reads no spacing, gives
    /// one flat chain. A chain after a form's word opens with one more word.
    fn chain_opens_form(&self, index: usize, parent: usize, source: &[u8]) -> bool {
        let mut children = self.children(index);
        let (Some(name), Some(operator)) = (children.next(), children.next()) else { return false };
        let is_first = self.children(parent).next() == Some(index);
        let whole = match self.name(parent) {
            // A declaration's or a parameter's type takes no form, its value does.
            "const_declaration" | "let_declaration" | "parameter" | "field_declaration" | "enumerator"
            | "asm_operand" => {
                let before = source.get(..self.starts[index] as usize).unwrap_or_default();
                before.iter().rev().find(|&&byte| !is_blank(byte)) == Some(&b'=')
            }
            // A literal's body without braces, R-219, right after its parameters.
            "function_literal" => {
                let before = self.children(parent).take_while(|&child| child != index).last();
                before.is_some_and(|before| {
                    let gap = source.get(self.ends[before] as usize..self.starts[index] as usize).unwrap_or_default();
                    self.name(before) == "parameters" && gap.iter().all(|&byte| is_blank(byte))
                })
            }
            "assignment" => {
                let form = self.parent(parent);
                let left = self.children(parent).next().unwrap_or(index);
                if is_first {
                    self.name(form) != "form" || self.follows_word(parent, form)
                } else {
                    self.name(form) != "form"
                        && !(self.name(left) == "operator_chain" && self.chain_opens_form(left, parent, source))
                }
            }
            "field_initializer" | "index_expression" | "break_statement" => !is_first,
            "expression_statement" | "return_statement" | "arguments" | "block" | "struct_literal" => true,
            "typed_literal" => !is_first,
            "form" => self.follows_word(index, parent),
            "parenthesized_expression" | "tuple_expression" => true,
            _ => false,
        };
        whole
            && self.name(name) == "identifier"
            && self.rule(operator) == Rule::Class(Class::Operator)
            && self.is_blank_before(operator, source)
            && !self.is_blank_after(operator, source)
    }

    /// Whether a word comes right before the node at `index` in the form at `form`, whose reserved leading word is no
    /// node.
    fn follows_word(&self, index: usize, form: usize) -> bool {
        let mut pairs = self.children(form).zip(self.children(form).skip(1));
        self.children(form).next() == Some(index)
            || pairs.any(|(before, child)| child == index && self.name(before) == "word")
    }

    fn parent(&self, index: usize) -> usize {
        (0..index).rev().find(|&before| self.depths[before] < self.depths[index]).unwrap_or(0)
    }

    /// Reads the operator chain at `index` by its spacing, R-257: why it is none, or its operators' fixities and its
    /// children that are words of the form it stands in. A name is one after a complete operand, `f x! times`, where
    /// the grammar, which gives no operator a fixity, takes `!` for an infix operator and the name for its right
    /// operand.
    fn chain_read(&self, index: usize, parent: usize, source: &[u8]) -> Result<ChainRead, String> {
        let opens = self.chain_opens_form(index, parent, source);
        let left = self.children(parent).next().unwrap_or(index);
        let assigned = self.name(parent) == "assignment"
            && (self.name(self.parent(parent)) == "form"
                || (self.name(left) == "operator_chain" && self.chain_opens_form(left, parent, source)));
        let in_form = opens || assigned || self.name(parent) == "form";
        let right_side = assigned && left != index;
        let mut words = Vec::new();
        let mut operators = Vec::new();
        let mut previous = None;
        let mut operand_before = false;
        // An operand of a form, and a limit's bound, start with no operator standing alone.
        let mut starts = (in_form && !opens && !right_side) || self.name(parent) == "limit_entry";
        let mut end = self.starts[index];
        for child in self.children(index).skip(usize::from(opens)) {
            let text = self.text(child, source);
            let gap = source.get(end as usize..self.starts[child] as usize).unwrap_or_default();
            end = self.ends[child];
            let starting = std::mem::take(&mut starts);
            let follows_mut = gap.windows(3).any(|word| word == b"mut");
            if follows_mut && operand_before {
                return Err(format!("the `mut` before {} follows an operand, R-113", self.starts[child]));
            }
            let after_type = previous.replace(child).is_some_and(|before| self.name(before) == "distinct_type");
            let refused = match self.rule(child) {
                // `distinct *T + 3`: no symbol goes on after a distinct type.
                Rule::Class(Class::Operator) if after_type => true,
                Rule::Class(Class::Operator) => {
                    let blanks = (self.is_blank_before(child, source), self.is_blank_after(child, source));
                    let (fixity, refused) = match (operand_before, blanks) {
                        // Spaced from what follows alone.
                        (true, (false, true)) => (Class::PostfixOperator, false),
                        (true, (true, true) | (false, false)) => (Class::InfixOperator, false),
                        // The `..` of `[..]`, which no `mut` stands before.
                        (false, (_, true)) => (Class::NullaryOperator, starting || follows_mut),
                        (false, (true, false)) => (Class::PrefixOperator, false),
                        // A prefix operator after an operand, or an infix one without its left operand.
                        (true, (true, false)) | (false, (false, false)) => (Class::PrefixOperator, true),
                    };
                    operand_before = matches!(fixity, Class::PostfixOperator | Class::NullaryOperator);
                    operators.push((child, fixity));
                    refused
                }
                Rule::Class(Class::WordOperator) if text == b"not" => operand_before || follows_mut,
                // `in` ends a form's operand, R-270.
                Rule::Class(Class::WordOperator) if text == b"in" && (opens || right_side) && operand_before => {
                    words.push(child);
                    operand_before = false;
                    starts = true;
                    false
                }
                Rule::Class(Class::WordOperator) => !std::mem::replace(&mut operand_before, false),
                Rule::Open => false,
                _ if operand_before && in_form && self.name(child) == "identifier" => {
                    words.push(child);
                    operand_before = false;
                    starts = true;
                    false
                }
                // `mut` stands before what is written, neither a literal, R-219, nor a form, and no `T: Interface`, R-240.
                Rule::Class(Class::Named) if follows_mut => true,
                _ if (in_form || follows_mut) && WHOLE_KINDS.contains(&self.name(child)) => true,
                _ => std::mem::replace(&mut operand_before, true),
            };
            if refused {
                let at = self.starts[child];
                return Err(format!("`{}` at {at} breaks its chain, R-257", String::from_utf8_lossy(text)));
            }
        }
        if end < self.ends[index] {
            return Err(format!("the chain at {} ends in `mut`, R-113", self.starts[index]));
        }
        let ends_in_word = words.last().is_some_and(|&word| self.children(index).last() == Some(word));
        if operand_before || ends_in_word {
            Ok(ChainRead { words, operators })
        } else {
            Err(format!("the chain at {} ends in an operator, R-257", self.starts[index]))
        }
    }

    /// Each node's parent, the root its own.
    fn parents(&self) -> Vec<usize> {
        let mut open: Vec<usize> = Vec::new();
        let parent_of = |index: usize| {
            open.truncate(self.depths[index] as usize);
            let parent = open.last().copied().unwrap_or(0);
            open.push(index);
            parent
        };
        (0..self.kinds.len()).map(parent_of).collect()
    }

    /// The names of a form after the chain at `index` whose last operand is a word, `f x! times count { }`, each with
    /// what R-270 reads it as where the grammar, one name off, reads the other: after a word a name is the operand
    /// unless an operand that is no name follows it, and after an operand it is a word.
    fn names_after(&self, index: usize, form: usize, source: &[u8]) -> Vec<(usize, Class)> {
        let is_name = |child: usize| {
            matches!(self.name(child), "word" | "identifier")
                && !is_form_word(self.text(child, source))
                && !matches!(self.text(child, source), b"if" | b"for" | b"while")
        };
        let siblings: Vec<usize> = self.children(form).skip_while(|&child| child != index).skip(1).collect();
        let mut names = Vec::new();
        let mut follows_word = true;
        for (position, &child) in siblings.iter().enumerate() {
            if !is_name(child) {
                break;
            }
            let ends = siblings
                .get(position + 1)
                .is_none_or(|&next| is_name(next) || matches!(self.name(next), "word" | "block" | "limit_clause"));
            follows_word = !(follows_word && ends);
            names.push((child, if follows_word { Class::Word } else { Class::Identifier }));
        }
        names
    }

    fn outline(&self, source: &[u8]) -> Outline {
        let mut outline = Outline { mutables: self.mutables.clone(), ..Outline::default() };
        let parents = self.parents();
        // Each chain's operators as their spacing reads them; one outside a chain is a postfix expression's.
        let mut fixities: BTreeMap<usize, Class> = BTreeMap::new();
        let mut renamed: Vec<(usize, Class)> = Vec::new();
        let mut index = 0;
        let mut deferred = usize::MAX;
        // The words within the chains being read, the innermost chain's last, each with the end of the chain after it.
        let mut words: Vec<(usize, u32)> = Vec::new();
        while index < self.kinds.len() {
            let mut range = self.starts[index]..self.ends[index];
            if let Some(&(word, end)) = words.last()
                && word == index
            {
                words.pop();
                outline.push(Class::Word, range);
                index = self.subtree_end(index);
                let single = index >= self.kinds.len() || self.ends[index] == end;
                if end > self.ends[word] && !single {
                    outline.push(Class::Chain, self.starts[index]..end);
                }
                continue;
            }
            if let Some(&(_, class)) = renamed.iter().find(|(name, _)| *name == index) {
                outline.push(class, range);
                index = self.subtree_end(index);
                continue;
            }
            // A chain whose first operand alone stands before a word of the form around it, `a in c`, is that operand.
            let mut is_operand = false;
            if self.name(index) == "operator_chain" {
                let children: Vec<usize> = self.children(index).collect();
                let ChainRead { words: read, operators } =
                    self.chain_read(index, parents[index], source).unwrap_or_default();
                fixities.extend(operators);
                is_operand = !read.is_empty()
                    && children.get(1) == read.first()
                    && self.rule(children[0]) != Rule::Class(Class::Operator);
                if read.last().is_some_and(|word| children.last() == Some(word)) {
                    renamed = self.names_after(index, parents[index], source);
                }
                // A word within the value a form's operand assigns ends the assignment, `return left = + right`.
                if let Some(&word) = read.first()
                    && self.name(parents[index]) == "assignment"
                    && self.children(parents[index]).last() == Some(index)
                    && !self.chain_opens_form(index, parents[index], source)
                    && let Some(assigned) = outline.classes.iter().rposition(|&class| class == Class::Assignment)
                {
                    let before = children.iter().rev().find(|&&child| child < word);
                    outline.ends[assigned] = before.map_or(range.end, |&before| self.ends[before]);
                }
                for &word in read.iter().rev() {
                    words.push((word, range.end));
                    let before = children.iter().rev().find(|&&child| child < word);
                    range.end = before.map_or(range.end, |&before| self.ends[before]);
                }
            }
            match self.rule(index) {
                Rule::Open => {}
                _ if is_operand => {}
                // `defer close(file);` is one statement to the hand parser, its `;` the `defer`'s.
                Rule::Class(Class::ExpressionStatement) if index == deferred => {}
                Rule::Class(Class::Chain) if self.chain_opens_form(index, parents[index], source) => {
                    let mut children = self.children(index);
                    let (Some(word), Some(operator)) = (children.next(), children.next()) else { break };
                    let operand = self.starts[operator]..range.end;
                    // `f *x = 1;` is the form whose operand assigns, R-269, no assignment to `f *x`.
                    if self.name(parents[index]) == "assignment" && self.children(parents[index]).next() == Some(index)
                    {
                        let value = self.children(parents[index]).last().unwrap_or(index);
                        let assigned = outline.classes.len() - 1;
                        match self.name(self.parent(parents[index])) {
                            "form" => outline.truncate(assigned),
                            "parenthesized_expression" => outline.classes[assigned] = Class::Form,
                            // `quote { f *x = 1 }` and `defer f *x = 1;` hold it with no `;` of its own.
                            _ if outline.ends[assigned] == self.ends[value] => outline.classes[assigned] = Class::Form,
                            _ => {
                                outline.classes[assigned] = Class::ExpressionStatement;
                                outline.push(Class::Form, range.start..self.ends[value]);
                            }
                        }
                        outline.push(Class::Word, self.starts[word]..self.ends[word]);
                        outline.push(Class::Assignment, operand.start..self.ends[value]);
                    } else {
                        if self.name(parents[index]) != "form" {
                            outline.push(Class::Form, range.start..self.ends[index]);
                        }
                        outline.push(Class::Word, self.starts[word]..self.ends[word]);
                    }
                    outline.push(Class::Chain, operand);
                    index = operator;
                    continue;
                }
                Rule::Class(Class::Assignment) if index == deferred => {
                    let value = self.children(index).last().unwrap_or(index);
                    outline.push(Class::Assignment, range.start..self.ends[value]);
                }
                Rule::Class(Class::Parenthesized) if is_operator_name(self.text(index, source)) => {
                    outline.push(Class::Parenthesized, range);
                    index = self.subtree_end(index);
                    continue;
                }
                Rule::Class(Class::Operator) => {
                    outline.push(fixities.get(&index).copied().unwrap_or(Class::PostfixOperator), range);
                }
                Rule::Class(class) => outline.push(class, range),
                Rule::Whole(class) => {
                    outline.push(class, range);
                    index = self.subtree_end(index);
                    continue;
                }
            }
            if self.name(index) == "defer_statement" {
                deferred = self.children(index).last().unwrap_or(usize::MAX);
            }
            index += 1;
        }
        outline
    }

    /// The name or pattern a declaration or a parameter states, after its marks, its tags and any comment.
    fn declared_name(&self, declaration: usize) -> Option<usize> {
        let stands_before = ["mark", "tag", "comment", "doc_comment", "file_comment"];
        self.children(declaration).find(|&child| !stands_before.contains(&self.name(child)))
    }

    /// Why the source is no program although the grammar finds no error in it: a rule the grammar cannot hold, each
    /// read here from its tree and the source alone.
    fn refusal(&self, source: &[u8]) -> Option<String> {
        if let Err(error) = std::str::from_utf8(source) {
            return Some(format!("byte {} is no UTF-8", error.valid_up_to()));
        }
        // Tree-sitter's runtime passes over one at the start of a source, before the grammar reads a byte.
        if source.starts_with("\u{feff}".as_bytes()) {
            return Some("a byte order mark stands above the scope line, R-238".to_owned());
        }
        let opening = (1..self.kinds.len()).find(|&child| !matches!(self.name(child), "comment" | "file_comment"));
        match opening.map(|child| self.name(child)) {
            Some("scope_line") => {}
            Some(other) => return Some(format!("{other} stands above the scope line, R-238")),
            None => return Some("no scope line, R-238".to_owned()),
        }
        let parents = self.parents();
        let mut named_to = 0;
        (0..self.kinds.len()).find_map(|index| {
            let text = self.text(index, source);
            // An operator's name is no expression, `(_ ..)`.
            if self.name(index) == "parenthesized_expression" && is_operator_name(text) {
                named_to = named_to.max(self.subtree_end(index));
            }
            if index < named_to {
                return self.operator_name_refusal(index, parents[index], source);
            }
            let at = self.starts[index];
            match self.name(index) {
                "operator_chain" => self.chain_read(index, parents[index], source).err(),
                "form" => self.form_refusal(index, source),
                "number" => self.number_dot_refusal(index, parents[index], source),
                "operator" if ASSIGNMENTS.contains(&text) => {
                    Some(format!("the assignment `{}` at {at} is no operator, R-116", String::from_utf8_lossy(text)))
                }
                "operator" if text.starts_with(b".") && !text.starts_with(b"..") => {
                    Some(format!("a `.` at {at} starts no operator, R-257"))
                }
                "operator" if at > 0 && source[at as usize - 1] == b':' && text[0] != b'.' => {
                    Some(format!("the `:` before {at} is part of the operator, R-257"))
                }
                "struct_literal" | "typed_literal" => {
                    let is_spread = |child: usize| {
                        let text = self.text(child, source);
                        text.starts_with(b"..") && text != b".."
                    };
                    let names_field = self.children(index).any(|child| self.name(child) == "field_initializer");
                    (names_field && self.children(index).any(is_spread))
                        .then(|| format!("the struct literal at {at} takes another value's fields, R-118"))
                }
                "limit_entry" => {
                    let bound = self.children(index).nth(1).map_or(&[][..], |bound| self.text(bound, source));
                    if bound.starts_with(b"$") && !self.in_quote(index, &parents) {
                        return Some(format!("the bound after {at} splices outside a `quote`, R-268"));
                    }
                    let touches = self.touches_string(index, source);
                    touches.then(|| format!("the limit at {at} touches its bound, R-067"))
                }
                "word_operator" if text == b"or" && self.name(parents[parents[index]]) == "requires_clause" => {
                    Some(format!("the `or` at {at} joins a clause without parentheses, R-240"))
                }
                "type_requirement" if !self.stands_in(index, "requires_clause", &parents) => {
                    Some(format!("the membership test at {at} stands outside a clause, R-084"))
                }
                "dollar_identifier"
                    if matches!(self.name(parents[index]), "label" | "limit_clause")
                        && !self.in_quote(index, &parents) =>
                {
                    Some(format!("the label or bound at {at} splices outside a `quote`, R-268"))
                }
                "const_declaration" | "let_declaration" | "let_condition" => {
                    let name = self.declared_name(index);
                    let word = name.map(|name| self.text(name, source)).unwrap_or_default();
                    let word = word.split(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_').next();
                    // `true` is a value that a `let` with `:=` alone matches, R-276.
                    if let Some(name) = name
                        && self.name(name) == "boolean"
                    {
                        // By their tokens, since a comment may stand between.
                        let before = lex(&source[..self.starts[name] as usize]);
                        let after = lex(&source[self.ends[name] as usize..]);
                        let is_mutable =
                            before.kinds.iter().rfind(|&&kind| kind != TokenKind::Eof && !kind.is_trivia())
                                == Some(&TokenKind::Mut);
                        let is_matched = after.kind(after.significant(TokenIndex(0))) == TokenKind::ColonEqual;
                        return (is_mutable || !is_matched)
                            .then(|| format!("a reserved word names the binding at {at}, R-122"));
                    }
                    matches!(word, Some(b"scope" | b"struct" | b"union" | b"enum" | b"pub" | b"distinct"))
                        .then(|| format!("the binding at {at} names a type's own word, R-122"))
                }
                "parameter" => {
                    let pattern = self.declared_name(index);
                    let word = pattern.map(|pattern| self.text(pattern, source)).unwrap_or_default();
                    is_reserved_word(word).then(|| format!("a reserved word names the parameter at {at}, R-122"))
                }
                // Neither a reserved word nor the prefix of a literal is padded, and a `"` that touches a name makes one.
                "identifier" | "word"
                    if text.contains(&b'\\')
                        && (is_reserved_word(&name_joined(text.trim_ascii_start()))
                            || source.get(self.ends[index] as usize) == Some(&b'"')) =>
                {
                    Some(format!("the padding at {at} stands in no name, R-122"))
                }
                "break_statement" => {
                    let touches = self.touches_string(index, source);
                    touches.then(|| format!("the label of the break at {at} touches its value, R-262"))
                }
                // A name that touches its `:` or `$` is a token of its own, which the reserved words do not leave out.
                "identifier" if matches!(self.name(parents[index]), "label" | "dollar_identifier") => {
                    is_reserved_word(text).then(|| format!("a reserved word names something at {at}, R-122"))
                }
                "assignment"
                    if self.name(parents[index]) == "parenthesized_expression"
                        && !self.chain_opens_form(index + 1, index, source) =>
                {
                    Some(format!("an assignment at {at} is no value, R-269"))
                }
                "assignment" => self.assignment_refusal(index, source),
                _ => None,
            }
        })
    }

    /// Whether a `quote` is around the node at `index`, where alone a label or a bound splices, R-268, R-284.
    fn in_quote(&self, index: usize, parents: &[usize]) -> bool {
        self.stands_in(index, "quote_expression", parents)
    }

    /// Whether a node named `wanted` is around the node at `index`.
    fn stands_in(&self, index: usize, wanted: &str, parents: &[usize]) -> bool {
        let mut around = index;
        while around != 0 {
            around = parents[around];
            if self.name(around) == wanted {
                return true;
            }
        }
        false
    }

    /// Whether a string touches the name before it in the node at `index`, `break a"x"`, one prefixed literal to the
    /// hand parser.
    fn touches_string(&self, index: usize, source: &[u8]) -> bool {
        let children: Vec<usize> = self.children(index).collect();
        matches!(children[..], [name, value]
            if self.ends[name] == self.starts[value] && self.text(value, source).starts_with(b"\""))
    }

    /// Why the node at `index` stands in no operator's name, R-192: its holes and not its spacing place its operators,
    /// so two symbols never stand side by side, and a hole is no form's word.
    fn operator_name_refusal(&self, index: usize, parent: usize, source: &[u8]) -> Option<String> {
        let at = self.starts[index];
        if self.name(index) == "word" && self.text(index, source) == b"_" {
            return Some(format!("the hole at {at} is no word, R-192"));
        }
        if self.name(index) == "operator" && ASSIGNMENTS.contains(&self.text(index, source)) {
            return Some(format!("the assignment at {at} is no operator, R-116"));
        }
        let children: Vec<usize> = self.children(index).collect();
        if self.name(index) == "form" {
            let nameless = children.get(1).is_some_and(|&next| is_form_word(self.text(next, source)));
            if nameless && self.name(children[0]) == "word" && self.starts[children[0]] == at {
                return Some(format!("the name at {at} stands before no operand, R-270"));
            }
            if self.name(children[0]) == "word"
                && children.get(1).is_some_and(|&next| self.starts[next] == self.ends[children[0]])
            {
                return Some(format!("the name at {at} touches its hole, R-270"));
            }
            // `(step -_ step)`: between a name and a hole a symbol is infix, so the name is no word.
            let is_name = |word: usize| self.name(word) == "word" && !is_form_word(self.text(word, source));
            let is_infix = |chain: usize| self.name(chain) == "operator_chain" && self.name(chain + 1) == "operator";
            return children
                .windows(2)
                .any(|pair| is_name(pair[0]) && is_infix(pair[1]))
                .then(|| format!("a name of the form at {at} stands before an infix operator, R-192"));
        }
        if self.name(index) != "operator_chain" {
            return None;
        }
        let is_symbol = |child: usize| self.rule(child) == Rule::Class(Class::Operator);
        let is_word = |child: usize| self.rule(child) == Rule::Class(Class::WordOperator);
        let is_not = |child: usize| is_word(child) && self.text(child, source) == b"not";
        let broken = children.windows(2).any(|pair| {
            (is_symbol(pair[0]) && is_symbol(pair[1])) || (is_not(pair[1]) && !is_symbol(pair[0]) && !is_word(pair[0]))
        });
        let ends_in_word = children.last().is_some_and(|&last| is_word(last));
        let alone = self.name(parent) == "form" && children.len() == 1;
        (broken || ends_in_word || alone).then(|| format!("the chain at {at} is no operator's name, R-192"))
    }

    /// Why the assignment at `index`, its left side a form's opening as in `f *x = 1;`, is none: a form's operand
    /// assigns with `=` alone, and what stands whole is no operand, R-269.
    fn assignment_refusal(&self, index: usize, source: &[u8]) -> Option<String> {
        let (left, right) = (self.children(index).next()?, self.children(index).last()?);
        if self.name(left) != "operator_chain" || !self.chain_opens_form(left, index, source) {
            return None;
        }
        let between = source.get(self.ends[left] as usize..self.starts[right] as usize).unwrap_or_default();
        let stands_whole = WHOLE_KINDS.contains(&self.name(right));
        (between.trim_ascii() != b"=" || stands_whole)
            .then(|| format!("the form at {} assigns as a statement, R-269", self.starts[index]))
    }

    /// Why the number at `index` has no member, `5. x`: a `.` that touches it and stands before a space misses its digit,
    /// R-262, where the grammar reads a member of the number.
    fn number_dot_refusal(&self, index: usize, parent: usize, source: &[u8]) -> Option<String> {
        if self.children(parent).next() != Some(index) {
            return None;
        }
        let after = source[self.ends[index] as usize..].strip_prefix(b".")?;
        let misses_digit = after.first().is_none_or(|&byte| is_blank(byte)) || after.starts_with(b"//");
        misses_digit.then(|| format!("the `.` at {} misses its digit, R-262", self.ends[index]))
    }

    /// Whether one of the `children` of `form` is a form behind another word than `else` that a block or an operator
    /// follows, so that it stood in the head, R-270. The grammar reads a next statement or a word there. Only a form
    /// that needs a block of its own goes on with it on a later line.
    fn holds_form_in_head(&self, form: usize, children: &[usize], source: &[u8]) -> bool {
        let leading = self.text(form, source).split(|byte| !byte.is_ascii_lowercase()).next();
        let needs_block = matches!(leading, Some(b"if" | b"while" | b"for" | b"unroll"));
        children.iter().enumerate().any(|(position, &form)| {
            let follows_else = position > 0 && self.text(children[position - 1], source) == b"else";
            let is_form = matches!(self.name(form), "form" | "switch_expression" | "loop_expression");
            if !is_form || follows_else || !self.text(form, source).ends_with(b"}") {
                return false;
            }
            let behind = source.get(self.ends[form] as usize..).unwrap_or_default();
            let next = &behind[blank_length(behind, needs_block)..];
            let name_length = next.iter().take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_').count();
            next.starts_with(b"{") || next.starts_with(b"[") || matches!(&next[..name_length], b"and" | b"or" | b"is")
        })
    }

    /// Why the form at `index` is none: a name is a word only before a spaced operand, R-270, so neither `a'c'` nor
    /// `a - {` opens one, and a `limit` clause bounds what stands before it, which `in`, `else` and `with` still lack.
    fn form_refusal(&self, index: usize, source: &[u8]) -> Option<String> {
        let children: Vec<usize> = self.children(index).collect();
        if children.first().is_some_and(|&first| self.name(first) == "limit_clause") {
            return Some(format!("no operand before the limit clause of the form at {}, R-270", self.starts[index]));
        }
        if self.holds_form_in_head(index, &children, source) {
            return Some(format!("a form stands in the head of the one at {} without parentheses", self.starts[index]));
        }
        children.windows(2).enumerate().find_map(|(position, pair)| {
            let [word, next] = *pair else { return None };
            if self.name(word) == "label" && self.name(next) != "block" && self.starts[next] == self.ends[word] {
                return Some(format!("the label at {} touches its operand, R-270", self.starts[word]));
            }
            if self.name(word) == "operator_chain" && self.text(next, source) == b":" {
                let last = self.children(word).last();
                let read = self.chain_read(word, index, source).ok()?;
                return (read.words.last().copied() == last)
                    .then(|| format!("no operand after the word before the `:` at {}, R-270", self.starts[next]));
            }
            if self.name(word) != "word" {
                return None;
            }
            let at = self.starts[word];
            if self.text(word, source) == b":" {
                return (self.name(next) == "identifier")
                    .then(|| format!("a name and no statement stands behind the `:` at {at}, R-270"));
            }
            if is_form_word(self.text(word, source)) {
                return (self.name(next) == "limit_clause")
                    .then(|| format!("no operand after the word at {at}, R-270"));
            }
            let follows_word = position == 0 || self.name(children[position - 1]) == "word";
            let touches = self.starts[next] == self.ends[word];
            if touches && (follows_word || self.name(next) != "block") {
                return Some(format!("the word at {at} touches its operand, R-270"));
            }
            if position == 0 && is_form_word(self.text(next, source)) {
                return Some(format!("the name at {at} stands before no operand, R-270"));
            }
            let mut first = next;
            while matches!(self.name(first), "operator_chain" | "assignment") {
                first += 1;
            }
            let alone = self.rule(first) == Rule::Class(Class::Operator) && self.is_blank_after(first, source);
            alone.then(|| format!("an operator stands alone after the word at {at}, R-257"))
        })
    }
}

/// The reserved words that stand as words within a form, opening none there, R-270.
fn is_form_word(text: &[u8]) -> bool {
    matches!(text, b"else" | b"in" | b"with")
}

/// What `chain_read` reads in a chain: its children that are words of the form around it, and each operator's fixity.
#[derive(Default)]
struct ChainRead {
    words: Vec<usize>,
    operators: Vec<(usize, Class)>,
}

/// The kinds of what stands whole, never an operand.
const WHOLE_KINDS: &[&str] = &[
    "asm_expression",
    "block",
    "capture_block",
    "form",
    "function_literal",
    "labeled_block",
    "loop_expression",
    "marked_block",
    "quote_expression",
    "switch_expression",
];

fn is_reserved_word(word: &[u8]) -> bool {
    RESERVED_WORDS.split(' ').any(|reserved| reserved.as_bytes() == word)
}

/// Whether the parenthesized `text` is an operator's name, R-192: a symbol alone, `(..)`, or a hole `_` beside names,
/// and a symbol, a bracket or a reserved word among them, `(_[_] = _)`.
fn is_operator_name(text: &[u8]) -> bool {
    let text = name_joined(text);
    let inner = text.get(1..text.len().saturating_sub(1)).unwrap_or_default().trim_ascii();
    let is_word = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    let is_symbol = |byte: &u8| is_symbol(*byte);
    let named = inner.iter().enumerate().all(|(at, byte)| {
        let next = inner.get(at + 1);
        match byte {
            b':' if next == Some(&b'=') && !inner.get(at + 2).is_some_and(is_symbol) => let_stands(inner, at),
            b':' => next.is_some_and(is_symbol) || label_stands(inner, at) || body_stands(inner, at),
            b'$' => next.is_some_and(is_symbol) && at > 0 && is_symbol(&inner[at - 1]),
            _ => is_word(byte) || is_symbol(byte) || is_blank(*byte) || b"{}[].".contains(byte),
        }
    });
    let is_reserved = is_reserved_word;
    let is_operator = |word: &[u8]| OPERATOR_NAME_WORDS.split(' ').any(|operator| operator.as_bytes() == word);
    let words: Vec<&[u8]> = inner.split(|byte| !is_word(byte)).filter(|word| !word.is_empty()).collect();
    let is_foreign = |word: &[u8]| word[0].is_ascii_digit() || (is_reserved(word) && !is_operator(word));
    if !named || words.iter().any(|word| is_foreign(word)) {
        return false;
    }
    let other =
        inner.iter().any(|byte| !is_word(byte) && !is_blank(*byte)) || words.iter().any(|word| is_operator(word));
    let symbol_alone = !inner.is_empty() && inner.iter().all(|byte| is_symbol(byte) || b".:$".contains(byte));
    // Two names side by side are a word beside a hole, `(clamp _ to _)`, where a word leads.
    let is_name = |word: &[u8]| !word.is_empty() && !is_reserved(word);
    let beside = after_hole(inner).is_none()
        && inner.iter().enumerate().any(|(at, byte)| {
            let before = inner[..at].trim_ascii_end();
            is_word(byte) && before.len() < at && is_name(last_word(before).1) && {
                let after = &inner[at..];
                is_name(&after[..after.iter().position(|byte| !is_word(byte)).unwrap_or(after.len())])
            }
        });
    ((other || beside) && words.contains(&b"_".as_slice())) || (symbol_alone && inner != b".")
}

/// The word that ends `text`, which may be empty, and what stands before it.
fn last_word(text: &[u8]) -> (&[u8], &[u8]) {
    let is_word = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    text.split_at(text.iter().rposition(|byte| !is_word(byte)).map_or(0, |at| at + 1))
}

/// Whether `text` starts with the hole `_`, and what follows it.
fn after_hole(text: &[u8]) -> Option<&[u8]> {
    let rest = text.trim_ascii_start().strip_prefix(b"_")?;
    (!rest.first().is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')).then_some(rest)
}

/// Whether the `:=` at `at` of an operator's name is `let _ := _`, behind a form's word or before an `else {_}` that
/// ends the name, R-275.
fn let_stands(inner: &[u8], at: usize) -> bool {
    let (before, hole) = last_word(inner[..at].trim_ascii_end());
    let (opening, word) = last_word(before.trim_ascii_end());
    let Some(rest) = after_hole(&inner[at + 2..]).filter(|_| hole == b"_" && word == b"let") else { return false };
    let otherwise = rest.trim_ascii_start().strip_prefix(b"else").map(<[u8]>::trim_ascii_start);
    let block = otherwise.and_then(|rest| after_hole(rest.strip_prefix(b"{")?));
    !opening.is_empty() || block.is_some_and(|rest| rest.trim_ascii() == b"}")
}

/// Whether the `:` at `at` of an operator's name is a form's label, `(for:_ _ in _ {_})`, R-275.
fn label_stands(inner: &[u8], at: usize) -> bool {
    matches!(last_word(&inner[..at]).1, b"for" | b"while")
        && inner.get(at + 1) == Some(&b'_')
        && after_hole(&inner[at + 1..]).is_some()
}

/// Whether the `:` at `at` of an operator's name stands before the body of a short form, `(if _: _)`, R-275.
fn body_stands(inner: &[u8], at: usize) -> bool {
    let (before, hole) = last_word(inner[..at].trim_ascii_end());
    let is_last = after_hole(&inner[at + 1..]).is_some_and(<[u8]>::is_empty);
    hole == b"_" && !before.trim_ascii_end().is_empty() && is_last
}

/// The reserved words that stand in an operator's name, those of `language/core`'s operators and forms.
const OPERATOR_NAME_WORDS: &str = "let limit if else while for in unroll and or not is with tail";

/// R-122's reserved words.
const RESERVED_WORDS: &str = "scope const let mut pub fn struct union distinct switch case loop limit break continue \
                              return defer asm quote requires block enum as if else while for in unroll and or not is \
                              with tail true false";

// ------------------------------------------------------------------------------------------------- the hand parser

/// The compound assignments of R-116 and `=`, which end the left side of an assignment, R-269.
const ASSIGNMENTS: &[&[u8]] = &[b"=", b"+=", b"-=", b"*=", b"/=", b"%=", b"&=", b"|=", b"^=", b"<<=", b">>="];

/// Writes the hand parser's tree as an outline in the grammar's shape.
struct HandOutline<'tree> {
    tree: &'tree SyntaxTree,
    source: &'tree [u8],
    outline: Outline,
}

impl HandOutline<'_> {
    fn of(tree: &SyntaxTree, source: &[u8]) -> Outline {
        let mutables = (0..tree.count()).map(NodeIndex).filter(|&node| tree.kind(node) == NodeKind::Mut);
        let mut mutables: Vec<u32> = mutables.map(|node| tree.tokens.range(tree.main_token(node)).start).collect();
        mutables.sort_unstable();
        let mut hand = HandOutline { tree, source, outline: Outline { mutables, ..Outline::default() } };
        hand.node(SyntaxTree::ROOT);
        hand.outline
    }

    fn text(&self, node: NodeIndex) -> &[u8] {
        let range = self.tree.byte_range(node);
        self.source.get(range.start as usize..range.end as usize).unwrap_or_default()
    }

    fn end(&self, node: NodeIndex) -> u32 {
        self.tree.byte_range(node).end
    }

    /// The significant token before the one at `token`.
    fn token_before(&self, token: TokenIndex) -> TokenIndex {
        let before = (0..token.0).rev().find(|&index| !self.tree.tokens.kind(TokenIndex(index)).is_trivia());
        TokenIndex(before.unwrap_or(0))
    }

    fn leaf(&mut self, class: Class, token: TokenIndex) {
        let range = self.tree.tokens.range(token);
        self.outline.push(class, range);
    }

    fn children(&mut self, node: NodeIndex) {
        let tree = self.tree;
        for child in tree.children(node) {
            self.node(child);
        }
    }

    fn slot(&mut self, node: NodeIndex, slot: usize) {
        if let Some(child) = self.tree.slot(node, slot) {
            self.node(child);
        }
    }

    fn whole(&mut self, class: Class, node: NodeIndex) {
        self.outline.push(class, self.tree.byte_range(node));
        self.children(node);
    }

    /// A chain's or a guard's parts, as one operand or one `Chain`.
    fn parts(&mut self, parts: &[Part]) {
        let (Some(first), Some(last)) = (parts.first(), parts.last()) else { return };
        if let ([Part::Node(only)], false) = (parts, matches!(first, Part::Node(node) if self.is_operator(*node))) {
            return self.node(*only);
        }
        self.outline.push(Class::Chain, first.range(self.tree).start..last.range(self.tree).end);
        for part in parts {
            match part {
                Part::Node(node) => self.node(*node),
                Part::And(token) => self.leaf(Class::WordOperator, *token),
            }
        }
    }

    /// A chain's children, those of a chain a `mut` in it stands before, `*mut *T`, among them as in the grammar.
    fn chain_parts(&self, node: NodeIndex, parts: &mut Vec<Part>) {
        for child in self.tree.children(node) {
            let mut inner = child;
            while self.tree.kind(inner) == NodeKind::Mut
                && let Some(next) = self.tree.slot(inner, 0)
            {
                inner = next;
            }
            match self.tree.kind(inner) {
                NodeKind::Chain if inner != child => self.chain_parts(inner, parts),
                _ => parts.push(Part::Node(inner)),
            }
        }
    }

    fn is_operator(&self, node: NodeIndex) -> bool {
        self.tree.kind(node) == NodeKind::Operator
    }

    /// A chain, one with an `=` or a compound assignment where `assigns` holds an `Assignment` of the chains on its
    /// two sides, as the grammar's `assignment` and `field_initializer` are.
    fn chain(&mut self, node: NodeIndex, assigns: &[&[u8]]) {
        let mut parts = Vec::new();
        self.chain_parts(node, &mut parts);
        let split = parts.iter().position(|part| {
            matches!(part, Part::Node(child) if self.is_operator(*child) && assigns.contains(&self.text(*child)))
        });
        match split {
            Some(at) if at > 0 && at + 1 < parts.len() => {
                self.outline.push(Class::Assignment, self.tree.byte_range(node));
                self.parts(&parts[..at]);
                self.parts(&parts[at + 1..]);
            }
            _ => self.parts(&parts),
        }
    }

    /// A child that may assign: a statement's expression, a literal's item, a form's operand or a parenthesized one.
    fn assigning(&mut self, node: NodeIndex, assigns: &[&[u8]]) {
        if self.tree.kind(node) == NodeKind::Chain { self.chain(node, assigns) } else { self.node(node) }
    }

    /// An item after its marks and tags: they are the grammar's first children of a declaration, field, parameter or
    /// marked block.
    fn annotated(&mut self, node: NodeIndex) {
        let tree = self.tree;
        let Some(item) = tree.slot(node, 1) else { return self.children(node) };
        let mut inner = item;
        while tree.kind(inner) == NodeKind::ExpressionStatement {
            let Some(expression) = tree.slot(inner, 0) else { break };
            inner = expression;
        }
        let class = match tree.kind(inner) {
            NodeKind::Declaration => self.declaration_class(inner),
            NodeKind::Field => Class::Field,
            NodeKind::Parameter => Class::Parameter,
            NodeKind::Block => Class::MarkedBlock,
            // The marks of a result type stand beside it in the grammar's function.
            _ => return self.children(node),
        };
        self.outline.push(class, tree.byte_range(node));
        self.slot(node, 0);
        if class == Class::MarkedBlock { self.node(inner) } else { self.children(inner) }
    }

    fn declaration_class(&self, node: NodeIndex) -> Class {
        let first = self.tree.main_token(node);
        let is_let = self.tree.tokens.kind(first) == TokenKind::Let;
        if is_let { Class::Let } else { Class::Constant }
    }

    /// `@name.name(arguments)`: the grammar's mark holds its names and arguments flat.
    fn mark_names(&mut self, node: NodeIndex) {
        match self.tree.kind(node) {
            NodeKind::Member => {
                if let Some(object) = self.tree.slot(node, 0) {
                    self.mark_names(object);
                }
                self.leaf(Class::Identifier, self.tree.last_token(node));
            }
            NodeKind::Call => {
                if let Some(callee) = self.tree.slot(node, 0) {
                    self.mark_names(callee);
                }
                self.slot(node, 1);
            }
            _ => self.node(node),
        }
    }

    fn node(&mut self, node: NodeIndex) {
        let tree = self.tree;
        let range = tree.byte_range(node);
        match tree.kind(node) {
            NodeKind::File | NodeKind::Annotations | NodeKind::Members | NodeKind::ItemList | NodeKind::Mut => {
                self.children(node)
            }
            NodeKind::ScopeLine => {
                // The marks below it are the grammar's own nodes beside the scope line.
                let marks = tree.slot(node, 3);
                let end =
                    marks.map_or(range.end, |marks| tree.tokens.range(self.token_before(tree.main_token(marks))).end);
                self.outline.push(Class::ScopeLine, range.start..end);
                self.children(node);
            }
            NodeKind::Declaration => self.whole(self.declaration_class(node), node),
            NodeKind::Field => self.whole(Class::Field, node),
            NodeKind::Annotated => self.annotated(node),
            NodeKind::Mark => {
                self.outline.push(Class::Mark, range);
                if let Some(operand) = tree.slot(node, 0) {
                    self.mark_names(operand);
                }
            }
            NodeKind::Tag => self.whole(Class::Tag, node),
            NodeKind::Return => self.whole(Class::Return, node),
            NodeKind::Break => self.whole(Class::Break, node),
            NodeKind::Continue => self.whole(Class::Continue, node),
            NodeKind::Defer => {
                self.outline.push(Class::Defer, range);
                self.slot(node, 0);
                if let Some(expression) = tree.slot(node, 1) {
                    self.assigning(expression, ASSIGNMENTS);
                }
            }
            NodeKind::ExpressionStatement => {
                let Some(expression) = tree.slot(node, 0) else { return };
                if tree.tokens.kind(tree.last_token(node)) != TokenKind::Semicolon {
                    // A `quote` ends in an assignment without its `;`, R-255.
                    return self.assigning(expression, ASSIGNMENTS);
                }
                let first = self.outline.classes.len();
                self.outline.push(Class::ExpressionStatement, range.clone());
                self.assigning(expression, ASSIGNMENTS);
                // An assignment is a statement of its own, its `;` its last byte.
                if self.outline.classes.get(first + 1) == Some(&Class::Assignment)
                    && self.outline.starts.get(first + 1) == Some(&range.start)
                    && tree.kind(expression) == NodeKind::Chain
                {
                    self.outline.ends[first + 1] = range.end;
                    self.outline.classes.remove(first);
                    self.outline.starts.remove(first);
                    self.outline.ends.remove(first);
                }
            }
            // The body of a `case` without braces is the grammar's statement itself.
            NodeKind::Block if tree.tokens.kind(tree.main_token(node)) != TokenKind::BraceOpen => self.children(node),
            NodeKind::Block => self.whole(Class::Block, node),
            NodeKind::CaptureBlock => self.whole(Class::CaptureBlock, node),
            NodeKind::LabeledBlock => self.whole(Class::LabeledBlock, node),
            NodeKind::Loop => self.whole(Class::Loop, node),
            NodeKind::Limit => {
                self.outline.push(Class::Limit, range);
                for child in tree.children(node) {
                    if tree.kind(child) == NodeKind::Word {
                        self.leaf(Class::Identifier, tree.main_token(child));
                    } else {
                        self.node(child);
                    }
                }
            }
            NodeKind::Requires => self.whole(Class::Requires, node),
            NodeKind::Switch => self.whole(Class::Switch, node),
            NodeKind::Case => self.whole(Class::Case, node),
            NodeKind::Guard => {
                // The grammar's guard is one chain, its `and`s operators like the others.
                let mut parts = Vec::new();
                for condition in tree.children(node) {
                    if !parts.is_empty() {
                        parts.push(Part::And(self.token_before(tree.main_token(condition))));
                    }
                    match tree.kind(condition) {
                        NodeKind::Chain => self.chain_parts(condition, &mut parts),
                        _ => parts.push(Part::Node(condition)),
                    }
                }
                self.parts(&parts);
            }
            NodeKind::LetOperand => self.whole(Class::LetCondition, node),
            NodeKind::Form => {
                self.outline.push(Class::Form, range);
                for (position, child) in tree.children(node).enumerate() {
                    let word = tree.main_token(child);
                    // `with` leads a form as a token and stands within one as a word.
                    if position > 0 && tree.kind(child) == NodeKind::Word && tree.tokens.kind(word) == TokenKind::With {
                        self.leaf(Class::Word, word);
                    } else {
                        self.assigning(child, &[b"="]);
                    }
                }
            }
            NodeKind::Word => {
                // A reserved leading word is the grammar's own token, no node, R-270.
                let token = tree.main_token(node);
                let kind = tree.tokens.kind(token);
                if !kind.is_keyword() || matches!(kind, TokenKind::Else | TokenKind::In) {
                    self.leaf(Class::Word, token);
                }
                self.children(node);
            }
            NodeKind::Chain => self.chain(node, &[]),
            NodeKind::Operator => {
                let is_word = tree.tokens.kind(tree.main_token(node)).is_keyword();
                let class = match Fixity::from_word(tree.data(node)[0]) {
                    _ if is_word => Class::WordOperator,
                    Fixity::Prefix => Class::PrefixOperator,
                    Fixity::Postfix => Class::PostfixOperator,
                    Fixity::Infix => Class::InfixOperator,
                    Fixity::Nullary => Class::NullaryOperator,
                };
                self.outline.push(class, range);
            }
            NodeKind::Postfix => self.whole(Class::Postfix, node),
            NodeKind::Identifier => self.outline.push(Class::Identifier, range),
            NodeKind::Number => self.outline.push(Class::Number, range),
            NodeKind::String => self.outline.push(Class::String, range),
            NodeKind::PrefixedString => self.outline.push(Class::PrefixedLiteral, range),
            NodeKind::Character => self.outline.push(Class::Character, range),
            NodeKind::Boolean => self.outline.push(Class::Boolean, range),
            NodeKind::EnumLiteral => {
                self.outline.push(Class::ImplicitMember, range);
                self.leaf(Class::Identifier, tree.last_token(node));
            }
            NodeKind::Literal => {
                let typed = tree.slot(node, 0).is_some();
                self.outline.push(if typed { Class::TypedLiteral } else { Class::StructLiteral }, range);
                self.slot(node, 0);
                for item in tree.slot(node, 1).into_iter().flat_map(|items| tree.children(items)) {
                    self.assigning(item, &[b"="]);
                }
            }
            NodeKind::Rename => self.whole(Class::Rename, node),
            NodeKind::WholePattern => self.whole(Class::WholePattern, node),
            NodeKind::Paren => {
                self.outline.push(Class::Parenthesized, range);
                if let Some(inner) = tree.slot(node, 0) {
                    self.assigning(inner, &[b"="]);
                }
            }
            NodeKind::Tuple => self.whole(Class::Tuple, node),
            NodeKind::OperatorName => self.outline.push(Class::Parenthesized, range),
            NodeKind::Member => {
                self.whole(Class::Member, node);
                let field = tree.last_token(node);
                let is_number = tree.tokens.kind(field) == TokenKind::Number;
                self.leaf(if is_number { Class::Number } else { Class::Identifier }, field);
            }
            NodeKind::MemberOperator => self.whole(Class::Attached, node),
            NodeKind::Convert => {
                self.outline.push(Class::Attached, range.clone());
                self.slot(node, 0);
                if let (Some(object), Some(value)) = (tree.slot(node, 0), tree.slot(node, 1)) {
                    let dot = tree.tokens.significant(TokenIndex(tree.last_token(object).0 + 1));
                    let open = tree.tokens.significant(TokenIndex(dot.0 + 1));
                    self.outline.push(Class::Parenthesized, tree.tokens.range(open).start..range.end);
                    self.assigning(value, &[b"="]);
                }
            }
            NodeKind::Call => self.whole(Class::Call, node),
            NodeKind::Index => {
                self.outline.push(Class::Index, range);
                self.slot(node, 0);
                if let Some(arguments) = tree.slot(node, 1) {
                    self.children(arguments);
                }
            }
            NodeKind::ArgumentList => self.whole(Class::Arguments, node),
            NodeKind::ParameterList => self.whole(Class::Parameters, node),
            NodeKind::CaptureList => self.whole(Class::Captures, node),
            NodeKind::Parameter => self.whole(Class::Parameter, node),
            NodeKind::Named => self.whole(Class::Named, node),
            NodeKind::Function => {
                self.outline.push(Class::Function, range);
                for child in tree.children(node) {
                    // A named result, `-> root: u64`, is two fields of the grammar's function.
                    if tree.kind(child) == NodeKind::Named { self.children(child) } else { self.node(child) }
                }
            }
            NodeKind::Struct | NodeKind::Union | NodeKind::Enum => self.whole(Class::Aggregate, node),
            NodeKind::Distinct => self.whole(Class::Distinct, node),
            NodeKind::ScopeBlock => {
                self.outline.push(Class::ScopeLiteral, range);
                if let Some(block) = tree.slot(node, 0) {
                    self.children(block);
                }
            }
            NodeKind::ScopeImport => match (tree.slot(node, 0), tree.slot(node, 1)) {
                (Some(path), Some(arguments)) => {
                    // The grammar's import is the callee of the call that sets its parameters.
                    self.outline.push(Class::Call, range.clone());
                    self.outline.push(Class::ScopeImport, range.start..self.end(path));
                    self.node(path);
                    self.node(arguments);
                }
                (Some(_), None) => self.whole(Class::ScopeImport, node),
                _ => self.outline.push(Class::ScopeType, range),
            },
            NodeKind::Quote => self.whole(Class::Quote, node),
            NodeKind::Asm => {
                self.outline.push(Class::Asm, range);
                self.slot(node, 0);
                if let Some(operands) = tree.slot(node, 1) {
                    self.whole(Class::AsmOperands, operands);
                }
                self.slot(node, 2);
            }
            NodeKind::AsmOperand => self.whole(Class::AsmOperand, node),
            NodeKind::CompileTime => self.whole(Class::CompileTime, node),
            NodeKind::Error => {}
        }
    }
}

/// A part of a chain: a node of the hand parser's tree, or the `and` a guard keeps between its conditions.
#[derive(Clone, Copy)]
enum Part {
    Node(NodeIndex),
    And(TokenIndex),
}

impl Part {
    fn range(self, tree: &SyntaxTree) -> Range<u32> {
        match self {
            Self::Node(node) => tree.byte_range(node),
            Self::And(token) => tree.tokens.range(token),
        }
    }
}

// ------------------------------------------------------------------------------------------------- the comparison

/// What the two parsers said about one source: they agree, or it is an input an open question of `TODO.md` describes.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Agreement {
    /// Both accept it, their outlines equal.
    Accepted,
    /// Both refuse it.
    Refused,
    /// `x +/ y`: a symbol run ends in a `/`, which the grammar's token cannot tell from a comment's.
    SkippedSlashRun,
    /// `if a { b(); } return 1;`: a reserved word follows a form's block on its line, a word to the grammar.
    SkippedReservedAfterBlock,
    /// The hand parser alone bounds nesting, R-378, and reports nothing else in it but malformed numbers, R-262.
    SkippedNesting,
}

impl Agreement {
    pub fn is_skip(self) -> bool {
        !matches!(self, Self::Accepted | Self::Refused)
    }
}

/// The errors of `tree` that refuse its source: all but a malformed number's, which the hand parser judges, R-262, and
/// the grammar does not, R-007. The tree around such a number is whole, so it is compared; a bare `.` at a number, whose
/// tree holds an error node, stays refused.
fn structure_errors(tree: &SyntaxTree) -> impl Iterator<Item = &Diagnostic> {
    let whole = (0..tree.count()).all(|node| tree.kind(NodeIndex(node)) != NodeKind::Error);
    let at_number = |error: &Diagnostic| {
        let start = error.primary().map(|label| label.span.start);
        start.is_some_and(|start| {
            (0..tree.tokens.count())
                .map(TokenIndex)
                .any(|token| tree.tokens.kind(token) == TokenKind::Number && tree.tokens.range(token).contains(&start))
        })
    };
    tree.diagnostics.iter().filter(move |error| !(whole && error.code == Code::LiteralInvalid && at_number(error)))
}

/// The parser differential's comparison, R-007: both parsers accept `source` and give equal outlines, or both refuse
/// it. `Err` names the disagreement, unless an open question alone causes it.
pub fn parse_compare(source: &[u8]) -> Result<Agreement, String> {
    let tree = parse(source, FileId(0), "main");
    trees_compare(&tree_sitter_parse(source)?, &tree, source).or_else(|disagreement| {
        let is_nested = tree.diagnostics.iter().any(|error| error.code == Code::NestingTooDeep);
        let is_otherwise_whole =
            tree.diagnostics.iter().all(|error| matches!(error.code, Code::NestingTooDeep | Code::LiteralInvalid));
        if is_nested && is_otherwise_whole {
            return Ok(Agreement::SkippedNesting);
        }
        let Some(settled) = question_settle(&tree, source) else { return Err(disagreement) };
        let Settled { question, source: settled, breaks } = settled;
        let settled_tree = parse(&settled, FileId(0), "main");
        trees_compare(&tree_sitter_parse(&settled)?, &settled_tree, &settled).map_err(|_| disagreement)?;
        // The hand parser reads the excused bytes as it reads the settled ones, so no error of its own hides in them.
        let mut own = HandOutline::of(&tree, source);
        own.breaks_insert(&breaks);
        let refused = |tree: &SyntaxTree| structure_errors(tree).next().is_some();
        let own_agrees = refused(&tree) == refused(&settled_tree)
            && (refused(&tree) || own == HandOutline::of(&settled_tree, &settled));
        let problem = || "the hand parser reads an excused run or line otherwise than its settled text".to_owned();
        own_agrees.then_some(question).ok_or_else(problem)
    })
}

/// Compares the grammar's tree with the hand parser's of the same `source`, no question excusing a disagreement.
pub fn trees_compare(grammar: &GrammarTree, tree: &SyntaxTree, source: &[u8]) -> Result<Agreement, String> {
    let refusal = match &grammar.error {
        Some(range) => Some(format!("an error node at {}..{}", range.start, range.end)),
        None => grammar.refusal(source),
    };
    let reported = structure_errors(tree).next().map(|diagnostic| {
        let start = diagnostic.primary().map(|label| label.span.start).unwrap_or_default();
        format!("{} at {start}", diagnostic.message)
    });
    match (refusal, reported) {
        (Some(_), Some(_)) => return Ok(Agreement::Refused),
        (Some(refusal), None) => return Err(format!("the hand parser accepts it, the grammar gives {refusal}")),
        (None, Some(reported)) => return Err(format!("the grammar accepts it, the hand parser reports {reported}")),
        (None, None) => {}
    }
    match HandOutline::of(tree, source).difference(&grammar.outline(source)) {
        Some((hand, grammar)) => Err(format!("the trees differ: the hand parser gives {hand}, the grammar {grammar}")),
        None => Ok(Agreement::Accepted),
    }
}

/// A source with the open questions' inputs written so that none arises, and where a line break was put in.
struct Settled {
    question: Agreement,
    source: Vec<u8>,
    breaks: Vec<usize>,
}

/// The first open question whose input `source` holds, and `source` with every such input written so that neither
/// question arises: a run's last `/` as a `+`, and a line break before what follows a form's block on its line. The two
/// parsers must agree on that text, or something else in `source` parts them.
fn question_settle(tree: &SyntaxTree, source: &[u8]) -> Option<Settled> {
    let tokens = &tree.tokens;
    let mut question = None;
    let mut settled = source.to_vec();
    for token in (0..tokens.count()).map(TokenIndex) {
        let text = tokens.text(token, source);
        if tokens.kind(token) == TokenKind::Symbol && text.len() > 1 && text.ends_with(b"/") {
            settled[tokens.range(token).end as usize - 1] = b'+';
            question.get_or_insert(Agreement::SkippedSlashRun);
        }
    }
    let mut breaks = Vec::new();
    for form in (0..tree.count()).map(NodeIndex).filter(|&node| tree.kind(node) == NodeKind::Form) {
        let next = tokens.significant(TokenIndex(tree.last_token(form).0 + 1));
        let start = tokens.range(next).start as usize;
        let gap = source.get(tree.byte_range(form).end as usize..start).unwrap_or_default();
        if !tree.ends_in_block(form) || gap.contains(&b'\n') {
            continue;
        }
        if !tokens.kind(next).is_keyword() {
            continue;
        }
        question.get_or_insert(Agreement::SkippedReservedAfterBlock);
        breaks.push(start);
    }
    // From the end, so that no break moves the next.
    breaks.sort_unstable();
    breaks.dedup();
    for &start in breaks.iter().rev() {
        settled.insert(start, b'\n');
    }
    question.map(|question| Settled { question, source: settled, breaks })
}
