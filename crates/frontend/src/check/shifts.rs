//! The shifts, R-116: a count is of any unsigned type and never joins the value it shifts, so the value alone gives a
//! shift its type. `1 << n` has no such value, and waits for the type of its place, R-282. For the operators of a body:
//!
//! 1. `paren_open` looks into parentheses for a shift that waits, as `flags | (1 << n)` has one.
//! 2. `open_operator_add` keeps an operator that waits as an operand of the next one, its count checked.
//! 3. `open_operator_check` gives it the type its place or the operand beside it has, or reports that nothing does.
//! 4. `shift_check` chooses the declaration of a shift whose operands have their types, over scalars and vectors.

use super::clauses::requirement_missed;
use super::integers::Operand;
use super::operators::operators_find;
use super::uses::Scratch;
use super::{BodyChecker, Implementation, Type, prelude_broken};
use crate::database::{self as queries, Declaration};
use crate::diagnostic::{Applicability, Code, Diagnostic, Span};
use crate::exact::Form;
use crate::lang::Scalar;
use crate::syntax::{NodeIndex, NodeKind};

/// The operators beside the shifts whose operands and result are of one type, so that the type of their place is the
/// type of both operands.
const ONE_TYPE_OPERATORS: &[&str] = &["+", "-", "*", "/", "%", "&", "|", "^"];

/// An operator without a type: a shift of an untyped number, or an operator over such shifts and untyped numbers alone.
#[derive(Clone, Copy)]
pub(super) struct OpenOperator {
    left: Operand,
    right: Operand,
    operator: NodeIndex,
}

/// Which operand of a shift no declaration takes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refused {
    Value,
    Count,
}

pub(super) fn is_shift(symbol: &str) -> bool {
    matches!(symbol, "<<" | ">>")
}

impl BodyChecker<'_> {
    // ------------------------------------------------------------------------------------------------ without a type

    /// An operand, or the open operator that the parentheses it is written in hold.
    pub(super) fn paren_open(&mut self, operand: Operand) -> Operand {
        let Operand::Node(node) = operand else { return operand };
        let Some(chain) = self.shifting_chain(node) else { return operand };
        match self.chain_operand(chain, None) {
            waiting @ (Operand::Open(_) | Operand::Use(_)) => waiting,
            inner => {
                let checked = self.operand_place(inner, None);
                Operand::Checked(self.value_place(checked, self.view.span(node), None))
            }
        }
    }

    /// The chain in the parentheses `node` when a shift stands in it, at any depth of parentheses.
    fn shifting_chain(&self, node: NodeIndex) -> Option<NodeIndex> {
        let chain = self.node_named(node.into()).filter(|&chain| self.view.kind(chain) == NodeKind::Chain)?;
        // A template's operand has the type its parameter declares, R-272.
        if self.operand_type(node).is_some() || self.operand_type(chain).is_some() {
            return None;
        }
        let holds_shift = |part: NodeIndex| match self.view.kind(part) {
            NodeKind::Operator => is_shift(self.view.token_text(part)),
            NodeKind::Paren => self.shifting_chain(part).is_some(),
            _ => false,
        };
        self.view.children(chain).into_iter().any(holds_shift).then_some(chain)
    }

    /// `left symbol right` as an operand that waits for its type; `None` where an operand gives it one.
    pub(super) fn open_operator_add(
        &mut self,
        left: Operand,
        right: Operand,
        symbol: &str,
        operator: NodeIndex,
    ) -> Option<Operand> {
        let is_open = |operand: Operand| matches!(operand, Operand::Open(_));
        let waits = if is_shift(symbol) {
            self.awaits_type(left) && !self.is_shift_attached(symbol, right, operator)
        } else {
            ONE_TYPE_OPERATORS.contains(&symbol)
                && (is_open(left) || is_open(right))
                && self.awaits_type(left)
                && self.awaits_type(right)
        };
        if !waits {
            return None;
        }
        // A count that has a type keeps it, whatever the shift's becomes.
        let right = if self.awaits_type(right) { right } else { Operand::Checked(self.operand_value(right, None)) };
        self.open_operators.push(OpenOperator { left, right, operator });
        Some(Operand::Open(self.open_operators.len() as u32 - 1))
    }

    /// Whether an operand is an untyped integer or an operator that waits itself.
    pub(super) fn awaits_type(&self, operand: Operand) -> bool {
        match operand {
            Operand::Open(_) => true,
            operand => {
                let Ok(value) = self.operand_untyped_value(operand) else { return false };
                value.number().is_some_and(|number| number.form == Form::Integer)
            }
        }
    }

    /// An open operator into the type its place wants, which every untyped number below it takes.
    pub(super) fn open_operator_check(&mut self, open: u32, wanted: Option<Type>) -> u32 {
        let tree = self.open_tree(open);
        let Some(wanted) = wanted else { return self.open_operator_untyped(&tree) };
        if wanted.is_error() {
            return self.error_expression();
        }
        // Each operator after its operands, without recursion, since a chain has any length.
        let mut checked: Scratch<u32> = Scratch::new();
        for &index in &tree {
            let OpenOperator { left, right, operator } = self.open_operators[index as usize];
            let [left, right] = [left, right].map(|operand| match operand {
                Operand::Open(inner) => {
                    let position = tree.binary_search(&inner).expect("an operator's open operand is in its tree");
                    checked[position]
                }
                operand => self.operand_place(operand, Some(wanted)),
            });
            let symbol = self.view.token_text(operator);
            checked.push(self.binary_values_check(left, right, symbol, operator));
        }
        checked.pop().expect("a tree holds its root")
    }

    /// The indices of an open operator and of every one below it, each after its operands, as they were added.
    fn open_tree(&self, root: u32) -> Scratch<u32> {
        let mut tree: Scratch<u32> = Scratch::new();
        tree.push(root);
        let mut next = 0;
        while let Some(&index) = tree.get(next) {
            let OpenOperator { left, right, .. } = self.open_operators[index as usize];
            for operand in [left, right] {
                if let Operand::Open(inner) = operand {
                    tree.push(inner);
                }
            }
            next += 1;
        }
        tree.sort_unstable();
        tree
    }

    /// The error of an open operator where nothing is expected, at its first shift of an untyped number, whose fix
    /// writes that number's type, R-116.
    fn open_operator_untyped(&mut self, tree: &[u32]) -> u32 {
        let shifts_number = |open: &OpenOperator| {
            is_shift(self.view.token_text(open.operator)) && !matches!(open.left, Operand::Open(_))
        };
        let first = tree.iter().map(|&index| self.open_operators[index as usize]).find(shifts_number);
        let first = first.expect("an open operator stands over a shift of an untyped number");
        let value = self.operand_untyped_value(first.left).ok();
        let is_typed = value.and_then(|value| value.number()?.integer(Scalar::U64).ok()).is_some();
        let written = self.untyped_written(first.left).filter(|_| is_typed);
        let error = self.shift_untyped_error(first.operator, written);
        self.body.diagnostics.push(error);
        self.error_expression()
    }

    /// The error of a shift of an untyped number that nothing gives a type, `written` the number's place and text where
    /// a `u64` holds it.
    pub(super) fn shift_untyped_error(&self, operator: NodeIndex, written: Option<(Span, &str)>) -> Diagnostic {
        let symbol = self.view.token_text(operator);
        let message = format!("nothing here gives this `{symbol}` a type: the number it shifts is untyped");
        let error =
            Diagnostic::error(Code::TypeUnstated, message).with_primary(self.view.token_span(operator), "of no type");
        let Some((span, number)) = written else {
            return error.with_help(format!("write the number's type, `u64.(1) {symbol} ...`"));
        };
        let typed = format!("u64.({number})");
        error.with_help(format!("write the number's type, `{typed} {symbol} ...`")).with_edit(
            Applicability::Certain,
            span,
            typed,
        )
    }

    // --------------------------------------------------------------------------------------------------- with a type

    /// `value symbol count` through the shift `language/core` declares for the value's type, or, over a vector, for its
    /// lane type, R-045, lane by lane.
    pub(super) fn shift_check(&mut self, operands: [u32; 2], symbol: &str, operator: NodeIndex) -> u32 {
        let [value, count] = operands;
        let (value_type, count_type) = (self.type_of(value), self.type_of(count));
        // An operand of `noreturn` leaves the choice to the other, R-282's.
        if value_type.is_never(self.db) || count_type.is_never(self.db) {
            return self.value_waits("P2");
        }
        let Some((value_read, declaration)) = self.shift_find(symbol, value_type) else {
            return self.shift_error(symbol, [value_type, count_type], Refused::Value, operator);
        };
        let signature = queries::declaration_signature(self.db, declaration);
        let Some(count_read) = self.count_find(count_type, value_read, declaration) else {
            return self.shift_error(symbol, [value_type, count_type], Refused::Count, operator);
        };
        let Some(function) = signature.function() else { return self.error_expression() };
        let Implementation::Intrinsic(intrinsic) = function.implementation else { harness::not_supported("P2") };
        self.body.converted[value as usize] = value_read;
        self.body.converted[count as usize] = count_read;
        self.lanes_intrinsic(intrinsic, &operands, value_read, self.view.start(operator))
    }

    /// Whether `std/core` has a shift of `symbol` over a value of one type by a count of the other, over lanes too.
    pub(super) fn shift_takes(&self, symbol: &str, value: Type, count: Type) -> bool {
        let Some((value_read, declaration)) = self.shift_find(symbol, value) else { return false };
        self.count_find(count, value_read, declaration).is_some()
    }

    /// The type a shifted value stands as and the shift declared for it or for its lanes.
    fn shift_find(&self, symbol: &str, value_type: Type) -> Option<(Type, Declaration)> {
        let any_count = Type::parameter(self.db, 0);
        self.operand_stands(value_type).find_map(|read| {
            let (found, _) = operators_find(self.db, symbol, self.lane_type(read), any_count);
            found.first.map(|(declaration, _)| (read, declaration))
        })
    }

    /// The type a count stands as: an unsigned integer that meets what the shift requires, R-116, or for a vector of
    /// values a vector of as many such counts. The shape `Unsigned` alone does not say so, since a program attaches its
    /// operators to a type of its own.
    fn count_find(&self, count_type: Type, value_type: Type, shift: Declaration) -> Option<Type> {
        let signature = queries::declaration_signature(self.db, shift);
        let files = [self.scope.file, shift.file(self.db)];
        self.operand_stands(count_type).find(|&read| {
            let is_shaped = match (read.as_lanes(self.db), value_type.as_lanes(self.db)) {
                (None, _) => true,
                (Some(counts), Some(values)) => counts.count == values.count && !counts.is_matrix(),
                (Some(_), None) => false,
            };
            let counted = self.lane_type(read);
            let is_unsigned = counted.as_scalar().is_some_and(|scalar| scalar.is_integer() && !scalar.is_signed());
            is_shaped
                && is_unsigned
                && requirement_missed(self.db, files, &signature.requirements, &[counted]).is_none()
        })
    }

    /// Whether a value counts a shift that `std/core` declares: an unsigned integer, itself or read, or one that never
    /// returns.
    pub(super) fn is_shift_count(&self, count: Type) -> bool {
        let scalar = self.scalar_read(count).and_then(Type::as_scalar);
        count.is_never(self.db) || scalar.is_some_and(|scalar| scalar.is_integer() && !scalar.is_signed())
    }

    /// The types an operand may stand as, its own first, a pointer also as what it points to, R-283.
    fn operand_stands(&self, written: Type) -> impl Iterator<Item = Type> + use<> {
        [written].into_iter().chain(self.operand_reads(written))
    }

    /// A vector's lane type, any other type itself.
    fn lane_type(&self, written: Type) -> Type {
        let lanes = written.as_lanes(self.db).filter(|lanes| !lanes.is_matrix());
        lanes.map_or(written, |lanes| Type::scalar(lanes.lane))
    }

    /// The error of a count that no shift of `std/core` takes, though it has one for the value.
    pub(super) fn shift_count_report(&mut self, symbol: String, types: [Type; 2], operator: NodeIndex) {
        self.shift_error(&symbol, types, Refused::Count, operator);
    }

    fn shift_error(&mut self, symbol: &str, types: [Type; 2], refused: Refused, operator: NodeIndex) -> u32 {
        if prelude_broken(self.db) {
            return self.error_expression();
        }
        let [value, count] = types.map(|written| self.name(written));
        let is_signed = self.lane_type(types[0]).as_scalar().is_some_and(Scalar::is_signed);
        let why = match refused {
            Refused::Count => "; a count is of any unsigned type, and beside a vector one or as many as it has lanes",
            Refused::Value if is_signed => {
                "; a signed value shifts as its bits, `math.bits(x)`, or keeps its sign in \
                 `math.shift_right_arithmetic(x, n)`"
            }
            Refused::Value => "",
        };
        let message = format!("no operator `{symbol}` takes `{value}` and `{count}`{why}");
        self.error(Code::OperatorUnknown, message, self.view.token_span(operator), "this operator");
        self.error_expression()
    }
}
