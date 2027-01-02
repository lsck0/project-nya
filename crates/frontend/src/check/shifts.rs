//! The shifts, R-116: a count is of any unsigned type and never joins the value it shifts, so the value alone gives a
//! shift its type. `1 << n` has no such value, and waits for the type of its place, R-282. For the operators of a body:
//!
//! 1. `untyped_operator_open` keeps an operator that waits, and `operator_build` gives it the type that its place or
//!    the operand beside it has.
//! 2. `shift_untyped_error` says that nothing does.
//! 3. `shift_check` chooses the declaration of a shift whose operands have their types, over scalars and vectors.

use super::clauses::requirement_missed;
use super::integers::Operand;
use super::open_values::{OpenGroup, OpenPart, is_number};
use super::operator_uses::{COMPARISONS, CORE_SYMBOLS, OperandRead, OperatorWritten};
use super::operators::operators_find;
use super::uses::{Argument, Scratch, UseName, is_integer, row_count};
use super::{BodyChecker, Implementation, Owner, Type, prelude, prelude_broken};
use crate::database::{self as queries, Declaration};
use crate::diagnostic::{Applicability, Code, Diagnostic};
use crate::exact::FoldValue;
use crate::lang::Scalar;
use crate::precedence::FoldRef;
use crate::syntax::NodeIndex;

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

    /// An operator of the language that does not fold over operands that are untyped, `0.5 * (if c { 1.0 } else { 2.0 })`
    /// or `1 +% 2`, which is as untyped as they are, R-061, R-261, and a shift of one, `1 << n`, whose count may have a
    /// type, R-116.
    /// A comparison of two is a `b8`, so they take their default. A character beside such operands counts as its scalar
    /// value, R-100. `None` where an operand gives a type or is no number.
    pub(super) fn untyped_operator_open(
        &mut self,
        operands: &[OperandRead],
        root: FoldRef,
        written: OperatorWritten<'_>,
    ) -> Option<Operand> {
        let OperatorWritten { name: symbol, operator } = written;
        let is_untyped = |read: &OperandRead| self.is_untyped_operand(read.operand);
        let is_typed = |read: &OperandRead| !is_untyped(read) && !self.is_operand_ending(read.operand);
        let is_counted = is_shift(symbol) && is_untyped(&operands[0]) && is_typed(&operands[1]);
        let is_open = operands.iter().all(is_untyped);
        if !CORE_SYMBOLS.contains(&symbol)
            || !(is_open || is_counted)
            || is_counted && self.is_shift_attached(symbol, operands[1].operand, operator)
        {
            return None;
        }
        let mut parts: Scratch<OpenPart> = Scratch::new();
        let mut numbers: Scratch<OpenPart> = Scratch::new();
        for &read in &operands[..operands.len() - usize::from(is_counted)] {
            let part = OpenPart { node: read.side, argument: self.operand_argument(read, operator) };
            parts.push(part);
            if matches!(self.operand_untyped_value(read.operand), Ok(FoldValue::Character(_))) {
                continue;
            }
            let default = self.open_default(part);
            if !self.is_open_number(part, default) || is_shift(symbol) && !default.is_none_or(is_integer) {
                return None;
            }
            numbers.push(part);
        }
        if is_counted {
            // A count that has a type keeps it, whatever the shift's becomes.
            let count = self.operand_value(operands[1].operand, None);
            parts.push(OpenPart { node: operands[1].side, argument: Argument::Value(count) });
        }
        let is_told = parts.iter().all(|&part| self.open_default(part).is_some());
        let of_characters = numbers.is_empty().then_some(Type::scalar(Scalar::S32));
        let variable = numbers.iter().find_map(|part| self.range_variable_in(part.argument));
        self.range_variables_join(&numbers);
        let default = if is_shift(symbol) {
            // That of the number it moves, where a use told the type of a variable in it.
            let moved = parts.first().filter(|moved| self.reads_range_variable(moved.argument));
            moved.and_then(|&moved| self.open_default(moved)).filter(|&moved| self.is_shift_count(moved))
        } else {
            self.operands_default(&numbers).or(of_characters).filter(|_| is_told)
        };
        let is_whole = |part: OpenPart| self.open_default(part).is_some_and(is_integer);
        if !default.is_none_or(is_integer)
            && parts.iter().any(|&part| is_whole(part) && self.divides_whole(part.argument))
        {
            return None;
        }
        let operands = self.parts_push(&parts);
        let group = self.group_push(OpenGroup::Operator { operator, operands, default, variable });
        if COMPARISONS.contains(&symbol) {
            let around = std::mem::replace(&mut self.ranges.is_default, true);
            let compared = self.operator_build(group, default);
            self.ranges.is_default = around;
            return Some(Operand::Checked(compared));
        }
        Some(Operand::Group { node: root, group })
    }

    /// The type that untyped operands take where nothing else says one: the variables of untyped ranges among them the one
    /// that theirs join in, R-031, and without one that of their defaults. Where neither of two widens to the other it is
    /// the first, and the operator is the mistake.
    fn operands_default(&self, operands: &[OpenPart]) -> Option<Type> {
        let of_variables = operands.iter().filter(|part| self.reads_range_variable(part.argument));
        let joined = of_variables
            .filter_map(|&part| self.open_default(part))
            .reduce(|found, other| if found.widens_to(other) { other } else { found });
        joined.or_else(|| self.defaults_join(operands.iter().copied()))
    }

    /// Whether an open value of the type `default`, if it has one, is a number.
    pub(super) fn is_open_number(&self, part: OpenPart, default: Option<Type>) -> bool {
        let is_operator = matches!(part.argument, Argument::Group(group) if self.is_operator_group(group));
        let is_taken = || is_operator || self.open_takes(part, Type::scalar(Scalar::U64), false);
        default.map_or_else(is_taken, |default| is_number(self.db, default))
    }

    /// Whether an open value divides whole numbers, `({ 5 }) / 2`, whose quotient is another over floats, R-261.
    pub(super) fn divides_whole(&self, argument: Argument) -> bool {
        let Argument::Group(group) = argument else { return false };
        let is_division = |&below: &u32| {
            let OpenGroup::Operator { operator, default, .. } = self.open_values.groups[below as usize] else {
                return false;
            };
            self.view.token_text(operator) == "/" && default.is_none_or(is_integer)
        };
        self.operator_tree(group).iter().any(is_division)
            || self.group_parts(group).iter().any(|part| self.divides_whole(part.argument))
    }

    fn is_operator_group(&self, group: u32) -> bool {
        matches!(self.open_values.groups[group as usize], OpenGroup::Operator { .. })
    }

    /// Whether a shift of an untyped number may be one that a program declares: one of any integer, a free one, or one
    /// attached to the type of its count.
    fn is_shift_attached(&mut self, symbol: &str, count: Operand, operator: NodeIndex) -> bool {
        let name = UseName::operator(symbol);
        let mut owners = [Some(Owner::Free), None];
        if let Operand::Checked(count) = count {
            owners[1] = Owner::of(self.db, self.pointee_or_self(self.type_of(count)));
        }
        self.is_attached_to_integer(&name, operator)
            || owners.into_iter().flatten().any(|owner| self.is_attached_beside_core(owner, &name, operator))
    }

    /// The range of the operands of an operator, an empty one for a tuple and branches.
    pub(super) fn operator_operands(&self, group: u32) -> [u32; 2] {
        let OpenGroup::Operator { operands, .. } = self.open_values.groups[group as usize] else { return [0, 0] };
        operands
    }

    /// An open operator and every one below it, each after its operands, as they were added; without recursion, since a
    /// chain has any length.
    pub(super) fn operator_tree(&self, root: u32) -> Scratch<u32> {
        let mut tree: Scratch<u32> = Scratch::new();
        tree.push(root);
        let mut next = 0;
        while let Some(&group) = tree.get(next) {
            let group_of =
                |part: &OpenPart| if let Argument::Group(below) = part.argument { Some(below) } else { None };
            let below = self.parts(self.operator_operands(group)).iter().filter_map(group_of);
            tree.extend(below.filter(|&below| self.is_operator_group(below)));
            next += 1;
        }
        tree.sort_unstable();
        tree
    }

    /// The type of each operator of a tree whose root is of the type `written`: the same, or by default its own where it
    /// reads the variable of an untyped range.
    fn operator_types(&self, tree: &[u32], written: Option<Type>) -> Scratch<Option<Type>> {
        let mut types: Scratch<Option<Type>> = tree.iter().map(|_| written).collect();
        if !self.ranges.is_default {
            return types;
        }
        for index in (0..tree.len()).rev() {
            if let OpenGroup::Operator { default: Some(default), variable: Some(_), .. } =
                self.open_values.groups[tree[index] as usize]
            {
                types[index] = Some(default);
            }
            for part in self.parts(self.operator_operands(tree[index])) {
                if let Argument::Group(below) = part.argument
                    && let Ok(below) = tree.binary_search(&below)
                {
                    types[below] = types[index];
                }
            }
        }
        types
    }

    /// An open operator and those below it, each operand as a value of the type `written`, but a count that has a type.
    /// By default the variable of an untyped range keeps its own type and the numbers beside it take that, R-261.
    pub(super) fn operator_build(&mut self, root: u32, written: Option<Type>) -> u32 {
        let tree = self.operator_tree(root);
        let wanted = self.operator_types(&tree, written);
        let mut built: Scratch<u32> = Scratch::new();
        for (&group, &written) in tree.iter().zip(wanted.iter()) {
            let OpenGroup::Operator { operator, operands, .. } = self.open_values.groups[group as usize] else {
                panic!("a tree of operators holds no other group")
            };
            let symbol = self.view.token_text(operator);
            let mut values: Scratch<u32> = Scratch::new();
            for position in operands[0]..operands[1] {
                let part = self.open_values.parts[position as usize];
                values.push(if let Argument::Value(count) = part.argument {
                    count
                } else if let Argument::Group(below) = part.argument
                    && let Ok(index) = tree.binary_search(&below)
                {
                    built[index]
                } else if written.is_none() && is_shift(symbol) {
                    let error = self.shift_untyped_error(operator, part.node);
                    self.body.diagnostics.push(error);
                    return self.error_expression();
                } else {
                    let is_own = self.ranges.is_default && self.reads_range_variable(part.argument);
                    self.open_value(part, written.filter(|_| !is_own))
                });
            }
            let value = match values[..] {
                [left, right] => self.binary_values_check(left, right, symbol, operator),
                _ => self.prefix_operator_check(values[0], symbol, operator),
            };
            // Where nothing says a type, the first shift alone is told.
            if written.is_none() && self.type_of(value).is_error() {
                return value;
            }
            built.push(value);
        }
        *built.last().expect("a tree holds its root")
    }

    /// A shift of an untyped number that is a whole statement, R-116: no place gives it a type, whichever of the shifts
    /// that a program declares it means.
    pub(super) fn shift_untyped_report(&mut self, root: u32) -> u32 {
        let checked = &self.uses[root as usize];
        let error = self.shift_untyped_error(checked.site.named, checked.nodes[0]);
        let core = prelude(self.db);
        let is_declared = |&fit: &u32| {
            let candidate = checked.fits[fit as usize].candidate.map(|index| &checked.candidates[index]);
            candidate.is_some_and(|candidate| Some(candidate.declaration.file(self.db)) != core)
        };
        let declared: Scratch<u32> = (0..row_count(checked.fits.len())).filter(is_declared).collect();
        let error = self.fits_named(error, checked, &declared);
        self.body.diagnostics.push(error);
        self.error_expression()
    }

    /// The error of a shift of the untyped number `shifted` that nothing gives a type.
    fn shift_untyped_error(&self, operator: NodeIndex, shifted: FoldRef) -> Diagnostic {
        let written = self.tree_written(shifted).filter(|_| self.number_fits(shifted, Scalar::U64));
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
    /// lane type, R-045, lane by lane. A distinct number shifts and counts as its base does, and the shifted one is again
    /// of its type, R-033.
    pub(super) fn shift_check(&mut self, operands: [u32; 2], symbol: &str, operator: NodeIndex) -> u32 {
        let [value, count] = operands;
        let (value_type, count_type) = (self.type_of(value), self.type_of(count));
        let Some((value_read, declaration)) = self.shift_find(symbol, value_type) else {
            return self.shift_error(symbol, [value_type, count_type], Refused::Value, operator);
        };
        let signature = queries::declaration_signature(self.db, declaration);
        let Some(count_read) = self.count_find(count_type, value_read, declaration) else {
            return self.shift_error(symbol, [value_type, count_type], Refused::Count, operator);
        };
        let Some(function) = signature.function() else { return self.error_expression() };
        let Implementation::Intrinsic(intrinsic) = function.implementation else { harness::not_supported("P2") };
        let shifted_type = self.number_base(value_read);
        let operands = [self.number_read(value, value_read, operator), self.number_read(count, count_read, operator)];
        let site = self.view.start(operator);
        let shifted = self.lanes_intrinsic(intrinsic, &operands, shifted_type, site);
        if shifted_type == value_read { shifted } else { self.same_bytes_push(shifted, value_read, site) }
    }

    /// An operand that stands as `read`, as a value of the number that `read` is.
    fn number_read(&mut self, operand: u32, read: Type, operator: NodeIndex) -> u32 {
        let base = self.number_base(read);
        let is_pointed = base != read && self.type_of(operand) != read;
        let operand = if is_pointed { self.pointee_of(operand, operator) } else { operand };
        self.body.converted[operand as usize] = base;
        operand
    }

    /// The number type that a distinct one is, R-033, any other type itself.
    fn number_base(&self, written: Type) -> Type {
        written.distinct_base(self.db).unwrap_or(written)
    }

    /// Whether `language/core` has a shift of `symbol` over a value of one type by a count of the other, over lanes
    /// too.
    pub(super) fn shift_takes(&self, symbol: &str, value: Type, count: Type) -> bool {
        let Some((value_read, declaration)) = self.shift_find(symbol, value) else { return false };
        self.count_find(count, value_read, declaration).is_some()
    }

    /// The type a shifted value stands as and the shift declared for it or for its lanes.
    fn shift_find(&self, symbol: &str, value_type: Type) -> Option<(Type, Declaration)> {
        let any_count = Type::parameter(self.db, 0);
        self.operand_stands(value_type).find_map(|read| {
            let (found, _) = operators_find(self.db, symbol, self.lane_type(self.number_base(read)), any_count);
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
            let counted = self.lane_type(self.number_base(read));
            let is_unsigned = counted.as_scalar().is_some_and(|scalar| scalar.is_integer() && !scalar.is_signed());
            is_shaped
                && is_unsigned
                && requirement_missed(self.db, files, &signature.requirements, &[counted]).is_none()
        })
    }

    /// Whether a value counts a shift that `language/core` declares: an unsigned integer, itself or read, or one that
    /// never returns.
    pub(super) fn is_shift_count(&self, count: Type) -> bool {
        let scalar = self.scalar_read(count).and_then(Type::as_scalar);
        count.is_never(self.db) || scalar.is_some_and(|scalar| scalar.is_integer() && !scalar.is_signed())
    }

    /// The types an operand may stand as, its own first, a pointer also as what it points to, R-283.
    pub(super) fn operand_stands(&self, written: Type) -> impl Iterator<Item = Type> + use<> {
        [written].into_iter().chain(self.operand_reads(written))
    }

    /// A vector's lane type, any other type itself.
    fn lane_type(&self, written: Type) -> Type {
        let lanes = written.as_lanes(self.db).filter(|lanes| !lanes.is_matrix());
        lanes.map_or(written, |lanes| Type::scalar(lanes.lane))
    }

    /// The error of a count that no shift of `language/core` takes, though it has one for the value.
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
