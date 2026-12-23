//! Literals, conversions and operator chains, R-261, R-310, R-044, R-269. The item "integers, conversions and traps" of
//! P1a is this file's.

use super::calls::Receiver;
use super::names::Found;
use super::operators::operators_find;
use super::union_conversions::UntypedValue;
use super::{BodyChecker, Expression, SignatureKind, Type, View, prelude_broken};
use crate::database as queries;
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::exact::{EXPONENT_MAX, Form, INTEGER_BITS_MAX, Number, NumberFault};
use crate::lang::{self, Integer, Scalar, StringProblem};
use crate::precedence::{FoldNode, FoldRef, Folded};
use crate::query::Target;
use crate::syntax::{NodeIndex, NodeKind};

/// The most bytes of a literal a message repeats; the source line under it shows the rest.
const LITERAL_SHOWN_MAX: usize = 48;

/// An untyped number constant's value, R-261: an integer of at most 128 bits, or any other literal as written, a `-`
/// before it included.
#[derive(Clone, Copy)]
pub(super) enum UntypedNumber<'text> {
    Integer(Integer),
    Written(&'text str),
}

/// A number literal's value in the scalar type its place gives it.
pub(super) enum LiteralValue {
    Integer(Integer),
    /// The bits of an `f32` or `f64`.
    Float(u64),
}

/// Why a literal gives its place no value.
pub(super) enum LiteralError {
    /// The token is no literal of R-262, which the parser reports.
    Malformed,
    /// Its value or its kind does not fit: the code, the message and the label.
    Refused(Code, String, &'static str),
}

impl LiteralError {
    /// The diagnostic at `span`, the literal under its sign; `None` for a malformed one, which has the parser's.
    pub(super) fn diagnostic(self, span: Span) -> Option<Diagnostic> {
        match self {
            Self::Malformed => None,
            Self::Refused(code, message, label) => Some(Diagnostic::error(code, message).with_primary(span, label)),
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

/// What a number literal is called where a type takes none.
pub(super) fn literal_noun(number: &Number) -> (&'static str, &'static str) {
    if number.form == Form::Integer { ("an integer literal", "an integer") } else { ("a float literal", "a float") }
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

/// A chain's operand being folded: checked, a node not yet checked, or a literal not yet typed, R-261.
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
}

impl Operand {
    pub(super) fn is_literal(self) -> bool {
        matches!(self, Self::Literal(_) | Self::Negated { .. })
    }
}

impl<'checker> BodyChecker<'checker> {
    /// Whether a node is untyped, R-261: a number, a negated number, a string, or a name of a number constant
    /// declared without a type, which takes its place's type as a literal does.
    pub(super) fn is_literal(&self, node: NodeIndex) -> bool {
        let view = &self.view;
        match view.kind(node) {
            NodeKind::Number | NodeKind::String => true,
            NodeKind::Paren => view.slot(node, 0).is_some_and(|inner| self.is_literal(inner)),
            NodeKind::Chain => {
                let children = view.children(node);
                matches!(children.as_slice(), [operator, number] if self.negates(*operator, *number))
            }
            NodeKind::Identifier | NodeKind::Member => self.untyped_constant(node).is_some(),
            _ => false,
        }
    }

    /// Whether two nodes of a chain are a negated number, `-3`, which is one literal.
    pub(super) fn negates(&self, operator: NodeIndex, number: NodeIndex) -> bool {
        self.view.kind(operator) == NodeKind::Operator
            && self.view.token_text(operator) == "-"
            && self.view.kind(number) == NodeKind::Number
    }

    /// Whether a literal is a float's, itself, by a constant's name or within parentheses or behind a `-`, R-262.
    pub(super) fn is_float_literal(&self, node: NodeIndex) -> bool {
        let view = &self.view;
        let is_float = |text: &str| literal_parse(text).is_ok_and(|number| number.form != Form::Integer);
        match view.kind(node) {
            NodeKind::Paren => view.slot(node, 0).is_some_and(|inner| self.is_float_literal(inner)),
            NodeKind::Chain => view.children(node).last().is_some_and(|&number| self.is_float_literal(number)),
            NodeKind::Number => is_float(view.token_text(node)),
            NodeKind::Identifier | NodeKind::Member => {
                matches!(self.untyped_constant(node), Some(UntypedNumber::Written(literal)) if is_float(literal))
            }
            _ => false,
        }
    }

    /// The type a literal has where nothing decides one, R-261; `None` for a node that is none, whose value has its own.
    pub(super) fn literal_default(&self, node: NodeIndex) -> Option<Type> {
        let number = |text: &str| {
            let is_integer = literal_parse(text).ok()?.form == Form::Integer;
            Some(Type::scalar(if is_integer { Scalar::S32 } else { Scalar::F64 }))
        };
        match self.view.kind(node) {
            NodeKind::Boolean => Some(Type::scalar(Scalar::B8)),
            NodeKind::String => queries::language_items(self.db).string.map(|string| Type::named(self.db, string)),
            NodeKind::Paren => self.literal_default(self.view.slot(node, 0)?),
            NodeKind::Number => number(self.view.token_text(node)),
            NodeKind::Chain if self.is_literal(node) => number(self.view.token_text(*self.view.children(node).last()?)),
            _ => match self.untyped_constant(node)? {
                UntypedNumber::Integer(_) => Some(Type::scalar(Scalar::S32)),
                UntypedNumber::Written(literal) => number(literal),
            },
        }
    }

    /// `true` or `false`, which take `b1` from their place, R-115.
    pub(super) fn boolean_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let bit = Type::scalar(Scalar::B1);
        let written = expected.filter(|&expected| expected == bit).unwrap_or(Type::scalar(Scalar::B8));
        self.push(Expression::Boolean(self.view.token_text(node) == "true"), written)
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

    /// The scalar a value `is_untyped` holds of takes where nothing gives it one: `b8` for a comparison or a logic
    /// operator, whatever its operands are, and for an integer the first of `s32`, `s64`, `u64`, `s128` and `u128` that
    /// holds it. `None` where only the fold of several operators tells, R-261, or no type is certain.
    pub(super) fn untyped_scalar(&self, node: NodeIndex) -> Option<Scalar> {
        const TRUTHS: &[&str] = &["==", "!=", "<", "<=", ">", ">=", "and", "or", "not"];
        let view = &self.view;
        match view.kind(node) {
            NodeKind::Paren => return self.untyped_scalar(view.slot(node, 0)?),
            NodeKind::Boolean | NodeKind::Switch => return Some(Scalar::B8),
            NodeKind::Chain => {
                let is_truth = |child: NodeIndex| {
                    view.kind(child) == NodeKind::Operator && TRUTHS.contains(&view.token_text(child))
                };
                if view.children(node).into_iter().any(is_truth) {
                    return Some(Scalar::B8);
                }
            }
            _ => {}
        }
        let value = self.untyped_integer(node)?;
        let scalars = [Scalar::S32, Scalar::S64, Scalar::U64, Scalar::S128, Scalar::U128];
        scalars.into_iter().find(|&scalar| lang::integer_literal(scalar, value).is_ok())
    }

    /// The exact value of an untyped integer: a literal, a constant, or one operator of `+ - * / %` over such values,
    /// from the left, R-261. `None` for any other, one past what is computed here among them.
    fn untyped_integer(&self, node: NodeIndex) -> Option<Integer> {
        let view = &self.view;
        match view.kind(node) {
            NodeKind::Paren => return self.untyped_integer(view.slot(node, 0)?),
            NodeKind::Number => return lang::integer_parse(view.token_bytes(node)).ok(),
            NodeKind::Identifier | NodeKind::Member => match self.untyped_constant(node) {
                Some(UntypedNumber::Integer(value)) => return Some(value),
                Some(UntypedNumber::Written(_)) | None => return None,
            },
            NodeKind::Chain => {}
            _ => return None,
        }
        let signed = |node: NodeIndex| {
            let value = self.untyped_integer(node)?;
            let magnitude = i128::try_from(value.magnitude).ok()?;
            Some(if value.negative { -magnitude } else { magnitude })
        };
        let children = view.children(node);
        let value = match children.as_slice() {
            [operator, operand] if view.token_text(*operator) == "-" => {
                let value = self.untyped_integer(*operand)?;
                let magnitude = value.magnitude;
                return Some(if value.negative { Integer::positive(magnitude) } else { Integer::negative(magnitude) });
            }
            [first, rest @ ..] if rest.len() % 2 == 0 => {
                let symbol = view.token_text(*rest.first()?);
                rest.as_chunks().0.iter().try_fold(signed(*first)?, |left, &[operator, operand]| {
                    let right = signed(operand)?;
                    match view.token_text(operator) {
                        other if other != symbol => None,
                        "+" => left.checked_add(right),
                        "-" => left.checked_sub(right),
                        "*" => left.checked_mul(right),
                        "/" => left.checked_div(right),
                        "%" => left.checked_rem(right),
                        _ => None,
                    }
                })?
            }
            _ => return None,
        };
        let magnitude = value.unsigned_abs();
        Some(if value < 0 { Integer::negative(magnitude) } else { Integer::positive(magnitude) })
    }

    /// The value of the number constant declared without a type that `name` or `scope.name` names, R-261; `None`
    /// for a local, a typed constant or anything else.
    pub(super) fn untyped_constant(&self, node: NodeIndex) -> Option<UntypedNumber<'checker>> {
        let (names, walk) = self.path_find(node)?;
        let Found::Declarations(named) = walk.found else { return None };
        if walk.steps.len() < names.len() {
            return None;
        }
        match queries::declaration_signature(self.db, named.first()).kind {
            SignatureKind::Integer { value, declared: None } => {
                self.seen_at(node).uses(self.view.last_token_span(node), Target::Declaration(named.first()));
                Some(UntypedNumber::Integer(value))
            }
            SignatureKind::Float { literal, declared: None } => {
                self.seen_at(node).uses(self.view.last_token_span(node), Target::Declaration(named.first()));
                Some(UntypedNumber::Written(queries::name_text(self.db, literal)))
            }
            _ => None,
        }
    }

    pub(super) fn literal_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let checked = match self.view.kind(node) {
            NodeKind::Paren => match self.view.slot(node, 0) {
                Some(inner) => self.literal_check(inner, expected),
                None => self.error_expression(),
            },
            NodeKind::String => self.string_check(node, expected),
            NodeKind::Number => self.number_check(self.view.span(node), node, false, expected),
            NodeKind::Identifier | NodeKind::Member => match self.untyped_constant(node) {
                Some(UntypedNumber::Integer(value)) => self.integer_into(value, self.view.span(node), expected),
                Some(UntypedNumber::Written(literal)) => self.number_into(literal, self.view.span(node), expected),
                None => panic!("a literal name names a number constant without a type"),
            },
            _ => match self.view.children(node).last() {
                Some(&number) => self.number_check(self.view.span(node), number, true, expected),
                None => self.error_expression(),
            },
        };
        self.seen_at(node).typed(|| self.view.span(node), self.type_of(checked));
        checked
    }

    /// A string literal, R-106: valid UTF-8 after its escapes, a `String` of the `string` item, or `*u8` where one is
    /// wanted.
    pub(super) fn string_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let span = self.view.token_span(node);
        let bytes = match lang::string_decode(self.view.token_bytes(node)) {
            Ok(bytes) => bytes,
            Err(problem) => {
                let (at, message) = string_problem_text(&problem, span);
                self.error(Code::LiteralInvalid, message.to_owned(), at, "here");
                return self.error_expression();
            }
        };
        self.text_into(&bytes, node, expected)
    }

    /// A string's bytes, a literal's or a constant's, into the type its place wants: a `String` or a `*u8`, R-106.
    pub(super) fn text_into(&mut self, bytes: &[u8], node: NodeIndex, expected: Option<Type>) -> u32 {
        let start = self.body.text.len() as u32;
        self.body.text.extend_from_slice(bytes);
        let expression = Expression::Text { start, end: self.body.text.len() as u32 };
        let byte_pointer = Type::scalar(Scalar::U8).pointer_to(self.db, false);
        if expected == Some(byte_pointer) {
            return self.push(expression, byte_pointer);
        }
        let Some(string) = queries::language_items(self.db).string else {
            if prelude_broken(self.db) {
                return self.error_expression();
            }
            let message = "a string literal is a `String`, and `std/core.nl` marks no `@lang(.string)`".to_owned();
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
        match target.as_scalar().filter(|scalar| scalar.is_integer()) {
            Some(scalar) => match lang::integer_literal(scalar, value) {
                Ok(bits) => self.literal_push(bits, target),
                Err(_) => self.number_into(&value.to_string(), at, expected),
            },
            None => self.number_into(&value.to_string(), at, expected),
        }
    }

    /// The number `literal`, a `-` before it included, into `expected` or its default, from its exact value, R-262.
    pub(super) fn number_into(&mut self, literal: &str, at: Span, expected: Option<Type>) -> u32 {
        let checked = literal_parse(literal).and_then(|number| {
            let default = if number.form == Form::Integer { Scalar::S32 } else { Scalar::F64 };
            let target = expected.unwrap_or(Type::scalar(default));
            if target.is_error() {
                return Ok(None);
            }
            match target.as_scalar().filter(|scalar| *scalar != Scalar::B8) {
                Some(scalar) => literal_value(&number, literal, scalar).map(|value| Some((value, scalar, target))),
                None => {
                    let (noun, label) = literal_noun(&number);
                    let message = format!("expected `{}`, found {noun}", self.name(target));
                    Err(LiteralError::Refused(Code::TypeMismatch, message, label))
                }
            }
        });
        match checked {
            Ok(Some((LiteralValue::Integer(value), scalar, target))) => match lang::integer_literal(scalar, value) {
                Ok(bits) => self.literal_push(bits, target),
                Err(_) => panic!("`{value}` left the range of `{scalar}` it was read in"),
            },
            Ok(Some((LiteralValue::Float(bits), _, target))) => self.literal_push(u128::from(bits), target),
            Ok(None) => self.error_expression(),
            Err(error) => {
                self.body.diagnostics.extend(error.diagnostic(at));
                self.error_expression()
            }
        }
    }

    /// A literal's bits as a value of the number type `target`.
    pub(super) fn literal_push(&mut self, bits: u128, target: Type) -> u32 {
        self.body.integers.push(bits);
        let index = (self.body.integers.len() - 1) as u32;
        let expression = if target.is_float() { Expression::Float(index) } else { Expression::Integer(index) };
        self.push(expression, target)
    }

    /// Whether a literal's text reads as R-262's number or R-106's string, before any type is given it; an untyped
    /// constant's value was read at its declaration.
    pub(super) fn literal_reads(view: &View<'_>, node: NodeIndex) -> bool {
        match view.kind(node) {
            NodeKind::String => lang::string_decode(view.token_bytes(node)).is_ok(),
            NodeKind::Number => {
                let text = view.token_bytes(node);
                lang::integer_parse(text).is_ok() || Number::parse(text, false).is_ok()
            }
            NodeKind::Identifier | NodeKind::Member => true,
            NodeKind::Paren => view.slot(node, 0).is_some_and(|inner| Self::literal_reads(view, inner)),
            _ => view.children(node).last().is_some_and(|&number| Self::literal_reads(view, number)),
        }
    }

    /// Whether a literal takes a type: a string `String` or `*u8` alone, R-106, a number or an untyped constant any
    /// integer scalar that holds it, R-261, R-310. Whether a number fits a float parameter is R-186's choice by a
    /// literal's class, P3's for floats.
    pub(super) fn literal_fits(&self, node: NodeIndex, parameter: Type) -> bool {
        let view = &self.view;
        if parameter.is_float() && !matches!(view.kind(node), NodeKind::String | NodeKind::Paren) {
            harness::not_supported("P3");
        }
        match view.kind(node) {
            NodeKind::String => {
                let string = queries::language_items(self.db).string;
                parameter == Type::scalar(Scalar::U8).pointer_to(self.db, false)
                    || string.is_some() && parameter.as_named(self.db) == string
            }
            NodeKind::Paren => view.slot(node, 0).is_some_and(|inner| self.literal_fits(inner, parameter)),
            NodeKind::Identifier | NodeKind::Member => match (self.untyped_constant(node), parameter.as_scalar()) {
                (Some(UntypedNumber::Integer(value)), Some(scalar)) => lang::integer_literal(scalar, value).is_ok(),
                (Some(UntypedNumber::Written(literal)), Some(scalar)) => Self::written_fits(literal, scalar),
                _ => false,
            },
            _ => {
                let negative = view.kind(node) == NodeKind::Chain;
                let number = if negative { view.children(node).last().copied() } else { Some(node) };
                number
                    .zip(parameter.as_scalar())
                    .is_some_and(|(number, scalar)| Self::written_fits(&view.number_text(number, negative), scalar))
            }
        }
    }

    /// Whether a number type holds the value of a literal or of a constant without a type, R-261, R-262.
    pub(super) fn number_fits(&self, node: NodeIndex, negative: bool, scalar: Scalar) -> bool {
        let holds = |text: &str| {
            literal_parse(text).and_then(|number| literal_value(&number, text, scalar).map(|_| ())).is_ok()
        };
        match self.view.kind(node) {
            NodeKind::Paren => self.view.slot(node, 0).is_some_and(|inner| self.number_fits(inner, negative, scalar)),
            NodeKind::Number => holds(&self.view.number_text(node, negative)),
            NodeKind::Chain => match self.view.children(node)[..] {
                [operator, number] if self.negates(operator, number) => self.number_fits(number, true, scalar),
                _ => false,
            },
            _ => match self.untyped_constant(node) {
                Some(UntypedNumber::Integer(value)) => holds(&value.to_string()),
                Some(UntypedNumber::Written(literal)) => holds(literal),
                None => false,
            },
        }
    }

    /// Whether an integer type holds a number literal's exact value.
    fn written_fits(literal: &str, scalar: Scalar) -> bool {
        scalar.is_integer() && literal_parse(literal).is_ok_and(|number| number.integer(scalar).is_ok())
    }

    /// `T.(x)`, R-044: a literal into `T`, or a call of the one conversion `T.(_)` declared over `x`'s type, which
    /// `std/core` declares for the integers that widen into `T`; every other integer conversion is a `std/convert`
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
        let checked = self.expression_check(value, None);
        let source = self.type_of(checked);
        if target.is_error() || source.is_error() {
            return self.error_expression();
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
                self.operator_call(declaration, vec![checked], self.view.start_after(type_node))
            }
            (None, _) if lost || found.mistaken => self.error_expression(),
            // `noreturn` is every type's, so the target alone chooses, R-282's.
            (None, _) if source.is_never(self.db) => harness::not_supported("P2"),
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

    /// An operator chain, R-269, by the tree the precedence stage folded it into. One that did not fold has its error
    /// there and no value here, and its operands are checked alone, so their own mistakes are reported.
    pub(super) fn chain_check(&mut self, chain: NodeIndex, expected: Option<Type>) -> u32 {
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
            return self.error_expression();
        };
        let operand = self.fold_operand(root, expected);
        self.operand_value(operand, None)
    }

    /// A tree of a folded chain, the whole of it or what stands after its `=`, checked as `expression_check` does.
    pub(super) fn fold_check(&mut self, root: FoldRef, expected: Option<Type>) -> u32 {
        match self.fold_operand(root, expected) {
            Operand::Checked(checked) => self.value_place(checked, self.fold_span(root), expected),
            Operand::Node(node) | Operand::Literal(node) => self.expression_check(node, expected),
            Operand::Negated { operator, number } => {
                let span = self.fold_span(root);
                let value = UntypedValue::Number { node: number, negative: true };
                let plan = expected.map(|expected| self.wrap_plan(value, span, expected));
                let checked = self.negated_check(operator, number, plan.as_ref().map(|plan| plan.built_type));
                if let Some(plan) = plan {
                    self.wrap_plan_apply(checked, &plan);
                }
                checked
            }
        }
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
        // sides, whose trees then have no operand here.
        let ranges = |index: usize| matches!(self.view.token_text(folded.nodes[index].operator), ".." | "..=");
        let mut sides = vec![false; nodes.len()];
        for index in nodes.clone().filter(|&index| ranges(index)) {
            sides[folded.tree_nodes(index as u32).start - first..index - first].fill(true);
        }
        let mut operands: Vec<Option<Operand>> = Vec::with_capacity(nodes.len());
        for index in nodes {
            let node = folded.nodes[index];
            if sides[index - first] {
                operands.push(None);
                continue;
            }
            let symbol = self.view.token_text(node.operator);
            if matches!(symbol, ".." | "..=") {
                let expected = expected.filter(|_| index == last as usize);
                operands.push(Some(Operand::Checked(self.range_check(node, symbol, expected))));
                continue;
            }
            let [left, right] = [node.left, node.right].map(|side| match side.get() {
                Folded::Absent => None,
                Folded::Syntax(operand) => Some(self.operand_of(operand)),
                Folded::Operator(index) => operands[index as usize - first],
            });
            // An assignment inside an expression is the parser's error, R-116, and a word left as written the
            // expansion's.
            let is_reported = self.assigns(node.operator)
                || self.view.is_incomplete() && symbol.starts_with(|first: char| first.is_ascii_alphabetic());
            operands.push(Some(match (left, right) {
                _ if is_reported => Operand::Checked(self.error_expression()),
                // `std/core` writes these two as templates, and the right side of neither is a value.
                (Some(value), Some(_)) if symbol == "is" => {
                    self.operand_alone(value);
                    Operand::Checked(self.value_waits("P1b"))
                }
                (Some(value), Some(step)) if symbol == "|>" => {
                    self.operand_alone(value);
                    if let Operand::Node(step) | Operand::Literal(step) = step {
                        self.step_check(step);
                    }
                    Operand::Checked(self.value_waits("P6"))
                }
                (Some(left), Some(right)) => Operand::Checked(self.binary_check(left, right, node.operator)),
                (None, Some(operand)) => self.prefix_check(node.operator, node.right, operand),
                (Some(operand), None) => {
                    let start = self.body.expressions.len() as u32;
                    let checked = self.operand_value(operand, None);
                    let place = self.place_of(checked);
                    let reached = [start, self.body.expressions.len() as u32];
                    // A chain's value has no node of its own, and no storage that could be reached again to be written.
                    let receiver = match self.node_named(node.left) {
                        Some(side) => Receiver { place, node: side, reached, writing: false },
                        None => Receiver { place, node: node.operator, reached, writing: true },
                    };
                    Operand::Checked(self.postfix_operator_call(receiver, node.operator))
                }
                (None, None) => panic!("a folded operator without operands is `..`, a range"),
            }));
        }
        operands.pop().flatten().expect("a tree ends in its root")
    }

    /// `start..end`, `start..=end`, `start..` or `..end`: a call of the operator of its form, R-278.
    fn range_check(&mut self, node: FoldNode, symbol: &str, expected: Option<Type>) -> u32 {
        let sides: Vec<FoldRef> =
            [node.left, node.right].into_iter().filter(|side| side.get() != Folded::Absent).collect();
        let [before, after] = [node.left, node.right].map(|side| if side.get() == Folded::Absent { "" } else { "_" });
        self.operator_name_call(&format!("{before}{symbol}{after}"), &sides, node.operator, expected)
    }

    /// An operand of a chain that folds to no value, checked alone so its own mistakes are reported once.
    fn operand_alone(&mut self, operand: Operand) {
        match operand {
            Operand::Literal(literal) => {
                self.literal_check(literal, Some(Type::ERROR));
            }
            Operand::Negated { operator, number } => {
                self.negated_check(operator, number, Some(Type::ERROR));
            }
            Operand::Checked(_) => {}
            Operand::Node(node) => {
                self.expression_check(node, Some(Type::ERROR));
            }
        }
    }

    fn operand_of(&self, node: NodeIndex) -> Operand {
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

    /// An operator over untyped operands alone, which fold exactly and take their place's type, never `s32` on the way,
    /// R-261: until they fold it waits, for P3 where one is a float.
    pub(super) fn untyped_waits(&mut self, operands: &[Operand]) -> u32 {
        for &operand in operands {
            self.operand_alone(operand);
        }
        let is_float = operands.iter().any(|&operand| match operand {
            Operand::Literal(node) | Operand::Negated { number: node, .. } => self.is_float_literal(node),
            Operand::Node(_) | Operand::Checked(_) => false,
        });
        self.value_waits(if is_float { "P3" } else { "P2" })
    }

    /// `left op right` through the one operator declaration over the operands' types, a literal taking the other
    /// operand's type, R-261.
    pub(super) fn binary_check(&mut self, left: Operand, right: Operand, operator: NodeIndex) -> u32 {
        self.binary_symbol_check(left, right, self.view.token_text(operator), operator)
    }

    /// `binary_check` of the operator `symbol`, the one before the `=` of a compound assignment, R-116.
    pub(super) fn binary_symbol_check(
        &mut self,
        left: Operand,
        right: Operand,
        symbol: &str,
        operator: NodeIndex,
    ) -> u32 {
        if left.is_literal() && right.is_literal() {
            return self.untyped_waits(&[left, right]);
        }
        let takes_type = |operand: Operand| match operand {
            Operand::Node(node) => self.takes_its_type(node),
            operand => operand.is_literal(),
        };
        let literal_first = takes_type(left) && !takes_type(right);
        let (left, right) = if literal_first {
            let right = self.operand_value(right, None);
            let left = self.operand_value(left, Some(self.type_of(right)));
            (left, right)
        } else {
            let left = self.operand_value(left, None);
            let right = self.operand_value(right, Some(self.type_of(left)));
            (left, right)
        };
        let (mut left_type, mut right_type) = (self.type_of(left), self.type_of(right));
        if left_type.is_error() || right_type.is_error() {
            return self.error_expression();
        }
        if let Some(checked) = self.lanes_operator(symbol, [left, right], operator) {
            return checked;
        }
        let (mut found, lost) = operators_find(self.db, symbol, left_type, right_type);
        let reads = match found.count {
            0 if !lost => self.operands_read(symbol, left_type, right_type),
            _ => Vec::new(),
        };
        // The choice among several is R-282's.
        if reads.len() > 1 {
            return self.value_waits("P2");
        }
        if let [(left_read, right_read)] = reads[..] {
            self.body.converted[left as usize] = left_read;
            self.body.converted[right as usize] = right_read;
            (left_type, right_type) = (left_read, right_read);
            (found, _) = operators_find(self.db, symbol, left_type, right_type);
        } else if found.count == 0 {
            let mut pairs = self.operand_pairs(left_type, right_type).into_iter();
            found.mistaken = pairs.any(|(left, right)| operators_find(self.db, symbol, left, right).0.mistaken);
        }
        let span = self.view.token_span(operator);
        match (found.first, found.count) {
            (Some((declaration, _)), 1) => {
                self.seen_at(operator).uses(span, Target::Declaration(declaration));
                self.operator_call(declaration, vec![left, right], self.view.start(operator))
            }
            (None, _) if lost || found.mistaken => self.error_expression(),
            // An operand of `noreturn` leaves the choice to the other, R-282's.
            (None, _) if left_type.is_never(self.db) || right_type.is_never(self.db) => harness::not_supported("P2"),
            (None, _) if let Some(phase) = self.comparison_phase(symbol, left_type, right_type) => {
                harness::not_supported(phase)
            }
            // R-031's operand join takes the wider of two number types when one widens into the other, P2's.
            (None, _)
                if self
                    .operand_pairs(left_type, right_type)
                    .iter()
                    .any(|(left, right)| left.widens_to(*right) || right.widens_to(*left)) =>
            {
                harness::not_supported("P2")
            }
            (None, _) => {
                let message =
                    format!("no operator `{symbol}` takes `{}` and `{}`", self.name(left_type), self.name(right_type));
                self.error(Code::OperatorUnknown, message, span, "this operator");
                self.error_expression()
            }
            (Some(_), count) => {
                let message = format!("{count} operators `{symbol}` take these operands");
                self.error(Code::OverloadAmbiguous, message, span, "this operator");
                self.error_expression()
            }
        }
    }

    /// The phase that brings a comparison of two values of one declared type, `None` for a mistake: `String` attaches all
    /// six in P3, R-110, and P6 induces `==` and `!=` over a struct and a union part by part, R-237.
    fn comparison_phase(&self, symbol: &str, left: Type, right: Type) -> Option<&'static str> {
        let is_equality = matches!(symbol, "==" | "!=");
        if !is_equality && !matches!(symbol, "<" | "<=" | ">" | ">=") {
            return None;
        }
        let string = queries::language_items(self.db).string;
        let same = self.operand_pairs(left, right).into_iter().filter(|(left, right)| left == right);
        same.filter_map(|(written, _)| written.as_named(self.db)).find_map(|declaration| {
            if string == Some(declaration) {
                return Some("P3");
            }
            let kind = &queries::declaration_signature(self.db, declaration).kind;
            (is_equality && matches!(kind, SignatureKind::Struct(_) | SignatureKind::Union(_))).then_some("P6")
        })
    }

    /// What an operand of a pointer type may also stand as, R-283: its pointee, and `*T` for a `*mut T`.
    fn operand_reads(&self, written: Type) -> impl Iterator<Item = Type> + use<> {
        let pointee = written.pointee(self.db);
        let narrowed = pointee.filter(|(_, mutable)| *mutable).map(|(pointee, _)| pointee.pointer_to(self.db, false));
        pointee.map(|(pointee, _)| pointee).into_iter().chain(narrowed)
    }

    /// The types two operands may stand as, their own first, each pointer also as what `operand_reads` gives.
    fn operand_pairs(&self, left: Type, right: Type) -> Vec<(Type, Type)> {
        let rights: Vec<Type> = [right].into_iter().chain(self.operand_reads(right)).collect();
        let lefts = [left].into_iter().chain(self.operand_reads(left));
        lefts.flat_map(|left| rights.iter().map(move |&right| (left, right))).collect()
    }

    /// The types an operator takes two operands as once a pointer among them is read or passes as a reading one,
    /// R-283.
    fn operands_read(&self, symbol: &str, left: Type, right: Type) -> Vec<(Type, Type)> {
        let mut pairs = self.operand_pairs(left, right);
        pairs.retain(|&(left, right)| operators_find(self.db, symbol, left, right).0.count > 0);
        pairs
    }

    /// An operand checked: a literal into the number type the other operand has, itself or read through a pointer,
    /// R-283, its default without one, R-261.
    pub(super) fn operand_value(&mut self, operand: Operand, other: Option<Type>) -> u32 {
        // Beside an operand in error nothing gives a type, and that error is the one.
        let error = other.filter(|other| other.is_error());
        let lanes_type = error.or(other.and_then(|other| self.lanes_operand_type(operand, other)));
        match operand {
            Operand::Checked(checked) => checked,
            Operand::Node(node) if self.view.kind(node) == NodeKind::Literal && self.takes_its_type(node) => {
                self.expression_check(node, lanes_type)
            }
            // `.less` beside a value takes that value's type, whose `==` the shapes of P6 induce, R-237. What it holds
            // is checked alone.
            Operand::Node(node) if self.takes_its_type(node) => {
                let checked = self.expression_check(node, other.map(|_| Type::ERROR));
                if other.is_none() || error.is_some() { checked } else { self.value_waits("P6") }
            }
            Operand::Node(node) => self.expression_check(node, None),
            Operand::Literal(_) | Operand::Negated { .. } => {
                let read = other.map(|other| other.pointee(self.db).map_or(other, |(pointee, _)| pointee));
                let read = lanes_type.or(read);
                // Beside an error a literal takes the error, silent but for its own text, and never `s32`, R-380.
                let is_number = |read: &Type| read.as_scalar().is_some_and(|scalar| scalar != Scalar::B8);
                let into = read.filter(|read| read.is_error() || is_number(read));
                match operand {
                    Operand::Negated { operator, number } => self.negated_check(operator, number, into),
                    Operand::Literal(node) => self.literal_check(node, into),
                    _ => panic!("the arm takes literals alone"),
                }
            }
        }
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

/// Where a string literal at `span` goes wrong, and why.
pub(super) fn string_problem_text(problem: &StringProblem, span: Span) -> (Span, &'static str) {
    let (offset, length, message) = match *problem {
        StringProblem::UnknownEscape(offset, length) => (
            offset,
            length,
            "no such escape, the escapes are `\\n`, `\\t`, `\\0`, `\\\\`, `\\\"`, `\\'` and `\\u{...}`",
        ),
        StringProblem::InvalidScalar(offset, length) => (offset, length, "`\\u{...}` takes a Unicode scalar value"),
        StringProblem::InvalidUtf8(offset) => (offset, 1, "a string literal is valid UTF-8"),
    };
    (Span::new(FileId(0), span.start + offset, span.start + offset + length), message)
}
