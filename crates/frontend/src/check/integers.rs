//! Literals, conversions and operator chains, R-261, R-310, R-044, R-269. The item "integers, conversions and traps" of
//! P1a is this file's.

use super::c_interop::{is_long_double, long_double_help};
use super::characters::character_value;
use super::folding::NotFolded;
use super::names::Found;
use super::open_values::{OpenPart, is_number};
use super::operator_uses::{OperandRead, OperatorWritten};
use super::operators::operators_find;
use super::shifts::is_shift;
use super::signatures::states_no_number;
use super::uses::{GivenTypes, Scratch, Use};
use super::{BodyChecker, Db, Expression, Place, SignatureKind, Type, View, prelude_broken, type_name};
use crate::database::{self as queries, Declaration};
use crate::diagnostic::{Applicability, Code, Diagnostic, FileId, Span};
use crate::exact::{EXPONENT_MAX, FoldValue, Form, INTEGER_BITS_MAX, Number, NumberFault};
use crate::lang::{self, Integer, Scalar, StringProblem};
use crate::precedence::{FoldNode, FoldRef, Folded};
use crate::query::Target;
use crate::syntax::{NodeIndex, NodeKind};

/// The most bytes of a literal a message repeats; the source line under it shows the rest.
const LITERAL_SHOWN_MAX: usize = 48;

/// An untyped constant's value, R-261: an integer of at most 128 bits, any other number as written, a `-` before it
/// included, or a character, R-100.
#[derive(Clone, Copy)]
pub(super) enum UntypedConstant<'text> {
    Integer(Integer),
    Written(&'text str),
    Character(char),
}

/// A number literal's value in the scalar type its place gives it.
pub(super) enum LiteralValue {
    Integer(Integer),
    /// The bits of an `f32` or `f64`.
    Float(u64),
}

/// Why a literal gives its place no value. One `OfOtherKind` than its place takes has the same value in `replacement`, as
/// the place takes it.
#[derive(Clone)]
pub(super) enum LiteralError {
    /// The token is no literal of R-262, which the parser reports.
    Malformed,
    /// Its value or its kind does not fit: the code, the message and the label.
    Refused(Code, String, &'static str),
    OfOtherKind {
        message: String,
        label: &'static str,
        replacement: String,
    },
}

impl LiteralError {
    /// The diagnostic at `span`, the literal under its sign; `None` for a malformed one, which has the parser's.
    pub(super) fn diagnostic(self, span: Span) -> Option<Diagnostic> {
        match self {
            Self::Malformed => None,
            Self::Refused(code, message, label) => Some(Diagnostic::error(code, message).with_primary(span, label)),
            Self::OfOtherKind { message, label, replacement } => Some(
                Diagnostic::error(Code::TypeMismatch, message)
                    .with_primary(span, label)
                    .with_help(format!("write `{replacement}`"))
                    .with_edit(Applicability::Certain, span, replacement),
            ),
        }
    }
}

/// The exact value of a number literal as written, a `-` before it included, R-262, or its error.
pub(super) fn literal_parse(literal: &str) -> Result<Number, LiteralError> {
    let digits = literal.strip_prefix('-');
    Number::parse(digits.unwrap_or(literal).as_bytes(), digits.is_some())
        .map_err(|fault| number_refused(fault, literal, None))
}

/// `number`, written `literal`, as a value of an integer or float type, R-262, R-310, or its error.
pub(super) fn literal_value(number: &Number, literal: &str, scalar: Scalar) -> Result<LiteralValue, LiteralError> {
    let value = if scalar.is_float() {
        number.float(scalar).map(LiteralValue::Float)
    } else {
        number.integer(scalar).map(LiteralValue::Integer)
    };
    value.map_err(|fault| number_refused(fault, literal, Some(scalar)))
}

/// Whether a number type holds the value of a number, without the text of its error.
pub(super) fn number_holds(number: &Number, scalar: Scalar) -> bool {
    if scalar.is_float() { number.float(scalar).is_ok() } else { number.integer(scalar).is_ok() }
}

/// What a number literal is called where a type takes none.
pub(super) fn literal_noun(number: &Number) -> (&'static str, &'static str) {
    if number.form == Form::Integer { ("an integer literal", "an integer") } else { ("a float literal", "a float") }
}

/// The error of a number where a value of `target`, no number type, is wanted. A `char` is written as the character
/// whose scalar value the number is, R-100.
pub(super) fn number_kind_refused(db: Db<'_>, number: &Number, target: Type) -> LiteralError {
    let (noun, label) = literal_noun(number);
    let message = format!("expected `{}`, found {noun}", type_name(db, target));
    match number_character(number).filter(|_| target.is_character(db)) {
        Some(character) => {
            LiteralError::OfOtherKind { message, label, replacement: lang::character_written(character) }
        }
        None => LiteralError::Refused(Code::TypeMismatch, message, label),
    }
}

/// The character whose scalar value an integer is.
fn number_character(number: &Number) -> Option<char> {
    let value = number.integer(Scalar::U32).ok().filter(|_| number.form == Form::Integer)?;
    char::from_u32(u32::try_from(value.magnitude).ok()?)
}

fn number_refused(fault: NumberFault, literal: &str, scalar: Option<Scalar>) -> LiteralError {
    let literal = match literal.get(..LITERAL_SHOWN_MAX) {
        Some(start) if literal.len() > LITERAL_SHOWN_MAX => format!("{start}..."),
        _ => literal.to_owned(),
    };
    let scalar = scalar.map_or("", Scalar::name);
    let (message, label) = match fault {
        NumberFault::Malformed => return LiteralError::Malformed,
        NumberFault::PastBound(Form::Integer) => {
            (format!("`{literal}` passes {} bits, the most an integer literal takes", INTEGER_BITS_MAX), "too wide")
        }
        NumberFault::PastBound(_) => (
            format!("`{literal}` lies outside 2^-{EXPONENT_MAX} to 2^{EXPONENT_MAX}, the bounds of a float literal"),
            "past the bounds",
        ),
        NumberFault::OutOfRange { minimum, maximum } => {
            (format!("`{literal}` is out of the range of `{scalar}`, {minimum} to {maximum}"), "out of range")
        }
        NumberFault::Inexact { below, above } => (
            format!("`{literal}` is no value of `{scalar}`, whose nearest values are {below} and {above}"),
            "not exact",
        ),
    };
    LiteralError::Refused(Code::LiteralInvalid, message, label)
}

/// A chain's operand being folded: checked, a node not yet checked, or a literal not yet typed, R-261; or a call or an
/// operator that waits for its place to choose its functions, one of `BodyChecker::uses`, R-282; or branches that are all
/// untyped, R-061, or an operator over them, a `group` of `OpenValues`, and what they stand as.
#[derive(Clone, Copy)]
pub(super) enum Operand {
    Checked(u32),
    Node(NodeIndex),
    Literal(NodeIndex),
    /// A number with a `-` before it, which is one literal.
    Negated {
        operator: NodeIndex,
        number: NodeIndex,
    },
    /// Operators over untyped operands alone, folded into a value of `BodyChecker::untyped`.
    Folded(u32),
    Group {
        node: FoldRef,
        group: u32,
    },
    Use(u32),
}

/// The operator of its base that a distinct type has, R-033, and what it gives over that type.
pub(super) struct InheritedOperator {
    pub(super) declaration: Declaration,
    distinct: Type,
    base: Type,
    pub(super) result: Type,
}

impl<'checker> BodyChecker<'checker> {
    /// Whether a value is an untyped number or character, R-261, R-100, or a string: a literal, a name of a constant
    /// declared without a type, or operators over those, which take their place's type.
    pub(super) fn is_literal(&self, at: impl Into<FoldRef>) -> bool {
        let view = &self.view;
        let at = at.into();
        if let Folded::Syntax(node) = at.get() {
            match view.kind(node) {
                NodeKind::Number | NodeKind::Character | NodeKind::String => return true,
                NodeKind::Paren => return view.slot(node, 0).is_some_and(|inner| self.is_literal(inner)),
                NodeKind::Identifier | NodeKind::Member => return self.untyped_constant(node).is_some(),
                NodeKind::Chain if self.negated_number(node).is_some() => return true,
                NodeKind::Chain => {}
                _ => return false,
            }
        }
        matches!(self.untyped_value(at), Ok(FoldValue::Number(_)) | Err(NotFolded::Error(_)))
    }

    /// The number of a chain that is one negated literal, `-3`.
    fn negated_number(&self, chain: NodeIndex) -> Option<NodeIndex> {
        if self.view.slot(chain, 2).is_some() {
            return None;
        }
        let operator = self.view.slot(chain, 0)?;
        self.view.slot(chain, 1).filter(|&number| self.negates(operator, number))
    }

    /// Whether two nodes of a chain are a negated number, `-3`, which is one literal.
    pub(super) fn negates(&self, operator: NodeIndex, number: NodeIndex) -> bool {
        self.view.kind(operator) == NodeKind::Operator
            && self.view.token_text(operator) == "-"
            && self.view.kind(number) == NodeKind::Number
    }

    /// The value of a number token that is an integer of at most 128 bits, `None` for any other node.
    pub(super) fn integer_written(&self, at: FoldRef) -> Option<Integer> {
        let node = self.node_named(at).filter(|&node| self.view.kind(node) == NodeKind::Number)?;
        lang::integer_parse(self.view.token_bytes(node)).ok()
    }

    /// The type a literal has where nothing decides one, R-261; `None` for a node that is none, whose value has its own.
    pub(super) fn literal_default(&self, at: impl Into<FoldRef>) -> Option<Type> {
        let at = at.into();
        if let Folded::Syntax(node) = at.get() {
            match self.view.kind(node) {
                NodeKind::Boolean => return Some(Type::scalar(Scalar::B8)),
                NodeKind::String => {
                    let string = queries::language_item(self.db, "string");
                    return string.map(|string| Type::named(self.db, string));
                }
                NodeKind::Paren => return self.literal_default(self.view.slot(node, 0)?),
                _ => {}
            }
        }
        if self.integer_written(at).is_some() {
            return Some(self.integer_default);
        }
        match self.untyped_value(at).ok()? {
            FoldValue::Number(number) if number.form == Form::Integer => Some(self.integer_default),
            FoldValue::Number(_) => Some(Type::scalar(Scalar::F64)),
            FoldValue::Character(_) => self.character_type(),
            FoldValue::Boolean(_) => Some(Type::scalar(Scalar::B8)),
        }
    }

    /// `true` or `false`, which take `b1` from their place, R-115.
    pub(super) fn boolean_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        self.boolean_push(self.view.token_text(node) == "true", expected)
    }

    /// Whether a value is untyped in R-261's sense: a literal, an untyped constant, or operators over those alone, which
    /// fold, as `2 + 3` or `-(LIMIT + 1)`.
    pub(super) fn is_untyped(&self, node: NodeIndex) -> bool {
        let view = &self.view;
        match view.kind(node) {
            NodeKind::Paren => view.slot(node, 0).is_some_and(|inner| self.is_untyped(inner)),
            NodeKind::Chain => {
                let children = view.children(node);
                children.iter().all(|&child| {
                    matches!(view.kind(child), NodeKind::Operator | NodeKind::Boolean) || self.is_untyped(child)
                })
            }
            NodeKind::Switch => self.is_untyped_logic(node),
            // A string literal has its type, R-106, though a place may ask it for a `*u8`.
            NodeKind::String => false,
            _ => self.is_literal(node),
        }
    }

    /// `is_untyped` of an operand as folded: an operator's result is, over untyped operands alone.
    pub(super) fn is_fold_untyped(&self, value: FoldRef) -> bool {
        if let Folded::Syntax(node) = value.get() {
            return self.is_untyped(node);
        }
        let mut waiting = vec![value];
        while let Some(value) = waiting.pop() {
            match value.get() {
                Folded::Absent => {}
                Folded::Syntax(node) if self.is_untyped(node) => {}
                Folded::Syntax(_) => return false,
                Folded::Operator(index) => {
                    let operator = &self.folded.nodes[index as usize];
                    waiting.extend([operator.left, operator.right]);
                }
            }
        }
        true
    }

    /// Whether the `switch` is what an `and`, an `or` or a `not` over untyped booleans became: its operands are the
    /// scrutinee and the value of an arm.
    fn is_untyped_logic(&self, switch: NodeIndex) -> bool {
        let view = &self.view;
        if !view.expanded.is_some_and(|expanded| expanded.is_logic(switch)) {
            return false;
        }
        let is_operand_untyped = |node: NodeIndex| view.kind(node) == NodeKind::Boolean || self.is_untyped(node);
        let nodes = view.children(switch);
        let Some((&scrutinee, cases)) = nodes.split_first() else { return false };
        let arm_value = |&case: &NodeIndex| self.block_value(*view.children(case).last()?);
        is_operand_untyped(scrutinee) && cases.iter().all(|case| arm_value(case).is_some_and(is_operand_untyped))
    }

    /// Whether an untyped value that is no number is a comparison or a logic operator, whose result is a `b8`.
    pub(super) fn is_untyped_truth(&self, node: NodeIndex) -> bool {
        const COMPARISONS: &[&str] = &["==", "!=", "<", "<=", ">", ">="];
        let view = &self.view;
        match view.kind(node) {
            NodeKind::Paren => view.slot(node, 0).is_some_and(|inner| self.is_untyped_truth(inner)),
            NodeKind::Boolean | NodeKind::Switch => true,
            NodeKind::Chain => {
                let children = view.children(node);
                children.into_iter().any(|child| COMPARISONS.contains(&view.token_text(child)))
            }
            _ => false,
        }
    }

    /// The value of the number or character constant declared without a type that `name` or `scope.name` names, R-261;
    /// `None` for a local, a typed constant or anything else.
    pub(super) fn untyped_constant(&self, node: NodeIndex) -> Option<UntypedConstant<'checker>> {
        let (names, walk) = self.path_find(node)?;
        let Found::Declarations(named) = walk.found else { return None };
        if walk.steps.len() < names.len() {
            return None;
        }
        self.untyped_constant_of(named.first(), node)
    }

    /// The value of `constant`, which `node` names, `None` for one with a type and for what is no number and no
    /// character.
    pub(super) fn untyped_constant_of(
        &self,
        constant: Declaration,
        node: NodeIndex,
    ) -> Option<UntypedConstant<'checker>> {
        if states_no_number(self.db, constant) {
            return None;
        }
        let value = match queries::declaration_signature(self.db, constant).kind {
            SignatureKind::Integer { value, declared: None } => UntypedConstant::Integer(value),
            SignatureKind::Float { literal, declared: None } => {
                UntypedConstant::Written(queries::name_text(self.db, literal))
            }
            SignatureKind::Character(character) => UntypedConstant::Character(character),
            _ => return None,
        };
        self.seen_at(node).uses(self.view.last_token_span(node), Target::Declaration(constant));
        Some(value)
    }

    pub(super) fn untyped_constant_into(
        &mut self,
        constant: UntypedConstant<'_>,
        at: Span,
        expected: Option<Type>,
    ) -> u32 {
        match constant {
            UntypedConstant::Integer(value) => self.integer_into(value, at, expected),
            UntypedConstant::Written(literal) => self.number_into(literal, at, expected),
            UntypedConstant::Character(character) => self.character_into(character, at, expected),
        }
    }

    pub(super) fn literal_check(&mut self, at: impl Into<FoldRef>, expected: Option<Type>) -> u32 {
        let at = at.into();
        let Folded::Syntax(node) = at.get() else { return self.untyped_tree_check(at, expected) };
        let checked = self.literal_node_check(node, expected);
        self.seen_at(node).typed(|| self.view.span(node), self.type_of(checked));
        checked
    }

    fn literal_node_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let span = self.view.span(node);
        match self.view.kind(node) {
            NodeKind::Paren => match self.view.slot(node, 0) {
                Some(inner) => self.literal_check(inner, expected),
                None => self.error_expression(),
            },
            NodeKind::String => self.string_check(node, expected),
            NodeKind::Number => self.number_check(span, node, false, expected),
            NodeKind::Character => self.character_check(node, expected),
            NodeKind::Identifier | NodeKind::Member => match self.untyped_constant(node) {
                Some(constant) => self.untyped_constant_into(constant, span, expected),
                None => panic!("a literal name names a constant without a type"),
            },
            _ => match self.negated_number(node) {
                Some(number) => self.number_check(span, number, true, expected),
                None => self.untyped_tree_check(node.into(), expected),
            },
        }
    }

    /// Operators over untyped operands alone into the type their place wants, or their default, R-261.
    fn untyped_tree_check(&mut self, tree: FoldRef, expected: Option<Type>) -> u32 {
        match self.untyped_value(tree) {
            Ok(value) => self.untyped_value_check(&value, self.fold_span(tree), expected),
            Err(NotFolded::Error(error)) => self.fold_error_report(error),
            Err(
                NotFolded::HasType
                | NotFolded::ConstantInError
                | NotFolded::ConstantMissing(_)
                | NotFolded::ConstantTagged(_),
            ) => {
                panic!("a literal is untyped")
            }
        }
    }

    /// A string literal, R-106: valid UTF-8 after its escapes, a `String` of the `string` item, or `*u8` where one is
    /// wanted.
    pub(super) fn string_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let span = self.view.token_span(node);
        let start = u32::try_from(self.body.text.len()).expect("a body's text is under 4 GiB");
        if let Err(problem) = lang::string_decode_into(self.view.token_bytes(node), &mut self.body.text) {
            self.body.diagnostics.push(string_problem_error(&problem, span));
            return self.error_expression();
        }
        self.text_push(start, node, expected)
    }

    /// A string's bytes, a literal's or a constant's, into the type its place wants: a `String` or a `*u8`, R-106.
    pub(super) fn text_into(&mut self, bytes: &[u8], node: NodeIndex, expected: Option<Type>) -> u32 {
        let start = self.body.text.len() as u32;
        self.body.text.extend_from_slice(bytes);
        self.text_push(start, node, expected)
    }

    /// The bytes of the body's text from `start` on as a value of the type its place wants.
    fn text_push(&mut self, start: u32, node: NodeIndex, expected: Option<Type>) -> u32 {
        let expression = Expression::Text { start, end: self.body.text.len() as u32 };
        let byte_pointer = Type::scalar(Scalar::U8).pointer_to(self.db, false);
        if expected == Some(byte_pointer) {
            return self.push(expression, byte_pointer);
        }
        let Some(string) = queries::language_item(self.db, "string") else {
            if prelude_broken(self.db) {
                return self.error_expression();
            }
            let message = "a string literal is a `String`, and `language/core.nl` marks no `@lang(.string)`".to_owned();
            self.error(Code::LanguageItemInvalid, message, self.view.token_span(node), "a string literal");
            return self.error_expression();
        };
        let checked = self.push(expression, Type::named(self.db, string));
        if let Some(expected) = expected {
            self.coerce(checked, node, expected);
        }
        checked
    }

    /// A number literal into the type its place wants, or where it wants none `s32` for an integer and `f64` for a
    /// float, R-261, through the scalar's literal hook, R-310. `at` is the literal with its `-`, where a type or range
    /// error stands, R-143.
    pub(super) fn number_check(&mut self, at: Span, number: NodeIndex, negative: bool, expected: Option<Type>) -> u32 {
        match lang::integer_parse(self.view.token_bytes(number)) {
            Ok(value) => {
                let value = if negative { Integer::negative(value.magnitude) } else { value };
                self.integer_into(value, at, expected)
            }
            Err(_) => self.number_into(&self.view.number_text(number, negative), at, expected),
        }
    }

    pub(super) fn integer_into(&mut self, value: Integer, at: Span, expected: Option<Type>) -> u32 {
        let target = expected.unwrap_or(Type::scalar(Scalar::S32));
        if let Some(bits) = target.as_scalar().and_then(|scalar| lang::integer_as_float(scalar, value)) {
            return self.literal_push(u128::from(bits), target);
        }
        match target.as_number(self.db).filter(|scalar| scalar.is_integer()) {
            Some(scalar) => match lang::integer_literal(scalar, value) {
                Ok(bits) => self.integer_place(bits, target, at),
                Err(_) => self.number_into(&value.to_string(), at, expected),
            },
            None => self.number_into(&value.to_string(), at, expected),
        }
    }

    /// The number `literal`, a `-` before it included, into `expected` or its default, from its exact value, R-262.
    pub(super) fn number_into(&mut self, literal: &str, at: Span, expected: Option<Type>) -> u32 {
        match literal_parse(literal) {
            Ok(number) => self.number_convert(&number, literal, at, expected),
            Err(error) => {
                self.body.diagnostics.extend(error.diagnostic(at));
                self.error_expression()
            }
        }
    }

    /// An integer in the range of the integer type `target`, which the literal at `span` writes.
    pub(super) fn integer_push(&mut self, value: Integer, target: Type, span: Span) -> u32 {
        match target.as_number(self.db).map(|scalar| lang::integer_literal(scalar, value)) {
            Some(Ok(bits)) => self.integer_place(bits, target, span),
            _ => panic!("`{value}` left the range of the type it was read in"),
        }
    }

    /// A literal's bits as a value of the number type `target`.
    pub(super) fn literal_push(&mut self, bits: u128, target: Type) -> u32 {
        self.body.integers.push(bits);
        let index = (self.body.integers.len() - 1) as u32;
        let is_float = target.as_number(self.db).is_some_and(Scalar::is_float);
        let expression = if is_float { Expression::Float(index) } else { Expression::Integer(index) };
        self.push(expression, target)
    }

    /// Whether a literal's text reads as R-262's number, R-100's character or R-106's string, before any type is
    /// given it; an untyped constant's value was read at its declaration.
    pub(super) fn literal_reads(&self, at: impl Into<FoldRef>) -> bool {
        let at = at.into();
        match self.node_named(at).filter(|&node| self.view.kind(node) == NodeKind::String) {
            Some(node) => lang::string_problem(self.view.token_bytes(node)).is_none(),
            None if self.integer_written(at).is_some() => true,
            None => !matches!(self.untyped_value(at), Err(NotFolded::Error(_))),
        }
    }

    /// Whether a literal takes a type: a string `String` or `*u8` alone, R-106, a number or an untyped constant any
    /// number type that holds it, R-261, R-310, a character a `char` too, R-100.
    pub(super) fn literal_fits(&self, at: impl Into<FoldRef>, parameter: Type) -> bool {
        let at = at.into();
        if let Folded::Syntax(node) = at.get() {
            match self.view.kind(node) {
                NodeKind::String => {
                    let string = queries::language_item(self.db, "string");
                    return parameter == Type::scalar(Scalar::U8).pointer_to(self.db, false)
                        || string.is_some() && parameter.as_named(self.db) == string;
                }
                NodeKind::Paren => {
                    return self.view.slot(node, 0).is_some_and(|inner| self.literal_fits(inner, parameter));
                }
                _ => {}
            }
        }
        let scalar = parameter.as_number(self.db).filter(|scalar| !scalar.is_boolean());
        // A number written whole is read without a fold of its own.
        if let Some(value) = self.integer_written(at) {
            let Some(scalar) = scalar else { return false };
            return if scalar.is_integer() {
                lang::integer_literal(scalar, value).is_ok()
            } else {
                self.number_fits(at, scalar)
            };
        }
        match self.untyped_value(at) {
            Ok(FoldValue::Number(number)) => scalar.is_some_and(|scalar| number_holds(&number, scalar)),
            Ok(FoldValue::Character(character)) => character_value(self.db, character, parameter).is_ok(),
            Ok(FoldValue::Boolean(_)) | Err(_) => false,
        }
    }

    /// Whether a number type holds the value of an untyped number, R-261, R-262.
    pub(super) fn number_fits(&self, tree: FoldRef, scalar: Scalar) -> bool {
        let Ok(FoldValue::Number(number)) = self.untyped_value(tree) else { return false };
        number_holds(&number, scalar)
    }

    /// `T.(x)`, R-044: a literal into `T`, or a call of the one conversion `T.(_)` declared over `x`'s type, which
    /// `language/core` declares for the integers that widen into `T`; every other integer conversion is a `std/convert`
    /// call, R-031.
    pub(super) fn convert_check(&mut self, node: NodeIndex) -> u32 {
        let (Some(type_node), Some(value)) = (self.view.slot(node, 0), self.view.slot(node, 1)) else {
            return self.error_expression();
        };
        let target = self.type_read(type_node);
        if self.is_literal(value) {
            return self.literal_check(value, Some(target));
        }
        let is_boolean = |written: Type| written.as_scalar().is_some_and(Scalar::is_boolean);
        // `b8.(true)` and `b1.(true)` are the untyped boolean typed as `b8` or `b1`, R-115.
        if is_boolean(target) && self.view.kind(self.unwrapped(value)) == NodeKind::Boolean {
            return self.expression_check(value, Some(target));
        }
        // The one result of a value that waits that the target converts from is what it takes, R-282.
        let operand = self.operand_reach(Operand::Node(value));
        // Untyped numbers in branches are of the target's type as one alone is.
        // The variable of an untyped range is no number the target takes: a conversion is called over its own type, R-261.
        if let Operand::Group { node, group } = operand
            && let part = OpenPart::group(node, group)
            && !self.reads_range_variable(part.argument)
            && self.is_untyped_operand(operand)
            && self.open_default(part).is_some_and(|_| self.open_takes(part, target, true))
        {
            return self.open_value(part, Some(target));
        }
        let source = self.conversion_source(operand, target);
        let checked = self.operand_place(operand, source);
        let source = self.type_of(checked);
        if target.is_error() || source.is_error() {
            return self.error_expression();
        }
        if target.distinct_base(self.db) == Some(source) || source.distinct_base(self.db) == Some(target) {
            return self.distinct_convert(node, checked, target);
        }
        let (mut found, lost) = operators_find(self.db, "", target, source);
        if found.count == 0
            && !lost
            && let Some(read) =
                self.operand_reads(source).find(|&read| operators_find(self.db, "", target, read).0.count > 0)
        {
            self.body.converted[checked as usize] = read;
            (found, _) = operators_find(self.db, "", target, read);
        }
        let span = self.view.token_span(node);
        match (found.first, found.count) {
            (Some((declaration, _)), 1) => {
                let form = Span::new(FileId(0), self.view.span(type_node).end, self.view.span(value).start);
                self.seen_at(node).uses(form, Target::Declaration(declaration));
                self.operator_call(declaration, &[checked], form, self.view.start_after(type_node))
            }
            (None, _) if lost || found.mistaken => self.error_expression(),
            // It gives no value to convert.
            (None, _) if source.is_never(self.db) => checked,
            // Between `b1` and `b8` a value converts, R-115.
            (None, _) if source != target && is_boolean(source) && is_boolean(target) => harness::not_supported("P2"),
            (None, _) => {
                let scalars = source.as_scalar().zip(target.as_scalar());
                let is_number = |scalar: Scalar| scalar.is_integer() || scalar.is_float();
                let message = match scalars.filter(|&(from, to)| is_number(from) && is_number(to)) {
                    _ if source == target => format!(
                        "no conversion `{0}.(_)` takes `{0}`: the value is one already, and `T.(x)` calls a declared \
                         `T.(_)`",
                        self.name(target)
                    ),
                    Some((from, to)) if from.is_float() || to.is_float() => format!(
                        "`{to}.(_)` takes the number types that widen into `{to}`, and `{from}` does not; \
                         a conversion that may round or leave the range is a `std/convert` call"
                    ),
                    Some((from, to)) => format!(
                        "`{to}.(_)` takes the integer types that widen into `{to}`, and `{from}` does not; \
                         a narrowing or sign-changing conversion is a `std/convert` call"
                    ),
                    None => format!("no conversion `{}.(_)` takes `{}`", self.name(target), self.name(source)),
                };
                self.error(Code::ConversionInvalid, message, span, "converted here");
                self.error_expression()
            }
            (Some(_), count) => {
                let message = format!("{count} conversions `{}.(_)` take `{}`", self.name(target), self.name(source));
                self.error(Code::OverloadAmbiguous, message, span, "converted here");
                self.error_expression()
            }
        }
    }

    /// The one type that a value which waits may have and `target` converts from, `None` for none or several.
    fn conversion_source(&self, waiting: Operand, target: Type) -> Option<Type> {
        let converts = |&source: &Type| {
            operators_find(self.db, "", target, source).0.count > 0
                || self.operand_reads(source).any(|read| operators_find(self.db, "", target, read).0.count > 0)
        };
        let results = if let Operand::Use(waiting) = waiting {
            self.uses[waiting as usize].results()
        } else {
            let Operand::Group { group, .. } = waiting else { return None };
            self.branches_types(group)
        };
        let mut taken = results.iter().copied().filter(converts);
        taken.next().filter(|_| taken.next().is_none())
    }

    /// A value between a distinct type and its base, R-044, whose bytes are the same. Into the distinct type it converts
    /// only in the module that declares it, or in any where it is `pub distinct`.
    fn distinct_convert(&mut self, node: NodeIndex, value: u32, target: Type) -> u32 {
        let is_private = |declaration: Declaration| {
            let kind = &queries::declaration_signature(self.db, declaration).kind;
            matches!(kind, SignatureKind::Distinct { is_public: false, .. })
                && declaration.file(self.db) != self.scope.file
        };
        if target.as_named(self.db).is_some_and(is_private) {
            let message = format!(
                "a run time value converts into `{}` only in the module that declares it, which gives a function for it",
                self.name(target)
            );
            self.error(Code::ConversionInvalid, message, self.view.token_span(node), "converted here");
            return self.error_expression();
        }
        self.same_bytes_push(value, target, self.view.span(node).start)
    }

    /// `value` as a value of `target`, a distinct type for its base or the other way, whose bytes are the same, R-033.
    /// One that is the niche of `target` traps at `site`.
    pub(super) fn same_bytes_push(&mut self, value: u32, target: Type, site: u32) -> u32 {
        let value = self.niche_refuse(value, target, site);
        self.body.converted[value as usize] = target;
        let place = self.place_push(Place::Value(value), target);
        self.push(Expression::Read(place), target)
    }

    /// The operator `name` that operands of these types, or what they point to, R-283, inherit from the base of the one
    /// distinct type they stand as, R-033.
    pub(super) fn inherited_operator_find(&self, name: &str, operands: &[Type]) -> Option<InheritedOperator> {
        self.operand_stands(operands[0]).find_map(|distinct| {
            let is_shared = |&operand: &Type| self.operand_stands(operand).any(|read| read == distinct);
            let base = distinct.distinct_base(self.db).filter(|_| operands.iter().all(is_shared))?;
            let (declaration, result) = operators_find(self.db, name, base, base).0.only()?;
            let result = if result == base { distinct } else { result };
            Some(InheritedOperator { declaration, distinct, base, result })
        })
    }

    /// A call of the operator that the operands inherit, `None` where there is none: they stand as the base, and a
    /// result of the base's type is one of the distinct type.
    pub(super) fn inherited_operator_call(&mut self, written: OperatorWritten<'_>, operands: &[u32]) -> Option<u32> {
        let OperatorWritten { name, operator } = written;
        let types: Scratch<Type> = operands.iter().map(|&operand| self.type_of(operand)).collect();
        let InheritedOperator { declaration, distinct, base, .. } = self.inherited_operator_find(name, &types)?;
        let mut read: Scratch<u32> = Scratch::new();
        for &operand in operands {
            let is_value = self.type_of(operand) == distinct;
            let value = if is_value { operand } else { self.pointee_of(operand, operator) };
            self.body.converted[value as usize] = base;
            read.push(value);
        }
        let span = self.view.token_span(operator);
        self.seen_at(operator).uses(span, Target::Declaration(declaration));
        let result = self.operator_call(declaration, &read, span, self.view.start(operator));
        if self.type_of(result) != base {
            return Some(result);
        }
        Some(self.same_bytes_push(result, distinct, self.view.start(operator)))
    }

    /// An operator chain, R-269, by the tree the precedence stage folded it into. One that did not fold has its error
    /// there and no value here, and its operands are checked alone, so their own mistakes are reported.
    pub(super) fn chain_check(&mut self, chain: NodeIndex, expected: Option<Type>) -> u32 {
        let operand = self.chain_operand(chain, expected);
        let Some(root) = self.folded.root(chain) else { return self.operand_place(operand, expected) };
        self.chain_operand_check(operand, root, expected)
    }

    /// The operand an operator chain is before its place gives it a type.
    pub(super) fn chain_operand(&mut self, chain: NodeIndex, expected: Option<Type>) -> Operand {
        let Some(root) = self.folded.root(chain) else {
            let mut symbol = "";
            for child in self.view.children(chain) {
                if self.view.kind(child) == NodeKind::Operator {
                    symbol = self.view.token_text(child);
                    continue;
                }
                match symbol {
                    // A pattern, R-276.
                    "is" => {}
                    "|>" => self.step_check(child),
                    _ => self.operand_alone(self.operand_of(child)),
                }
            }
            return Operand::Checked(self.error_expression());
        };
        self.fold_operand(root, expected)
    }

    /// An operand with none beside it: an untyped one takes the type its place wants.
    pub(super) fn operand_place(&mut self, operand: Operand, expected: Option<Type>) -> u32 {
        match operand {
            Operand::Literal(node) => self.literal_check(node, expected),
            Operand::Negated { operator, number } => self.negated_check(operator, number, expected),
            Operand::Folded(folded) => self.folded_operand_check(folded, expected),
            Operand::Group { node, group } => self.open_value(OpenPart::group(node, group), expected),
            Operand::Use(waiting) => self.use_decide(waiting, expected),
            Operand::Checked(_) | Operand::Node(_) => self.operand_value(operand, None),
        }
    }

    /// A tree of a folded chain, the whole of it or what stands after its `=`, checked as `expression_check` does.
    pub(super) fn fold_check(&mut self, root: FoldRef, expected: Option<Type>) -> u32 {
        let operand = self.fold_waiting_check(root, expected);
        let checked = self.operand_place(operand, expected);
        if matches!(operand, Operand::Checked(_)) {
            return checked;
        }
        self.value_place(checked, self.fold_span(root), expected)
    }

    /// `fold_check` of a tree whose root may wait for its place, R-282, and is then no value yet; every other operand
    /// is checked.
    pub(super) fn fold_waiting_check(&mut self, root: FoldRef, expected: Option<Type>) -> Operand {
        let checked = match self.fold_operand(root, expected) {
            operand @ Operand::Use(_) => return operand,
            // Without a type wanted it waits for its parameter's, R-116.
            operand @ Operand::Group { .. } if expected.is_none() => return operand,
            Operand::Node(node) | Operand::Literal(node) => return self.waiting_check(node, expected),
            Operand::Checked(checked) => self.value_place(checked, self.fold_span(root), expected),
            operand @ (Operand::Negated { .. } | Operand::Folded(_) | Operand::Group { .. }) => {
                self.chain_operand_check(operand, root, expected)
            }
        };
        Operand::Checked(checked)
    }

    /// `expression_check` of a value that may wait for its place: a call or a chain of operators whose functions its
    /// arguments leave open, R-282, or a shift of an untyped number where no type is wanted, R-116.
    pub(super) fn waiting_check(&mut self, node: NodeIndex, expected: Option<Type>) -> Operand {
        let Some(inner) = self.node_named(node.into()) else { return Operand::Checked(self.error_expression()) };
        // A template's operand has the type its parameter declares, R-272.
        let has_declared_type =
            expected.is_none() && [node, inner].into_iter().any(|node| self.operand_type(node).is_some());
        let kind = self.view.kind(inner);
        let operand = if kind == NodeKind::Call && !has_declared_type && !self.takes_its_type(inner) {
            self.call_operand(inner, expected)
        } else if kind == NodeKind::Chain && !has_declared_type {
            self.chain_operand(inner, expected)
        } else if kind == NodeKind::Form && !has_declared_type && !self.view.is_incomplete() {
            self.form_operand(inner)
        } else if !has_declared_type && self.members_from_index(inner).is_some() {
            self.member_waiting(inner)
        } else {
            return Operand::Checked(self.expression_check(node, expected));
        };
        if let Operand::Use(waiting) = operand {
            self.uses[waiting as usize].node = Some(inner);
            return operand;
        }
        if expected.is_none() && matches!(operand, Operand::Group { .. }) {
            return operand;
        }
        let checked = match self.folded.root(inner).filter(|_| self.view.kind(inner) == NodeKind::Chain) {
            Some(root) => self.chain_operand_check(operand, root, expected),
            None => self.operand_place(operand, expected),
        };
        let span = self.view.span(inner);
        self.seen_at(inner).typed(|| span, self.type_of(checked));
        Operand::Checked(self.value_place(checked, span, expected))
    }

    /// What a tree of a folded chain came to: a number takes its type from its place, from the
    /// payload of an `@implicit` variant too, R-120, and any other operand has its own.
    fn chain_operand_check(&mut self, operand: Operand, root: FoldRef, expected: Option<Type>) -> u32 {
        let is_folded = |folded: u32| matches!(self.untyped[folded as usize].value, FoldValue::Number(_));
        let is_number = matches!(operand, Operand::Negated { .. })
            || matches!(operand, Operand::Folded(folded) if is_folded(folded));
        let plan = expected.filter(|_| is_number).map(|expected| self.number_wrap_plan(root, expected));
        let built_type = plan.as_ref().map_or(expected, |plan| Some(plan.built_type));
        let checked = self.operand_place(operand, built_type);
        if let Some(plan) = plan {
            self.wrap_plan_apply(checked, &plan);
        }
        checked
    }

    /// The number after a `-`, one literal with it.
    fn negated_check(&mut self, operator: NodeIndex, number: NodeIndex, expected: Option<Type>) -> u32 {
        self.number_check(self.view.span(operator).joined(self.view.span(number)), number, true, expected)
    }

    /// The bytes a tree of a folded chain spans.
    pub(super) fn fold_span(&self, root: FoldRef) -> Span {
        let edges = self.folded.edges(root);
        edges.map_or(Span::new(FileId(0), 0, 0), |[first, last]| self.view.span(first).joined(self.view.span(last)))
    }

    /// Checks a tree's operators, each after its operands, without recursion, since a chain has any length; `expected`
    /// is what the place of the whole wants, which a range may take its type from.
    pub(super) fn fold_operand(&mut self, root: FoldRef, expected: Option<Type>) -> Operand {
        let last = match root.get() {
            Folded::Operator(last) => last,
            Folded::Syntax(node) => return self.operand_of(node),
            Folded::Absent => panic!("a folded operator has each operand its fixity takes"),
        };
        let folded = self.folded;
        let nodes = folded.tree_nodes(last);
        let first = nodes.start;
        // The operators of ranges are nya over any type that adds, chosen by their names, R-278, and check their own
        // sides, as a comparison of types does, whose trees then have no operand here.
        let takes_sides = |index: usize| {
            let node = folded.nodes[index];
            matches!(self.view.token_text(node.operator), ".." | "..=") || self.compared_types(node).is_some()
        };
        let mut sides: Scratch<u32> = Scratch::new();
        sides.resize(nodes.len(), 0);
        for index in nodes.clone().filter(|&index| takes_sides(index)) {
            sides[folded.tree_nodes(index as u32).start - first..index - first].fill(1);
        }
        let reported = self.body.diagnostics.len();
        let is_assignment = self.assigns(folded.nodes[last as usize].operator);
        let mut operands: Scratch<Option<Operand>> = Scratch::new();
        for index in nodes {
            let node = folded.nodes[index];
            if sides[index - first] != 0 {
                operands.push(None);
                continue;
            }
            let symbol = self.view.token_text(node.operator);
            if matches!(symbol, ".." | "..=") {
                let expected = expected.filter(|_| index == last as usize);
                operands.push(Some(Operand::Checked(self.range_operator_check(node, symbol, expected))));
                continue;
            }
            if let Some(types) = self.compared_types(node) {
                operands.push(Some(Operand::Checked(self.types_compare(types, symbol))));
                continue;
            }
            let [left, right] = [node.left, node.right].map(|side| match side.get() {
                Folded::Absent => None,
                Folded::Syntax(operand) => Some(self.operand_of(operand)),
                Folded::Operator(index) => operands[index as usize - first],
            });
            // A word left as written is the expansion's error.
            let is_reported =
                self.view.is_incomplete() && symbol.starts_with(|first: char| first.is_ascii_alphabetic());
            // The expansion leaves these before an `=`, which is the error below.
            let is_assigned_condition = is_assignment && matches!(symbol, "and" | "or" | "not");
            operands.push(Some(match (left, right) {
                _ if is_reported => Operand::Checked(self.error_expression()),
                _ if is_assigned_condition => {
                    left.into_iter().chain(right).for_each(|operand| self.operand_alone(operand));
                    Operand::Checked(self.error_expression())
                }
                // The expansion reported the `let` of `a and let b := c = d`, which is no whole condition, R-276.
                (Some(Operand::Node(place)), Some(value))
                    if self.assigns(node.operator) && self.view.kind(place) == NodeKind::LetOperand =>
                {
                    self.operand_alone(value);
                    Operand::Checked(self.error_expression())
                }
                (Some(place), Some(value)) if self.assigns(node.operator) => {
                    self.operand_alone(place);
                    self.assigned_value_alone(value, node.operator, reported);
                    Operand::Checked(self.assigned_operand_refuse(node, expected))
                }
                // `language/core` writes these two as templates, and the right side of neither is a value.
                (Some(value), Some(_)) if symbol == "is" => {
                    self.operand_alone(value);
                    Operand::Checked(self.value_waits("P6"))
                }
                (Some(value), Some(step)) if symbol == "|>" => {
                    self.operand_alone(value);
                    if let Operand::Node(step) | Operand::Literal(step) = step {
                        self.step_check(step);
                    }
                    Operand::Checked(self.value_waits("P6"))
                }
                (Some(left), Some(right)) => {
                    let root = FoldRef::operator(index);
                    self.binary_operator_operand(left, right, symbol, node.operator, root)
                }
                (None, Some(operand)) => self.prefix_check(node, operand, FoldRef::operator(index)),
                (Some(operand), None) => {
                    let operand = self.operand_reach(operand);
                    let read = OperandRead { operand, side: node.left };
                    match self.postfix_symbol_operand(read, OperatorWritten { name: symbol, operator: node.operator }) {
                        Some(chosen) => chosen,
                        None => {
                            let start = self.body.expressions.len() as u32;
                            let checked = self.operand_value(operand, None);
                            let mut receiver = self.operand_receiver(checked, node.left, node.operator);
                            receiver.reached = [start, self.body.expressions.len() as u32];
                            Operand::Checked(self.postfix_operator_call(receiver, node.operator))
                        }
                    }
                }
                (None, None) => panic!("a folded operator without operands is `..`, a range"),
            }));
        }
        operands.pop().flatten().expect("a tree ends in its root")
    }

    /// Checks the value side of an assignment where a form wants a value. In `if count = 19 and is_ready {` the `and`
    /// belongs to that side, but `==` binds tighter, so that `19` is no condition is no mistake of its own. The chain's
    /// diagnostics start at `reported`.
    fn assigned_value_alone(&mut self, value: Operand, operator: NodeIndex, reported: usize) {
        self.operand_alone(value);
        let start = self.view.written_start_after(operator);
        let own = self.body.diagnostics.split_off(reported);
        let is_of_first_operand = |found: &Diagnostic| {
            found.code == Code::TypeMismatch && found.primary().map(|label| label.span.start) == start
        };
        self.body.diagnostics.extend(own.into_iter().filter(|found| !is_of_first_operand(found)));
    }

    /// The error of a form's operand that assigns, `if x = 2 {`, which the parser takes for the forms that want one,
    /// R-269. `==` is the certain fix where the operand is a condition of two plain sides, since an operator beside it
    /// may need parentheses.
    fn assigned_operand_refuse(&mut self, assignment: FoldNode, expected: Option<Type>) -> u32 {
        let operator = self.view.token_span(assignment.operator);
        let is_condition = expected == Some(Type::scalar(Scalar::B8));
        // An `and` stands here as what its template wrote.
        let is_plain = |side: FoldRef| matches!(side.get(), Folded::Syntax(node) if self.view.is_written(node));
        let is_certain = is_condition && is_plain(assignment.left) && is_plain(assignment.right);
        let applicability = if is_certain { Applicability::Certain } else { Applicability::Suggested };
        let message = match is_condition {
            true => "`=` assigns and has no value, and a condition is a `b8`",
            false => "`=` assigns and has no value, and one goes here",
        };
        let error = Diagnostic::error(Code::UnexpectedToken, message)
            .with_primary(operator, "an assignment")
            .with_help("compare with `==`")
            .with_edit(applicability, operator, "==");
        self.body.diagnostics.push(error);
        self.error_expression()
    }

    /// `left symbol right`, the tree `root`, as an operand of the next operator: folded where both are untyped, R-261,
    /// waiting for a type where neither has one, R-116, and otherwise checked.
    fn binary_operator_operand(
        &mut self,
        left: Operand,
        right: Operand,
        symbol: &str,
        operator: NodeIndex,
        root: FoldRef,
    ) -> Operand {
        if let Some(folded) = self.binary_operands_fold(symbol, [left, right], operator, root) {
            return folded;
        }
        let Folded::Operator(index) = root.get() else { panic!("an operator's tree is one") };
        let folded = self.folded.nodes[index as usize];
        let mut read = [(left, folded.left), (right, folded.right)]
            .map(|(operand, side)| OperandRead { operand: self.operand_reach(operand), side });
        self.range_operand_close(&mut read, symbol);
        let written = OperatorWritten { name: symbol, operator };
        let open = self.untyped_operator_open(&read, root, written);
        open.unwrap_or_else(|| self.binary_symbol_operand(read, written))
    }

    /// `start..end`, `start..=end`, `start..` or `..end`: a call of the operator of its form, R-278.
    fn range_operator_check(&mut self, node: FoldNode, symbol: &str, expected: Option<Type>) -> u32 {
        let sides: Vec<FoldRef> =
            [node.left, node.right].into_iter().filter(|side| side.get() != Folded::Absent).collect();
        let [before, after] = [node.left, node.right].map(|side| if side.get() == Folded::Absent { "" } else { "_" });
        self.operator_name_call(&format!("{before}{symbol}{after}"), &sides, node.operator, expected)
    }

    /// An operand of a chain that folds to no value, checked alone so its own mistakes are reported once.
    pub(super) fn operand_alone(&mut self, operand: Operand) {
        match operand {
            Operand::Literal(_) | Operand::Negated { .. } | Operand::Group { .. } => {
                self.operand_place(operand, Some(Type::ERROR));
            }
            // An operator that does not fold has its error already.
            Operand::Folded(_) | Operand::Checked(_) => {}
            Operand::Use(waiting) => {
                self.use_decide(waiting, None);
            }
            Operand::Node(node) => {
                self.expression_check(node, Some(Type::ERROR));
            }
        }
    }

    pub(super) fn operand_of(&self, node: NodeIndex) -> Operand {
        let mut inner = node;
        while let (NodeKind::Paren, Some(within)) = (self.view.kind(inner), self.view.slot(inner, 0)) {
            inner = within;
        }
        if self.is_literal(node) && self.view.kind(inner) != NodeKind::String {
            Operand::Literal(node)
        } else {
            Operand::Node(node)
        }
    }

    /// Whether an operand is untyped, R-261: a literal, such branches, or an operator over untyped operands alone.
    pub(super) fn is_untyped_operand(&self, operand: Operand) -> bool {
        matches!(operand, Operand::Literal(_) | Operand::Negated { .. } | Operand::Folded(_))
            || matches!(operand, Operand::Group { group, .. } if self.branches_types(group).is_empty())
    }

    /// The two types that `T == void` or `T != *u32` compares, each as `written_type_nodes` gives it, R-160; `None` for
    /// any other operator and for values.
    fn compared_types(&self, node: FoldNode) -> Option<[Vec<NodeIndex>; 2]> {
        if !matches!(self.view.token_text(node.operator), "==" | "!=") {
            return None;
        }
        Some([self.written_type_nodes(node.left)?, self.written_type_nodes(node.right)?])
    }

    /// A type written as an operand: the operators before it, `*` and `?`, and the type behind them, last.
    fn written_type_nodes(&self, side: FoldRef) -> Option<Vec<NodeIndex>> {
        let mut nodes = Vec::new();
        let mut side = side;
        while let Folded::Operator(index) = side.get() {
            let prefix = self.folded.nodes[index as usize];
            let is_prefix = prefix.left.get() == Folded::Absent;
            let symbols = self.view.token_text(prefix.operator);
            if !is_prefix || !symbols.bytes().all(|symbol| b"*?".contains(&symbol)) {
                return None;
            }
            nodes.push(prefix.operator);
            side = prefix.right;
        }
        let Folded::Syntax(mut written) = side.get() else { return None };
        while let (NodeKind::Paren, Some(within)) = (self.view.kind(written), self.view.slot(written, 0)) {
            written = within;
        }
        nodes.push(written);
        self.names_type(written).then_some(nodes)
    }

    /// Whether two written types are one, known where the instance is.
    fn types_compare(&mut self, types: [Vec<NodeIndex>; 2], symbol: &str) -> u32 {
        let [left, right] = types.map(|nodes| match nodes[..] {
            [written] => self.type_read(written),
            _ => self.type_read_by(nodes[0], |reader| reader.prefixed_type_read(&nodes)),
        });
        if left.is_error() || right.is_error() {
            return self.value_unknown(Type::scalar(Scalar::B8));
        }
        let holds = (left == right) == (symbol == "==");
        self.push(Expression::Boolean(holds), Type::scalar(Scalar::B8))
    }

    /// `left symbol right` through the one operator declaration over the operands' types, `symbol` also the one before
    /// the `=` of a compound assignment, R-116: a literal takes the other operand's type, but a shift's left one, and
    /// both their defaults when both are literals, R-261.
    pub(super) fn binary_symbol_check(
        &mut self,
        left: Operand,
        right: Operand,
        symbol: &str,
        operator: NodeIndex,
    ) -> u32 {
        let takes_type = |operand| {
            self.is_untyped_operand(operand) || matches!(operand, Operand::Node(node) if self.takes_its_type(node))
        };
        let is_group = |operand| matches!(operand, Operand::Group { .. });
        let is_literal = [left, right].iter().all(|&operand| self.is_untyped_operand(operand) && !is_group(operand));
        let (left, right) = if takes_type(left) && !takes_type(right) && !is_shift(symbol) {
            let right = self.operand_value(right, None);
            let left = self.operand_value(left, Some(self.type_of(right)));
            (left, right)
        } else {
            let left = self.operand_value(left, None);
            let right = self.operand_value(right, Some(self.type_of(left)));
            (left, right)
        };
        // An operator that does not fold is chosen among the overloads its floats fit, R-186's.
        if is_literal && (self.type_of(left).is_float() || self.type_of(right).is_float()) {
            harness::not_supported("P2");
        }
        self.binary_values_check(left, right, symbol, operator)
    }

    /// `left symbol right` over operands that have their types.
    pub(super) fn binary_values_check(&mut self, left: u32, right: u32, symbol: &str, operator: NodeIndex) -> u32 {
        let (mut left_type, mut right_type) = (self.type_of(left), self.type_of(right));
        if left_type.is_error() || right_type.is_error() {
            return self.error_expression();
        }
        if left_type.is_never(self.db) || right_type.is_never(self.db) {
            return self.ended_value(&[left, right]);
        }
        if is_shift(symbol) {
            return self.shift_check([left, right], symbol, operator);
        }
        if let Some(checked) = self.lanes_operator(symbol, [left, right], operator) {
            return checked;
        }
        // Two variables of untyped ranges, each of its own type, join as operands of known types do, R-031.
        if left_type.widens_to(right_type) {
            self.body.converted[left as usize] = right_type;
            left_type = right_type;
        } else if right_type.widens_to(left_type) {
            self.body.converted[right as usize] = left_type;
            right_type = left_type;
        }
        let (mut found, lost) = self.operators_seen(symbol, left_type, right_type);
        if found.count == 0
            && !lost
            && let Some(checked) = self.enum_comparison_check(symbol, [left, right], self.view.start(operator))
        {
            return checked;
        }
        let is_pointed = [left_type, right_type].iter().any(|written| written.pointee(self.db).is_some());
        let reads = match found.count {
            0 if is_pointed && !lost => self.operands_read(symbol, left_type, right_type),
            _ => Vec::new(),
        };
        let written = OperatorWritten { name: symbol, operator };
        if found.count == 0
            && reads.is_empty()
            && let Some(checked) = self.inherited_operator_call(written, &[left, right])
        {
            return checked;
        }
        // The choice among several is R-282's.
        if reads.len() > 1 {
            return self.value_waits("P2");
        }
        if let [(left_read, right_read)] = reads[..] {
            self.body.converted[left as usize] = left_read;
            self.body.converted[right as usize] = right_read;
            (left_type, right_type) = (left_read, right_read);
            (found, _) = self.operators_seen(symbol, left_type, right_type);
        } else if found.count == 0 {
            let mut pairs = self.operand_pairs(left_type, right_type).into_iter();
            found.mistaken = pairs.any(|(left, right)| self.operators_seen(symbol, left, right).0.mistaken);
        }
        let span = self.view.token_span(operator);
        match (found.first, found.count) {
            (Some((declaration, _)), 1) => {
                self.seen_at(operator).uses(span, Target::Declaration(declaration));
                self.operator_call(declaration, &[left, right], span, self.view.start(operator))
            }
            (None, _) if lost || found.mistaken => self.error_expression(),
            (None, _) if let Some(phase) = self.comparison_phase(symbol, left_type, right_type) => {
                harness::not_supported(phase)
            }
            (None, _) => {
                let refused = self.operator_lacked(symbol, &[left_type, right_type], operator);
                self.range_type_help(left, right_type);
                self.range_type_help(right, left_type);
                refused
            }
            (Some(_), count) => {
                let message = format!("{count} operators `{symbol}` take these operands");
                self.error(Code::OverloadAmbiguous, message, span, "this operator");
                self.error_expression()
            }
        }
    }

    /// The phase that brings a comparison of two values of one declared type, `None` for a mistake: a `String`
    /// orders in P3, R-110, and P6 induces `==` and `!=` over a struct and a union part by part, R-237.
    fn comparison_phase(&self, symbol: &str, left: Type, right: Type) -> Option<&'static str> {
        let is_equality = matches!(symbol, "==" | "!=");
        if !is_equality && !matches!(symbol, "<" | "<=" | ">" | ">=") {
            return None;
        }
        // C's `long double` never has one, R-304: its bytes compare no numbers.
        if is_long_double(self.db, left) || is_long_double(self.db, right) {
            return None;
        }
        let string = queries::language_item(self.db, "string");
        let same = self.operand_pairs(left, right).into_iter().filter(|(left, right)| left == right);
        same.filter_map(|(written, _)| written.as_named(self.db)).find_map(|declaration| {
            if string == Some(declaration) {
                return Some("P3");
            }
            let kind = &queries::declaration_signature(self.db, declaration).kind;
            (is_equality && matches!(kind, SignatureKind::Struct(_) | SignatureKind::Union(_))).then_some("P6")
        })
    }

    /// Reports an operator that values of its operands' types lack, with what to write where they are numbers or have
    /// lanes of them, R-116, R-045. The `name` of a prefix operator is its symbol and `_`.
    pub(super) fn operator_lacked(&mut self, name: &str, operands: &[Type], operator: NodeIndex) -> u32 {
        let instead = |operand: &Type| {
            let read = self.pointee_or_self(*operand);
            let lanes = read.as_lanes(self.db);
            let scalar = lanes.map(|lanes| lanes.lane).or(read.as_number(self.db));
            let is_one = || operands.iter().all(|&operand| self.pointee_or_self(operand) == read);
            let is_compared = lanes.is_some_and(|lanes| !lanes.is_matrix()) && is_one();
            scalar.map_or("", |scalar| operator_instead(name, scalar, is_compared))
        };
        let agreed = instead(&operands[0]);
        let agreed = if operands.iter().all(|operand| instead(operand) == agreed) { agreed } else { "" };
        let names: Vec<String> = operands.iter().map(|&operand| format!("`{}`", self.name(operand))).collect();
        let message = format!("no operator `{}` takes {}{agreed}", name.trim_end_matches('_'), names.join(" and "));
        let span = self.view.token_span(operator);
        let mut error = Diagnostic::error(Code::OperatorUnknown, message).with_primary(span, "this operator");
        if operands.iter().any(|operand| operand.is_optional_pointer(self.db)) {
            error = error.with_help("test a pointer that may be absent by pattern, `case .none`");
        }
        self.body.diagnostics.push(long_double_help(self.db, error, operands));
        self.error_expression()
    }

    /// The phase that brings the language's own operator over some types that the operands of a use may have, `None`
    /// where a use that no candidate takes is a mistake.
    pub(super) fn operator_phase(&self, checked: &Use, given: &GivenTypes) -> Option<&'static str> {
        if !checked.form.is_operator() {
            return None;
        }
        let symbol = checked.name.trim_matches('_');
        if given.len() != 2 {
            return None;
        }
        let beside = |left| given[1].iter().find_map(|&right| self.comparison_phase(symbol, left, right));
        given[0].iter().find_map(|&left| beside(left))
    }

    /// What an operand of a pointer type may also stand as, R-283: its pointee, and `*T` for a `*mut T`.
    pub(super) fn operand_reads(&self, written: Type) -> impl Iterator<Item = Type> + use<> {
        let pointee = written.pointee(self.db);
        let narrowed = pointee.filter(|(_, mutable)| *mutable).map(|(pointee, _)| pointee.pointer_to(self.db, false));
        pointee.map(|(pointee, _)| pointee).into_iter().chain(narrowed)
    }

    /// The types two operands may stand as, their own first, each pointer also as what `operand_reads` gives.
    pub(super) fn operand_pairs(&self, left: Type, right: Type) -> Vec<(Type, Type)> {
        let rights: Vec<Type> = [right].into_iter().chain(self.operand_reads(right)).collect();
        let lefts = [left].into_iter().chain(self.operand_reads(left));
        lefts.flat_map(|left| rights.iter().map(move |&right| (left, right))).collect()
    }

    /// The types an operator takes two operands as once a pointer among them is read or passes as a reading one,
    /// R-283.
    fn operands_read(&self, symbol: &str, left: Type, right: Type) -> Vec<(Type, Type)> {
        let mut pairs = self.operand_pairs(left, right);
        pairs.retain(|&(left, right)| self.operators_seen(symbol, left, right).0.count > 0);
        pairs
    }

    /// Whether an untyped operand takes the type of the value beside it, R-261: any number type, and `char` when the
    /// operand is a character, R-100.
    fn takes_type_beside(&self, operand: Operand, beside: Type) -> bool {
        if beside.is_character(self.db) {
            return matches!(self.operand_untyped_value(operand), Ok(FoldValue::Character(_)));
        }
        is_number(self.db, beside)
    }

    /// An operand checked: a literal into the number type the other operand has, itself or read through a pointer,
    /// R-283, its default without one, R-261.
    pub(super) fn operand_value(&mut self, operand: Operand, other: Option<Type>) -> u32 {
        // Beside an operand in error nothing gives a type, and that error is the one.
        let error = other.filter(|other| other.is_error());
        let lanes_type = error.or(other.and_then(|other| self.lanes_operand_type(operand, other)));
        match operand {
            Operand::Checked(checked) => checked,
            Operand::Use(waiting) => self.use_decide(waiting, None),
            Operand::Node(node) if self.view.kind(node) == NodeKind::Literal && self.takes_its_type(node) => {
                self.expression_check(node, lanes_type)
            }
            // `.none` beside a `?*T` takes its type, over which no operator is declared, R-110: the choice says so.
            Operand::Node(node)
                if self.takes_its_type(node) && other.is_some_and(|other| other.is_optional_pointer(self.db)) =>
            {
                self.expression_check(node, other)
            }
            // `.north` beside an enum's value takes that enum.
            Operand::Node(node)
                if self.takes_its_type(node)
                    && let Some(enumeration) = other.and_then(|other| self.enum_of_value(other)) =>
            {
                self.expression_check(node, Some(enumeration.written))
            }
            // `.less` beside a value takes that value's type, whose `==` the shapes of P6 induce, R-237. What it holds
            // is checked alone.
            Operand::Node(node) if self.takes_its_type(node) => {
                let checked = self.expression_check(node, other.map(|_| Type::ERROR));
                if other.is_none_or(|other| self.is_type_in_error(other)) { checked } else { self.value_waits("P6") }
            }
            Operand::Node(node) => self.expression_check(node, None),
            Operand::Literal(_) | Operand::Negated { .. } | Operand::Folded(_) | Operand::Group { .. } => {
                let read = other.map(|other| other.pointee(self.db).map_or(other, |(pointee, _)| pointee));
                let read = lanes_type.or(read);
                // Beside an error a literal takes the error, silent but for its own text, and never `s32`, R-380.
                let into = read.filter(|&read| read.is_error() || self.takes_type_beside(operand, read));
                match operand {
                    Operand::Negated { operator, number } => self.negated_check(operator, number, into),
                    Operand::Folded(folded) => {
                        let is_boolean = matches!(self.untyped[folded as usize].value, FoldValue::Boolean(_));
                        let truth = read.filter(|read| read.as_scalar().is_some_and(Scalar::is_boolean));
                        self.folded_operand_check(folded, if is_boolean { truth } else { into })
                    }
                    Operand::Literal(node) => self.literal_check(node, into),
                    Operand::Group { node, group } => {
                        let part = OpenPart::group(node, group);
                        let is_of_numbers = self.is_open_number(part, self.open_default(part))
                            && !self.reads_range_variable(part.argument);
                        let taken = read.filter(|&read| self.open_passes(part, read, false).is_some());
                        self.open_value(part, if is_of_numbers { into } else { taken })
                    }
                    _ => panic!("the arm takes literals alone"),
                }
            }
        }
    }
}

/// What to write for an operator that a number, or a vector of it, is left without, a clause for the error. Two vectors
/// of one type are `is_compared` by a call.
fn operator_instead(name: &str, scalar: Scalar, is_compared: bool) -> &'static str {
    match name {
        "<" | "<=" | ">" | ">=" if is_compared => "; lanes are compared by a named call, `math.lanes_less(a, b)`",
        "/" if scalar.is_signed() => "; name its rounding, `math.div_truncate`, `math.div_floor` or `math.div_euclid`",
        "%" if scalar.is_signed() => "; name its rounding, `math.rem_truncate`, `math.rem_floor` or `math.rem_euclid`",
        "&" | "|" | "^" | "~_" if scalar.is_signed() => "; a signed integer's bits are the unsigned `math.bits(x)`",
        "-_" if scalar.is_integer() && !scalar.is_signed() => "; no unsigned integer is negative, and `0 -% x` wraps",
        _ => "",
    }
}

/// The number of a value that is one, parentheses around it unwrapped, and whether a `-` stands before it.
pub(super) fn number_literal(view: &View<'_>, node: NodeIndex) -> Option<(bool, NodeIndex)> {
    match view.kind(node) {
        NodeKind::Number => Some((false, node)),
        NodeKind::Paren => number_literal(view, view.slot(node, 0)?),
        NodeKind::Chain => match view.children(node).as_slice() {
            &[operator, number]
                if view.kind(operator) == NodeKind::Operator
                    && view.token_text(operator) == "-"
                    && view.kind(number) == NodeKind::Number =>
            {
                Some((true, number))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The error of a string literal at `span`, R-106, where it goes wrong.
pub(super) fn string_problem_error(problem: &StringProblem, span: Span) -> Diagnostic {
    let (offset, length, message) = match *problem {
        StringProblem::UnknownEscape(offset, length) => (
            offset,
            length,
            "no such escape, the escapes are `\\n`, `\\t`, `\\0`, `\\\\`, `\\\"`, `\\'`, `\\u{...}` and a `\\` that ends \
             its line",
        ),
        StringProblem::InvalidScalar(offset, length) => (offset, length, "`\\u{...}` takes a Unicode scalar value"),
        StringProblem::BlankBeforeLineEnd(offset, _) => {
            (offset, 1, "a `\\` joins two lines only as the last of its own")
        }
        StringProblem::InvalidUtf8(offset) => (offset, 1, "a string literal is valid UTF-8"),
    };
    let start = span.start + offset;
    let error = Diagnostic::error(Code::LiteralInvalid, message.to_owned())
        .with_primary(Span::new(FileId(0), start, start + length), "here");
    let StringProblem::BlankBeforeLineEnd(_, blanks) = *problem else { return error };
    let blanks = Span::new(FileId(0), start + 1, start + 1 + blanks);
    error.with_help("delete the blanks behind it".to_owned()).with_edit(Applicability::Certain, blanks, "")
}
