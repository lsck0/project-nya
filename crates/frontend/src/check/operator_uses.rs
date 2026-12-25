//! The operators whose choice the types of their operands leave open, R-192: those over a type a program declares, a
//! symbol that `std/core` does not have, two widths that join, and operands that wait themselves. The others are
//! `binary_symbol_check`'s, which finds the one operator of `std/core` by its operands' types alone. For one use:
//!
//! 1. `operand_reach` checks each operand that has a type of its own, and leaves the others.
//! 2. `is_choice_open` says whether the choice is one of here.
//! 3. `operand_argument` takes each operand as the argument of a use, a value by its place.
//! 4. `operator_candidates` collects what the operands' types attach under the name and the free operators beside it.
//! 5. `use_check` of `uses.rs` chooses among them.
//!
//! `form_operand` takes a form of words, `raise price by 3`, the same way, and `named_operator_call` a call of a free
//! operator by its name, `(_ + _)(a, b)`, whose arguments pass as any call's do.

use super::calls::{Candidate, Receiver, is_postfix_operator};
use super::integers::Operand;
use super::operators::{attached_beside_core, operator_form, operator_key, operator_name_key};
use super::shifts::is_shift;
use super::uses::{Argument, CallSite, GivenTypes, Use, UseForm, is_integer};
use super::{BodyChecker, Owner, Type, name_lost};
use crate::database::SourceFile;
use crate::diagnostic::Code;
use crate::lang::Scalar;
use crate::precedence::FoldRef;
use crate::syntax::{NodeIndex, NodeKind};

/// The symbols that `std/core` declares over the scalars, R-116.
const CORE_SYMBOLS: &[&str] =
    &["+", "-", "*", "/", "%", "&", "|", "^", "~", "<<", ">>", "==", "!=", "<", "<=", ">", ">="];

/// Whether a program attaches an operator of one name to an owner.
#[derive(Clone, Copy)]
pub(super) struct OwnerAsked {
    owner: Owner,
    is_attached: bool,
}

/// An operand with the tree it was folded from.
#[derive(Clone, Copy)]
struct OperandRead {
    operand: Operand,
    side: FoldRef,
}

impl BodyChecker<'_> {
    /// `left symbol right` as an operand, which waits where its operands leave several operators.
    pub(super) fn binary_symbol_operand(
        &mut self,
        operands: [Operand; 2],
        sides: [FoldRef; 2],
        symbol: &str,
        operator: NodeIndex,
    ) -> Operand {
        let [left, right] = operands.map(|operand| self.operand_reach(operand));
        let read = [OperandRead { operand: left, side: sides[0] }, OperandRead { operand: right, side: sides[1] }];
        if let (Operand::Checked(left), Operand::Checked(right)) = (left, right)
            && [left, right].into_iter().all(|value| self.type_of(value).is_never(self.db))
        {
            // The left one ends the path, so nothing evaluates the right one.
            self.unreached.push(right);
            return Operand::Checked(left);
        }
        // What stands beside an operand in error is not judged, since the operator might have told what it means.
        if self.is_operand_in_error(left) || self.is_operand_in_error(right) {
            for waiting in [left, right].into_iter().filter(|operand| !matches!(operand, Operand::Use(_))) {
                self.operand_alone(waiting);
            }
            return Operand::Checked(self.error_expression());
        }
        let form = if is_shift(symbol) { UseForm::Shift } else { UseForm::Operator };
        let chosen = self.operator_use(&operator_key(symbol), form, &read, operator);
        chosen.unwrap_or_else(|| Operand::Checked(self.binary_symbol_check(left, right, symbol, operator)))
    }

    /// `symbol operand` as an operand, `None` for the operator of `std/core` that `prefix_operator_check` finds.
    pub(super) fn prefix_symbol_operand(
        &mut self,
        operand: Operand,
        side: FoldRef,
        symbol: &str,
        operator: NodeIndex,
    ) -> Option<Operand> {
        self.operator_use(
            &operator_name_key(&format!("({symbol} _)")),
            UseForm::Operator,
            &[OperandRead { operand, side }],
            operator,
        )
    }

    /// `operand symbol` as an operand where the operand has no type yet, `None` for one that has: `postfix_operator_call`
    /// takes that one, and an operator whose result is a `Branch` too, whose value its `switch` takes apart, R-215.
    pub(super) fn postfix_symbol_operand(
        &mut self,
        operand: Operand,
        side: FoldRef,
        symbol: &str,
        operator: NodeIndex,
    ) -> Option<Operand> {
        if matches!(operand, Operand::Checked(_)) {
            return None;
        }
        let name = operator_name_key(&format!("(_ {symbol})"));
        self.operator_use(&name, UseForm::Operator, &[OperandRead { operand, side }], operator)
    }

    /// An operator over operands already reached, `None` where the choice is not one of here or nothing is declared
    /// under the name.
    fn operator_use(
        &mut self,
        name: &str,
        form: UseForm,
        operands: &[OperandRead],
        operator: NodeIndex,
    ) -> Option<Operand> {
        if !self.is_choice_open(name, operands, operator) {
            return None;
        }
        let checked = self.operands_use(name, form, operands, operator);
        // A `Branch` is taken apart by the `switch` that `postfix_operator_call` builds, which a use that waits lacks.
        let yields_branch = |candidate: &Candidate| {
            let function = candidate.signature.function();
            function.is_some_and(|function| self.is_branch(function.result))
        };
        if is_postfix_operator(name) && checked.candidates.iter().any(yields_branch) {
            return None;
        }
        if self.is_argument_in_error(&checked) {
            return Some(Operand::Checked(self.error_expression()));
        }
        let given = self.arguments_given(&checked);
        // The language compares the values of an enum itself, R-110, where no declared operator takes them.
        if self.is_enum_comparison(name, &given) && self.fits_find(&checked, &given, None, &mut Vec::new()).is_empty() {
            return None;
        }
        if !checked.candidates.is_empty() {
            return Some(self.use_check(checked, None));
        }
        if !self.is_refused_whatever_waits(&checked, &given) {
            return None;
        }
        if let Some(phase) = self.operator_phase(&checked, &given) {
            return Some(Operand::Checked(self.value_waits(phase)));
        }
        self.operands_refused_report(&checked, &given);
        Some(Operand::Checked(self.error_expression()))
    }

    fn is_enum_comparison(&self, name: &str, given: &[GivenTypes]) -> bool {
        let is_comparison = matches!(name.trim_matches('_'), "==" | "!=" | "<" | "<=" | ">" | ">=");
        is_comparison && given.iter().flatten().any(|&written| self.enum_of_value(written).is_some())
    }

    /// Whether an operator that nothing is attached for has an operand that waits, and none that has lanes, the one type
    /// here that the language itself gives operators.
    fn is_refused_whatever_waits(&self, checked: &Use, given: &[GivenTypes]) -> bool {
        let waits = checked.arguments.iter().any(|argument| matches!(argument, Argument::Use(_)));
        waits && !given.iter().flatten().any(|&written| self.lanes_read(written).is_some())
    }

    fn is_operand_in_error(&self, operand: Operand) -> bool {
        matches!(operand, Operand::Checked(value) if self.type_of(value).is_error())
    }

    /// The use of an operator over its operands, with what it may mean.
    fn operands_use(&mut self, name: &str, form: UseForm, operands: &[OperandRead], operator: NodeIndex) -> Use {
        let nodes: Vec<FoldRef> = operands.iter().map(|read| read.side).collect();
        let arguments: Vec<Argument> = operands.iter().map(|&read| self.operand_argument(read, operator)).collect();
        let span = self.view.token_span(operator);
        Use {
            form,
            name: name.to_owned(),
            candidates: self.operator_candidates(name, &arguments, &nodes, operator),
            types: Vec::new(),
            nodes,
            arguments,
            site: CallSite { named: operator, span, trap: span.start },
            writing: false,
            node: None,
            fits: Vec::new(),
        }
    }

    /// `raise price by 3`: a form of words that a function declares, R-192, which the expansion left as it is written.
    pub(super) fn form_operand(&mut self, node: NodeIndex) -> Operand {
        let mut name = String::from("(");
        let mut sides: Vec<FoldRef> = Vec::new();
        for part in self.view.children(node) {
            name.push(' ');
            match self.view.kind(part) {
                NodeKind::Word => name.push_str(self.view.text(part)),
                _ => {
                    name.push('_');
                    sides.push(FoldRef::syntax(part));
                }
            }
        }
        let name = operator_name_key(&format!("{name})"));
        let mut read: Vec<OperandRead> = Vec::with_capacity(sides.len());
        for side in sides {
            let operand = self.fold_operand(side, None);
            read.push(OperandRead { operand: self.operand_reach(operand), side });
        }
        let chosen = self.operator_use(&name, UseForm::Operator, &read, node);
        chosen.unwrap_or_else(|| Operand::Checked(self.form_missing_report(&name, &read, node)))
    }

    /// The error of a form that nothing is declared for over the types of its operands.
    fn form_missing_report(&mut self, name: &str, operands: &[OperandRead], node: NodeIndex) -> u32 {
        let is_error = |read: &OperandRead| match read.operand {
            Operand::Checked(value) => self.type_of(value).is_error(),
            _ => false,
        };
        if !operands.iter().any(is_error) && !name_lost(self.db, self.scope.file, "_") {
            let checked = self.operands_use(name, UseForm::Operator, operands, node);
            let given = self.arguments_given(&checked);
            self.operands_refused_report(&checked, &given);
        }
        self.error_expression()
    }

    /// The name of the free operator that a node writes, `(_ + _)`, `None` for any other node.
    pub(super) fn free_operator_named(&self, node: NodeIndex) -> Option<String> {
        let node = self.node_named(node.into()).filter(|&node| self.view.kind(node) == NodeKind::OperatorName)?;
        self.operator_named(node)
    }

    /// The name that an operator's name, `(_ + _)` or `Price.(_ + _)`, is found by.
    pub(super) fn operator_named(&self, node: NodeIndex) -> Option<String> {
        let written = match self.view.kind(node) {
            NodeKind::OperatorName => node,
            NodeKind::MemberOperator => self.view.slot(node, 1)?,
            _ => return None,
        };
        Some(operator_name_key(self.view.text(written)))
    }

    /// `(_ + _)(a, b)`, whose operators the types of its arguments find.
    pub(super) fn named_operator_call(
        &mut self,
        name: &str,
        operands: &[FoldRef],
        callee: NodeIndex,
        expected: Option<Type>,
    ) -> Operand {
        let span = self.view.span(callee);
        let arguments: Vec<Argument> = operands.iter().map(|&operand| self.argument_read(operand)).collect();
        let checked = Use {
            form: UseForm::Call,
            name: name.to_owned(),
            candidates: self.operator_candidates(name, &arguments, operands, callee),
            types: Vec::new(),
            nodes: operands.to_vec(),
            arguments,
            site: CallSite { named: callee, span, trap: span.start },
            writing: false,
            node: None,
            fits: Vec::new(),
        };
        if self.is_argument_in_error(&checked) {
            return Operand::Checked(self.error_expression());
        }
        if checked.candidates.is_empty() {
            if !name_lost(self.db, self.scope.file, "_") {
                let message = format!("no operator `{}` takes these operands", operator_form(name));
                self.error(Code::OperatorUnknown, message, span, "not found");
            }
            return Operand::Checked(self.error_expression());
        }
        self.use_check(checked, expected)
    }

    /// The error of `Price.(_ + _)` where nothing of the name is attached to the type.
    pub(super) fn attached_operator_missing_report(&mut self, node: NodeIndex) {
        let (Some(owner), Some(operator)) = (self.view.slot(node, 0), self.view.slot(node, 1)) else { return };
        let written = self.type_read(owner);
        if written.is_error() || name_lost(self.db, self.scope.file, "_") {
            return;
        }
        let message = format!("no operator `{}` is attached to `{}`", self.view.text(operator), self.name(written));
        self.error(Code::OperatorUnknown, message, self.view.span(operator), "not found");
    }

    /// An operand with a type of its own, checked, or a use that waits; one that takes its type from the choice is left.
    pub(super) fn operand_reach(&mut self, operand: Operand) -> Operand {
        match operand {
            Operand::Node(node) if !self.takes_its_type(node) => self.waiting_check(node, None),
            operand => operand,
        }
    }

    /// Whether the operands' types leave the choice open to more than the operators of `std/core` over one scalar type.
    fn is_choice_open(&mut self, name: &str, operands: &[OperandRead], operator: NodeIndex) -> bool {
        let mut scalars: Vec<Type> = Vec::with_capacity(operands.len());
        let mut distincts: Vec<Type> = Vec::new();
        let mut is_open = false;
        let symbol = name.trim_matches('_');
        let is_core = CORE_SYMBOLS.contains(&symbol);
        if is_core && self.is_of_lanes(symbol, operands) {
            return false;
        }
        for read in operands {
            let value = match read.operand {
                Operand::Checked(value) => value,
                Operand::Use(_) => {
                    is_open = true;
                    continue;
                }
                _ => continue,
            };
            let written = self.type_of(value);
            // Its error is the only one.
            if written.is_error() {
                return false;
            }
            match self.scalar_read(written) {
                Some(scalar) => scalars.push(scalar),
                // A distinct number type has its base's operators, R-033, unless a program declares its own.
                None if is_core && written.distinct_base(self.db).and_then(|base| base.as_scalar()).is_some() => {
                    scalars.push(written.distinct_base(self.db).unwrap_or(written));
                    distincts.push(written);
                }
                None => is_open = true,
            }
        }
        if is_open || !is_core {
            return true;
        }
        if !is_shift(symbol) && scalars.windows(2).any(|pair| pair[0] != pair[1]) {
            return true;
        }
        let shifts_integer =
            matches!(operands[0].operand, Operand::Checked(_)) && scalars.first().copied().is_some_and(is_integer);
        let owned = scalars.into_iter().chain(distincts).filter_map(|scalar| Owner::of(self.db, scalar));
        let mut owners: Vec<Owner> = owned.chain([Owner::Free]).collect();
        // The number that a shift moves may become any integer, and so may one it moves another value by, R-116, R-192.
        if is_shift(symbol) && !shifts_integer {
            owners.extend(Scalar::INTEGERS.iter().copied().map(Owner::Scalar));
        }
        owners.into_iter().any(|owner| self.is_attached_beside_core(owner, name, operator))
    }

    /// Whether an operator is the language's own over a vector or a matrix, R-045: beside another one or a scalar that it
    /// takes, and beside an operand that takes its type from the vector.
    fn is_of_lanes(&self, symbol: &str, operands: &[OperandRead]) -> bool {
        let type_of = |read: &OperandRead| match read.operand {
            Operand::Checked(value) => Some(self.type_of(value)),
            _ => None,
        };
        let types: Vec<Option<Type>> = operands.iter().map(type_of).collect();
        match types[..] {
            [Some(left), Some(right)] => self.lanes_take(symbol, [left, right]),
            // The operand that has no type yet, a number, takes the vector's lane type, or any unsigned count of a shift.
            [Some(vector), None] => {
                let Some((_, lanes)) = self.lanes_read(vector) else { return false };
                let beside = Type::scalar(if is_shift(symbol) { Scalar::U32 } else { lanes.lane });
                self.lanes_take(symbol, [vector, beside])
            }
            [None, Some(vector)] => {
                let Some((_, lanes)) = self.lanes_read(vector) else { return false };
                is_shift(symbol) || self.lanes_take(symbol, [Type::scalar(lanes.lane), vector])
            }
            [Some(operand)] => self.lanes_read(operand).is_some(),
            _ => false,
        }
    }

    /// Whether a shift of an untyped number may be one that a program declares: one of any integer, a free one, or one
    /// attached to the type of its count.
    pub(super) fn is_shift_attached(&mut self, symbol: &str, count: Operand, operator: NodeIndex) -> bool {
        let name = operator_key(symbol);
        let mut owners: Vec<Owner> = Scalar::INTEGERS.iter().copied().map(Owner::Scalar).collect();
        owners.push(Owner::Free);
        if let Operand::Checked(count) = count {
            let written = self.type_of(count);
            let base = written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
            owners.extend(Owner::of(self.db, base));
        }
        owners.into_iter().any(|owner| self.is_attached_beside_core(owner, &name, operator))
    }

    /// Whether something other than `language/core` attaches an operator of the name to an owner, which the body asks
    /// once for each of both; a free operator that a template's quote writes is asked of the template's scope, R-271.
    fn is_attached_beside_core(&mut self, owner: Owner, name: &str, operator: NodeIndex) -> bool {
        let around = if owner == Owner::Free { self.scope_at(operator).file } else { self.scope.file };
        let is_cached = around == self.scope.file;
        let known = self.operators_attached.get(name).into_iter().flatten().find(|asked| asked.owner == owner);
        if let Some(known) = known.filter(|_| is_cached) {
            return known.is_attached;
        }
        let is_attached = attached_beside_core(self.db, around, owner, name);
        if is_cached {
            self.operators_attached.entry(name.to_owned()).or_default().push(OwnerAsked { owner, is_attached });
        }
        is_attached
    }

    fn operand_argument(&mut self, read: OperandRead, operator: NodeIndex) -> Argument {
        match read.operand {
            Operand::Checked(value) => Argument::Place(self.operand_receiver(value, read.side, operator)),
            Operand::Use(waiting) => Argument::Use(waiting),
            Operand::Open(open) => Argument::Open(open),
            Operand::Node(_) | Operand::Literal(_) | Operand::Negated { .. } | Operand::Folded(_) => Argument::Untyped,
        }
    }

    /// A checked operand as what passes as a receiver does, R-192. A chain's value has no node of its own, and no
    /// storage that could be reached again to be written.
    pub(super) fn operand_receiver(&mut self, value: u32, side: FoldRef, operator: NodeIndex) -> Receiver {
        let place = self.place_of(value);
        match self.node_named(side) {
            Some(node) => Receiver { place, node, reached: [value, value + 1], writing: false },
            None => Receiver { place, node: operator, reached: [value, value + 1], writing: true },
        }
    }

    /// The operators a use finds, R-192: those attached to the type of each operand, or to what it points to, and the
    /// free ones. An untyped number brings those of its class, `class_types`.
    pub(super) fn operator_candidates(
        &self,
        name: &str,
        arguments: &[Argument],
        nodes: &[FoldRef],
        operator: NodeIndex,
    ) -> Vec<Candidate> {
        let types_of = |(&argument, &node): (&Argument, &FoldRef)| match argument {
            Argument::Untyped | Argument::Open(_) => self.class_types(argument, node),
            argument => self.types_given(argument, node),
        };
        let given: Vec<Vec<Type>> = arguments.iter().zip(nodes).map(types_of).collect();
        self.operators_over(name, &given, self.scope_at(operator).file)
    }

    /// The operators of a name that the types which each operand may have bring, and the free ones of the scope
    /// `free_in`, the one that wrote the operator.
    pub(super) fn operators_over(&self, name: &str, given: &[Vec<Type>], free_in: SourceFile) -> Vec<Candidate> {
        let mut owners = vec![Owner::Free];
        for &written in given.iter().flatten() {
            let base = written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
            let owner = Owner::of(self.db, base).filter(|_| !base.is_never(self.db));
            owners.extend(owner.filter(|owner| !owners.contains(owner)));
        }
        let mut candidates: Vec<Candidate> = Vec::new();
        for owner in owners {
            let around = if owner == Owner::Free { free_in } else { self.scope.file };
            for candidate in self.attached_candidates_around(around, owner, name) {
                if !candidates.iter().any(|known| known.declaration == candidate.declaration) {
                    candidates.push(candidate);
                }
            }
        }
        candidates
    }

    /// The types that an untyped operand's class brings operators of: every integer for an integer, whether or not it
    /// holds the value, every other scalar that holds a number, and any other literal's default.
    fn class_types(&self, argument: Argument, node: FoldRef) -> Vec<Type> {
        let scalars = Scalar::ALL.iter().copied();
        if matches!(argument, Argument::Open(_)) {
            return scalars.filter(|scalar| scalar.is_integer() && !scalar.is_signed()).map(Type::scalar).collect();
        }
        let is_of_integers = self.literal_default(node).is_some_and(is_integer);
        let is_of_class = |scalar: Scalar| is_of_integers && scalar.is_integer() || self.number_fits(node, scalar);
        let of_number: Vec<Type> =
            scalars.filter(|&scalar| !scalar.is_boolean() && is_of_class(scalar)).map(Type::scalar).collect();
        if of_number.is_empty() { self.literal_default(node).into_iter().collect() } else { of_number }
    }
}
