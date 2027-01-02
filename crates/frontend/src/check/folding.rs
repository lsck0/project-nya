//! Operators whose operands are all untyped, R-261. They fold on exact numbers and call no overload. For the operators
//! of a body:
//!
//! 1. `binary_operands_fold` and `prefix_operand_fold` fold one operator once its operands are known.
//! 2. `folded_operand_add` keeps the result, still untyped, as an operand of the next operator.
//! 3. `folded_operand_check` gives the last result the type its place wants.
//! 4. `number_convert` rounds or range checks the exact number into that type.
//!
//! A signature has no operands, so `UntypedFolder::expression_fold` folds its whole expression at once.

use super::characters::character_problem_text;
use super::integers::{
    LiteralError, LiteralValue, Operand, UntypedConstant, literal_parse, literal_value, number_kind_refused,
};
use super::shifts::is_shift;
use super::uses::Scratch;
use super::{BodyChecker, Expression, Type, View};
use crate::diagnostic::{Code, Span};
use crate::exact::{EXPONENT_MAX, FoldFault, FoldValue, Form, INTEGER_BITS_MAX, Number};
use crate::lang::{self, Scalar};
use crate::precedence::{FoldRef, Folded, FoldedChains};
use crate::syntax::{NodeIndex, NodeKind};

/// The error of an untyped operand or operator, and where it stands.
#[derive(Clone)]
pub(super) struct FoldError {
    pub(super) error: LiteralError,
    pub(super) node: NodeIndex,
}

/// Why an expression has no untyped value.
#[derive(Clone)]
pub(super) enum NotFolded {
    /// A part of it has a type, or an operator in it does not fold, so it is checked as any other.
    HasType,
    /// A constant in it is in error, which stands at that constant's declaration.
    ConstantInError,
    /// The path in it finds no constant.
    ConstantMissing(NodeIndex),
    ConstantTagged(NodeIndex),
    Error(FoldError),
}

impl NotFolded {
    fn error(error: LiteralError, node: NodeIndex) -> Self {
        Self::Error(FoldError { error, node })
    }
}

/// An untyped value of a body and the tree it folded.
pub(super) struct FoldedOperator {
    pub(super) value: FoldValue,
    tree: FoldRef,
}

/// The value of a number or character constant that a name or `scope.name` names.
pub(super) struct NamedConstant {
    pub(super) value: FoldValue,
    /// Whether the constant is of the folder's scalar type, not untyped.
    pub(super) is_typed: bool,
}

/// Folds the untyped values of one declaration's syntax.
pub(super) struct UntypedFolder<'folder> {
    pub(super) view: &'folder View<'folder>,
    pub(super) folded: &'folder FoldedChains,
    pub(super) constant: &'folder dyn Fn(NodeIndex) -> Result<NamedConstant, NotFolded>,
    /// The integer type of the constants with a type that may stand among the untyped values. An operator with such an
    /// operand gives a value of the type, as its own overload does: both operands and the result are values of it.
    pub(super) scalar: Option<Scalar>,
}

/// The value of a part of an expression.
#[derive(Clone)]
pub(super) struct Part {
    value: FoldValue,
    /// Whether it is of the folder's scalar type.
    is_typed: bool,
    /// The number literal it is written as, which an error names.
    literal: Option<NodeIndex>,
}
const _: () = assert!(size_of::<Part>() == 72);

impl UntypedFolder<'_> {
    /// The value of a number, a character, a constant, or operators over those.
    pub(super) fn expression_fold(&self, node: NodeIndex) -> Result<FoldValue, NotFolded> {
        Ok(self.part_fold(node)?.value)
    }

    /// The value of a tree of a folded chain.
    pub(super) fn tree_fold(&self, root: FoldRef) -> Result<FoldValue, NotFolded> {
        Ok(self.operators_fold(root)?.value)
    }

    fn part_fold(&self, node: NodeIndex) -> Result<Part, NotFolded> {
        match self.view.kind(node) {
            NodeKind::Paren => self.part_fold(self.view.slot(node, 0).ok_or(NotFolded::HasType)?),
            NodeKind::Number => self.number_read(node),
            NodeKind::Character => self.character_read(node),
            NodeKind::Identifier | NodeKind::Member => self.constant_read(node),
            NodeKind::Chain => self.operators_fold(self.folded.root(node).ok_or(NotFolded::HasType)?),
            _ => Err(NotFolded::HasType),
        }
    }

    fn number_read(&self, node: NodeIndex) -> Result<Part, NotFolded> {
        let number = literal_parse(self.view.token_text(node)).map_err(|error| NotFolded::error(error, node))?;
        Ok(Part { value: FoldValue::Number(number), is_typed: false, literal: Some(node) })
    }

    fn character_read(&self, node: NodeIndex) -> Result<Part, NotFolded> {
        match lang::character_decode(self.view.token_bytes(node)) {
            Ok(character) => Ok(Part { value: FoldValue::Character(character), is_typed: false, literal: Some(node) }),
            Err(problem) => {
                let (_, message) = character_problem_text(&problem, self.view.token_span(node));
                let error = LiteralError::Refused(Code::LiteralInvalid, message.to_owned(), "no character");
                Err(NotFolded::error(error, node))
            }
        }
    }

    fn constant_read(&self, node: NodeIndex) -> Result<Part, NotFolded> {
        let named = (self.constant)(node)?;
        Ok(Part { value: named.value, is_typed: named.is_typed, literal: None })
    }

    /// Folds each operator after its operands, without recursion since a chain has any length.
    fn operators_fold(&self, root: FoldRef) -> Result<Part, NotFolded> {
        let last = match root.get() {
            Folded::Operator(last) => last,
            Folded::Syntax(node) => return self.part_fold(node),
            Folded::Absent => return Err(NotFolded::HasType),
        };
        let operators = self.folded.tree_nodes(last);
        let first_operator = operators.start;
        let mut results: Scratch<Part> = Scratch::new();
        for index in operators {
            let node = self.folded.nodes[index];
            let operand = |side: FoldRef| match side.get() {
                Folded::Absent => Ok(None),
                Folded::Syntax(node) => self.part_fold(node).map(Some),
                Folded::Operator(earlier) => Ok(Some(results[earlier as usize - first_operator].clone())),
            };
            let left = operand(node.left)?;
            let right = operand(node.right)?.ok_or(NotFolded::HasType)?;
            results.push(self.operator_fold(left, right, node.operator)?);
        }
        results.pop().ok_or(NotFolded::HasType)
    }

    /// `left operator right`, or `operator right` without a left operand.
    fn operator_fold(&self, left: Option<Part>, right: Part, operator: NodeIndex) -> Result<Part, NotFolded> {
        let symbol = self.view.token_text(operator);
        let is_typed = right.is_typed || left.as_ref().is_some_and(|left| left.is_typed);
        let value = match left {
            Some(left) if is_typed => self.typed_operator_fold(symbol, &left, &right, operator)?,
            Some(left) => binary_operator_fold(symbol, &left.value, &right.value, operator)?,
            // The type's own overload, which `language/core` may not declare.
            None if is_typed => return Err(NotFolded::HasType),
            None => prefix_operator_fold(symbol, &right.value, operator)?,
        };
        Ok(Part { value, is_typed, literal: None })
    }

    /// `left symbol right` in the folder's scalar type, which an untyped operand but a count takes before the operator
    /// folds.
    fn typed_operator_fold(
        &self,
        symbol: &str,
        left: &Part,
        right: &Part,
        operator: NodeIndex,
    ) -> Result<FoldValue, NotFolded> {
        let left = self.operand_convert(left, operator)?;
        if is_shift(symbol) {
            return self.typed_shift_fold(symbol, &left, &right.value, operator);
        }
        let right = self.operand_convert(right, operator)?;
        let result = binary_operator_fold(symbol, &left, &right, operator)?;
        self.scalar_convert(&result, None, operator)
    }

    /// `value symbol count` in the folder's scalar type where it is exact. One whose count is not below the type's width
    /// traps and one past the type's range drops bits, R-116, which the interpreter does. The count is read first, since
    /// an untyped number has a size of its own that a large count passes.
    fn typed_shift_fold(
        &self,
        symbol: &str,
        value: &FoldValue,
        count: &FoldValue,
        operator: NodeIndex,
    ) -> Result<FoldValue, NotFolded> {
        if !self.count_is_below_width(count) {
            return Err(NotFolded::HasType);
        }
        let shifted = binary_operator_fold(symbol, value, count, operator)?;
        self.scalar_convert(&shifted, None, operator).map_err(|_| NotFolded::HasType)
    }

    /// Whether a count is below the width of the folder's scalar type.
    fn count_is_below_width(&self, count: &FoldValue) -> bool {
        let Some(scalar) = self.scalar else { return false };
        let Some(count) = count.number() else { return false };
        count.integer(scalar).is_ok_and(|count| count.magnitude < u128::from(scalar.bits()))
    }

    /// An operand as a value of the folder's scalar type, its error at its literal where it is one.
    fn operand_convert(&self, operand: &Part, operator: NodeIndex) -> Result<FoldValue, NotFolded> {
        let written = operand.literal.map(|literal| self.view.token_text(literal));
        self.scalar_convert(&operand.value, written, operand.literal.unwrap_or(operator))
    }

    /// A number or a character, named `written` in its error at `place`, as the integer it is in the folder's scalar
    /// type: `2.0` is 2.
    fn scalar_convert(
        &self,
        value: &FoldValue,
        written: Option<&str>,
        place: NodeIndex,
    ) -> Result<FoldValue, NotFolded> {
        let Some(scalar) = self.scalar else { return Ok(value.clone()) };
        let Some(number) = value.number() else { return Ok(value.clone()) };
        let text = written.map_or_else(|| number.text(), str::to_owned);
        match literal_value(&number, &text, scalar).map_err(|error| NotFolded::error(error, place))? {
            LiteralValue::Integer(integer) => Ok(FoldValue::Number(Number::of_integer(integer))),
            LiteralValue::Float(_) => Ok(value.clone()),
        }
    }
}

/// `left symbol right`, R-261, a character read as an integer, R-100.
fn binary_operator_fold(
    symbol: &str,
    left: &FoldValue,
    right: &FoldValue,
    operator: NodeIndex,
) -> Result<FoldValue, NotFolded> {
    if let (Some(left), Some(right)) = (left.number(), right.number()) {
        let folded = left.fold(symbol, &right).ok_or(NotFolded::HasType)?;
        return folded.map_err(|fault| NotFolded::error(fold_fault_error(fault, symbol), operator));
    }
    match (left, right) {
        (FoldValue::Boolean(left), FoldValue::Boolean(right)) => match symbol {
            "==" => Ok(FoldValue::Boolean(left == right)),
            "!=" => Ok(FoldValue::Boolean(left != right)),
            _ => Err(NotFolded::HasType),
        },
        _ => Err(NotFolded::HasType),
    }
}

/// `-operand` and `~operand`.
fn prefix_operator_fold(symbol: &str, operand: &FoldValue, operator: NodeIndex) -> Result<FoldValue, NotFolded> {
    let Some(operand) = operand.number() else { return Err(NotFolded::HasType) };
    let folded = match symbol {
        "-" => Ok(operand.negated()),
        "~" => operand.inverted(),
        _ => return Err(NotFolded::HasType),
    };
    let number = folded.map_err(|fault| NotFolded::error(fold_fault_error(fault, symbol), operator))?;
    Ok(FoldValue::Number(number))
}

/// The error of an operator that has no value.
fn fold_fault_error(fault: FoldFault, symbol: &str) -> LiteralError {
    let (message, label) = match fault {
        FoldFault::DivisionByZero => (format!("`{symbol}` by zero"), "divides by zero"),
        FoldFault::IntegersOnly => {
            (format!("`{symbol}` over untyped numbers takes integers, not a float"), "a float operand")
        }
        FoldFault::NegativeShift => {
            (format!("`{symbol}` shifts by an amount that is not negative"), "a negative amount")
        }
        FoldFault::PastBound(Form::Integer) => (
            format!("the result of `{symbol}` passes {INTEGER_BITS_MAX} bits, the most an untyped integer takes"),
            "too wide",
        ),
        FoldFault::PastBound(_) => (
            format!(
                "the result of `{symbol}` lies outside 2^-{EXPONENT_MAX} to 2^{EXPONENT_MAX}, or its exact fraction \
                 takes more digits than those bounds do"
            ),
            "past the bounds",
        ),
    };
    LiteralError::Refused(Code::LiteralInvalid, message, label)
}

impl BodyChecker<'_> {
    /// The untyped value of a tree of a folded chain or of one node, R-261.
    pub(super) fn untyped_value(&self, tree: FoldRef) -> Result<FoldValue, NotFolded> {
        let constant = |node: NodeIndex| {
            let value = match self.untyped_constant(node).ok_or(NotFolded::HasType)? {
                UntypedConstant::Integer(value) => FoldValue::Number(Number::of_integer(value)),
                UntypedConstant::Written(literal) => {
                    FoldValue::Number(literal_parse(literal).map_err(|_| NotFolded::HasType)?)
                }
                UntypedConstant::Character(character) => FoldValue::Character(character),
            };
            Ok(NamedConstant { value, is_typed: false })
        };
        UntypedFolder { view: &self.view, folded: self.folded, constant: &constant, scalar: None }.tree_fold(tree)
    }

    pub(super) fn operand_untyped_value(&self, operand: Operand) -> Result<FoldValue, NotFolded> {
        match operand {
            Operand::Folded(folded) => Ok(self.untyped[folded as usize].value.clone()),
            Operand::Literal(node) => self.untyped_value(node.into()),
            Operand::Negated { operator, number } => {
                prefix_operator_fold("-", &self.untyped_value(number.into())?, operator)
            }
            Operand::Checked(_) | Operand::Node(_) | Operand::Group { .. } | Operand::Use(_) => Err(NotFolded::HasType),
        }
    }

    /// Where a tree of a folded chain stands and its text.
    pub(super) fn tree_written(&self, tree: FoldRef) -> Option<(Span, &str)> {
        let [first, last] = self.folded.edges(tree)?.map(|node| self.view.tree.byte_range(node));
        let bytes = self.view.tree.tokens.text_between(first.start..last.end, self.view.source);
        Some((self.fold_span(tree), std::str::from_utf8(bytes).ok()?))
    }

    /// `left symbol right`, the tree `tree`, where both are untyped and the operator folds.
    pub(super) fn binary_operands_fold(
        &mut self,
        symbol: &str,
        [left, right]: [Operand; 2],
        operator: NodeIndex,
        tree: FoldRef,
    ) -> Option<Operand> {
        if !self.is_untyped_operand(left) || !self.is_untyped_operand(right) {
            return None;
        }
        let folded = self.operand_untyped_value(left).and_then(|left| {
            let right = self.operand_untyped_value(right)?;
            binary_operator_fold(symbol, &left, &right, operator)
        });
        self.folded_operand_add(folded, tree)
    }

    /// `symbol operand`, the tree `tree`, where the operand is untyped and the operator folds.
    pub(super) fn prefix_operand_fold(
        &mut self,
        symbol: &str,
        operand: Operand,
        operator: NodeIndex,
        tree: FoldRef,
    ) -> Option<Operand> {
        let operand = self.operand_untyped_value(operand);
        let folded = operand.and_then(|operand| prefix_operator_fold(symbol, &operand, operator));
        self.folded_operand_add(folded, tree)
    }

    /// A folded operator as an operand of the next, its error reported.
    fn folded_operand_add(&mut self, folded: Result<FoldValue, NotFolded>, tree: FoldRef) -> Option<Operand> {
        match folded {
            Ok(value) => {
                self.untyped.push(FoldedOperator { value, tree });
                Some(Operand::Folded(self.untyped.len() as u32 - 1))
            }
            Err(NotFolded::Error(error)) => Some(Operand::Checked(self.fold_error_report(error))),
            // The names of a body report themselves where they are checked.
            Err(
                NotFolded::HasType
                | NotFolded::ConstantInError
                | NotFolded::ConstantMissing(_)
                | NotFolded::ConstantTagged(_),
            ) => None,
        }
    }

    pub(super) fn fold_error_report(&mut self, folding: FoldError) -> u32 {
        let span = self.view.token_span(folding.node);
        self.body.diagnostics.extend(folding.error.diagnostic(span));
        self.error_expression()
    }

    /// A folded operator's value into the type its place wants, or its default, R-261.
    pub(super) fn folded_operand_check(&mut self, folded: u32, expected: Option<Type>) -> u32 {
        let operator = &self.untyped[folded as usize];
        let value = operator.value.clone();
        let span = self.fold_span(operator.tree);
        self.untyped_value_check(&value, span, expected)
    }

    /// The untyped value of the bytes `span` into the type its place wants, or its default, R-261.
    pub(super) fn untyped_value_check(&mut self, value: &FoldValue, span: Span, expected: Option<Type>) -> u32 {
        match value {
            FoldValue::Number(number) => self.number_convert(number, &number.text(), span, expected),
            FoldValue::Character(character) => self.character_into(*character, span, expected),
            FoldValue::Boolean(truth) => {
                let checked = self.boolean_push(*truth, expected);
                self.value_place(checked, span, expected)
            }
        }
    }

    /// An exact number, written `literal` where a message names it, into the type its place wants.
    pub(super) fn number_convert(&mut self, number: &Number, literal: &str, span: Span, expected: Option<Type>) -> u32 {
        let default = if number.form == Form::Integer { Scalar::S32 } else { Scalar::F64 };
        let target = expected.unwrap_or(Type::scalar(default));
        if target.is_error() {
            return self.error_expression();
        }
        let Some(scalar) = target.as_number(self.db).filter(|scalar| !scalar.is_boolean()) else {
            self.body.diagnostics.extend(number_kind_refused(self.db, number, target).diagnostic(span));
            return self.error_expression();
        };
        match literal_value(number, literal, scalar) {
            Ok(LiteralValue::Integer(value)) => self.integer_push(value, target, span),
            Ok(LiteralValue::Float(bits)) => self.literal_push(u128::from(bits), target),
            Err(error) => {
                self.body.diagnostics.extend(error.diagnostic(span));
                self.error_expression()
            }
        }
    }

    /// A boolean into `b1` where its place wants one, else `b8`, R-115.
    pub(super) fn boolean_push(&mut self, truth: bool, expected: Option<Type>) -> u32 {
        let bit = Type::scalar(Scalar::B1);
        let written = expected.filter(|&expected| expected == bit).unwrap_or(Type::scalar(Scalar::B8));
        self.push(Expression::Boolean(truth), written)
    }
}
