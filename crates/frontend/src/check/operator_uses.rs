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
use super::candidates::{AttachedKey, attached_beside_core, file_reaches_attachments};
use super::integers::Operand;
use super::open_values::OpenPart;
use super::operators::{is_operator_name, operator_form, operator_name_key, operator_shown, operators_find};
use super::shifts::is_shift;
use super::uses::{
    Argument, CallSite, Fit, FitFunction, GivenTypes, Passing, Scratch, Use, UseForm, UseName, is_integer,
};
use super::{BodyChecker, Owner, Signature, SignatureKind, Type, name_lost};
use crate::database::{SourceFile, name_text};
use crate::diagnostic::{Applicability, Code, Diagnostic, Span};
use crate::lang::Scalar;
use crate::precedence::FoldRef;
use crate::syntax::{NodeIndex, NodeKind};

/// The symbols that `std/core` declares over the scalars, R-116.
const CORE_SYMBOLS: &[&str] =
    &["+", "-", "*", "/", "%", "&", "|", "^", "~", "<<", ">>", "==", "!=", "<", "<=", ">", ">="];

/// Those of them that compare two values.
const COMPARISONS: &[&str] = &["==", "!=", "<", "<=", ">", ">="];

/// An operand with the tree it was folded from.
#[derive(Clone, Copy)]
struct OperandRead {
    operand: Operand,
    side: FoldRef,
}
const _: () = assert!(size_of::<OperandRead>() == 16);

/// The most answers of `is_attached_beside_core` that a body keeps.
const ASKED_MAX: usize = 32;

/// Whether a program attaches an operator of one name to an owner, of the last few that a body asked.
#[derive(Clone)]
pub(super) struct OwnersAsked {
    items: [Option<(Owner, UseName, bool)>; ASKED_MAX],
    next: usize,
}

impl OwnersAsked {
    pub(super) const fn new() -> Self {
        Self { items: [const { None }; ASKED_MAX], next: 0 }
    }

    fn find(&self, owner: Owner, name: &str) -> Option<bool> {
        let mut asked = self.items.iter().flatten();
        asked
            .find(|(known, written, _)| *known == owner && written.as_bytes() == name.as_bytes())
            .map(|&(_, _, is_attached)| is_attached)
    }

    fn remember(&mut self, owner: Owner, name: &str, is_attached: bool) {
        self.items[self.next] = Some((owner, UseName::from(name), is_attached));
        self.next = (self.next + 1) % ASKED_MAX;
    }
}

/// An operator as a body writes it: its symbol or its name, and the node of its token.
#[derive(Clone, Copy)]
pub(super) struct OperatorWritten<'name> {
    pub(super) name: &'name str,
    pub(super) operator: NodeIndex,
}

impl BodyChecker<'_> {
    /// `left symbol right` as an operand, which waits where its operands leave several operators.
    pub(super) fn binary_symbol_operand(
        &mut self,
        operands: [Operand; 2],
        sides: [FoldRef; 2],
        written: OperatorWritten<'_>,
    ) -> Operand {
        let OperatorWritten { name: symbol, operator } = written;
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
        let name = UseName::operator(symbol);
        let chosen = self.operator_use(OperatorWritten { name: &name, operator }, form, &read);
        chosen.unwrap_or_else(|| Operand::Checked(self.binary_symbol_check(left, right, symbol, operator)))
    }

    /// `symbol operand` as an operand, `None` for the operator of `std/core` that `prefix_operator_check` finds.
    pub(super) fn prefix_symbol_operand(
        &mut self,
        operand: Operand,
        side: FoldRef,
        written: OperatorWritten<'_>,
    ) -> Option<Operand> {
        let name = operator_name_key(&format!("({} _)", written.name));
        let named = OperatorWritten { name: &name, ..written };
        self.operator_use(named, UseForm::Operator, &[OperandRead { operand, side }])
    }

    /// `operand symbol` as an operand where the operand has no type yet, `None` for one that has: `postfix_operator_call`
    /// takes that one, and an operator whose result is a `Branch` too, whose value its `switch` takes apart, R-215.
    pub(super) fn postfix_symbol_operand(
        &mut self,
        operand: Operand,
        side: FoldRef,
        written: OperatorWritten<'_>,
    ) -> Option<Operand> {
        if matches!(operand, Operand::Checked(_)) {
            return None;
        }
        let name = operator_name_key(&format!("(_ {})", written.name));
        let named = OperatorWritten { name: &name, ..written };
        self.operator_use(named, UseForm::Operator, &[OperandRead { operand, side }])
    }

    /// An operator over operands already reached, `None` where the choice is not one of here or nothing is declared
    /// under the name.
    fn operator_use(
        &mut self,
        written: OperatorWritten<'_>,
        form: UseForm,
        operands: &[OperandRead],
    ) -> Option<Operand> {
        let OperatorWritten { name, operator } = written;
        if !self.is_choice_open(name, operands, operator) {
            return None;
        }
        let checked = self.operands_use(written, form, operands);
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
        let waits = checked.arguments.iter().any(|argument| matches!(argument, Argument::Use(_)));
        let is_fitting = || !self.fits_find(&checked, &given, None).is_empty();
        if !waits && self.is_enum_comparison(name, &given) && !is_fitting() {
            return None;
        }
        if !checked.candidates.is_empty() || waits && is_fitting() {
            return Some(self.use_check(checked, None));
        }
        if !waits {
            return None;
        }
        if let Some(phase) = self.operator_phase(&checked, &given) {
            return Some(Operand::Checked(self.value_waits(phase)));
        }
        self.operands_refused_report(&checked, &given);
        Some(Operand::Checked(self.error_expression()))
    }

    fn is_enum_comparison(&self, name: &str, given: &GivenTypes) -> bool {
        COMPARISONS.contains(&name.trim_matches('_'))
            && given.iter().flatten().any(|&written| self.enum_of_value(written).is_some())
    }

    fn is_operand_in_error(&self, operand: Operand) -> bool {
        matches!(operand, Operand::Checked(value) if self.type_of(value).is_error())
    }

    /// The use of an operator over its operands, with what it may mean.
    fn operands_use(&mut self, written: OperatorWritten<'_>, form: UseForm, operands: &[OperandRead]) -> Use {
        let OperatorWritten { name, operator } = written;
        let nodes: Scratch<FoldRef> = operands.iter().map(|read| read.side).collect();
        let arguments: Scratch<Argument> = operands.iter().map(|&read| self.operand_argument(read, operator)).collect();
        let span = self.view.token_span(operator);
        let mut checked = Use::new(form, CallSite { named: operator, span, trap: span.start });
        checked.name = UseName::from(name);
        checked.candidates = self.operator_candidates(written, &arguments, &nodes);
        checked.nodes = nodes;
        checked.arguments = arguments;
        checked
    }

    /// `raise price by 3`: a form of words that a function declares, R-192, which the expansion left as it is written.
    pub(super) fn form_operand(&mut self, node: NodeIndex) -> Operand {
        let mut name = String::from("(");
        let mut sides: Vec<FoldRef> = Vec::new();
        for part in self.view.children(node) {
            name.push(' ');
            if self.view.kind(part) == NodeKind::Word {
                name.push_str(self.view.text(part));
            } else {
                name.push('_');
                sides.push(FoldRef::syntax(part));
            }
        }
        let name = operator_name_key(&format!("{name})"));
        let mut read: Vec<OperandRead> = Vec::with_capacity(sides.len());
        for side in sides {
            let operand = self.fold_operand(side, None);
            read.push(OperandRead { operand: self.operand_reach(operand), side });
        }
        let chosen = self.operator_use(OperatorWritten { name: &name, operator: node }, UseForm::Operator, &read);
        chosen.unwrap_or_else(|| Operand::Checked(self.form_missing_report(&name, &read, node)))
    }

    /// The error of a form that nothing is declared for over the types of its operands.
    fn form_missing_report(&mut self, name: &str, operands: &[OperandRead], node: NodeIndex) -> u32 {
        let is_error =
            |read: &OperandRead| matches!(read.operand, Operand::Checked(value) if self.type_of(value).is_error());
        if !operands.iter().any(is_error) && !name_lost(self.db, self.scope.file, "_") {
            let checked = self.operands_use(OperatorWritten { name, operator: node }, UseForm::Operator, operands);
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
        let kind = self.view.kind(node);
        let written = if kind == NodeKind::OperatorName {
            node
        } else if kind == NodeKind::MemberOperator {
            self.view.slot(node, 1)?
        } else {
            return None;
        };
        Some(operator_name_key(self.view.text(written)))
    }

    /// `(_ + _)(a, b)`, whose operators the types of its arguments find.
    pub(super) fn named_operator_call(
        &mut self,
        written: OperatorWritten<'_>,
        operands: &[FoldRef],
        expected: Option<Type>,
    ) -> Operand {
        let OperatorWritten { name, operator: callee } = written;
        let span = self.view.span(callee);
        let arguments: Scratch<Argument> = operands.iter().map(|&operand| self.argument_read(operand)).collect();
        let mut checked = Use::new(UseForm::Call, CallSite { named: callee, span, trap: span.start });
        checked.name = UseName::from(name);
        checked.candidates = self.operator_candidates(written, &arguments, operands);
        checked.nodes.extend_from_slice(operands);
        checked.arguments = arguments;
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
            Operand::Node(node) if self.is_branching(node) => {
                let read = self.argument_read(node.into());
                if let Argument::Group(group) = read {
                    return Operand::Branches { node, group };
                }
                Operand::Checked(self.open_value(OpenPart { node: node.into(), argument: read }, None))
            }
            Operand::Node(node) if !self.takes_its_type(node) => {
                let operand = self.waiting_check(node, None);
                self.operand_close(operand)
            }
            operand @ (Operand::Checked(_)
            | Operand::Node(_)
            | Operand::Literal(_)
            | Operand::Negated { .. }
            | Operand::Folded(_)
            | Operand::Open(_)
            | Operand::Branches { .. }
            | Operand::Use(_)) => self.operand_close(operand),
        }
    }

    /// Whether the operands' types leave the choice open to more than the operators of `std/core` over one scalar type.
    fn is_choice_open(&mut self, name: &str, operands: &[OperandRead], operator: NodeIndex) -> bool {
        let symbol = name.trim_matches('_');
        let is_core = CORE_SYMBOLS.contains(&symbol);
        // Its error is the only one.
        if operands.iter().any(|read| self.is_operand_in_error(read.operand)) {
            return false;
        }
        if !is_core || operands.iter().any(|read| matches!(read.operand, Operand::Use(_))) {
            return true;
        }
        if self.is_of_lanes(symbol, operands) {
            return false;
        }
        let [mut scalars, mut distincts] = [[None; 2]; 2];
        for (position, read) in operands.iter().enumerate() {
            let value = match read.operand {
                Operand::Checked(value) => value,
                Operand::Use(_)
                | Operand::Node(_)
                | Operand::Literal(_)
                | Operand::Negated { .. }
                | Operand::Folded(_)
                | Operand::Branches { .. }
                | Operand::Open(_) => {
                    continue;
                }
            };
            let written = self.type_of(value);
            if let Some(scalar) = self.scalar_read(written) {
                scalars[position] = Some(scalar);
                continue;
            }
            // A distinct number type has its base's operators, R-033, unless a program declares its own.
            let base = written.distinct_base(self.db).filter(|base| base.as_scalar().is_some());
            if base.is_none() {
                return true;
            }
            scalars[position] = base;
            distincts[position] = Some(written);
        }
        if let [Some(left), Some(right)] = scalars
            && left != right
            && !is_shift(symbol)
        {
            return true;
        }
        let owned = scalars.into_iter().chain(distincts).flatten().filter_map(|written| Owner::of(self.db, written));
        if owned.chain([Owner::Free]).any(|owner| self.is_attached_beside_core(owner, name, operator)) {
            return true;
        }
        // The number that a shift moves may become any integer, and so may one it moves another value by, R-116, R-192.
        let shifts_integer = matches!(operands[0].operand, Operand::Checked(_)) && scalars[0].is_some_and(is_integer);
        is_shift(symbol) && !shifts_integer && self.is_attached_to_integer(name, operator)
    }

    /// Whether something other than `language/core` attaches an operator of the name to an integer type.
    fn is_attached_to_integer(&mut self, name: &str, operator: NodeIndex) -> bool {
        Scalar::INTEGERS.iter().any(|&scalar| self.is_attached_beside_core(Owner::Scalar(scalar), name, operator))
    }

    /// Whether an operator is the language's own over a vector or a matrix, R-045: beside another one or a scalar that it
    /// takes, and beside an operand that takes its type from the vector.
    fn is_of_lanes(&self, symbol: &str, operands: &[OperandRead]) -> bool {
        let type_of = |read: &OperandRead| {
            let Operand::Checked(value) = read.operand else { return None };
            Some(self.type_of(value))
        };
        let mut types = [None; 2];
        for (read, slot) in operands.iter().zip(&mut types) {
            *slot = type_of(read);
        }
        match types[..operands.len().min(2)] {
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
        let name = UseName::operator(symbol);
        let mut counted = None;
        if let Operand::Checked(count) = count {
            let written = self.type_of(count);
            let base = written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
            counted = Owner::of(self.db, base);
        }
        self.is_attached_to_integer(&name, operator)
            || [Some(Owner::Free), counted]
                .into_iter()
                .flatten()
                .any(|owner| self.is_attached_beside_core(owner, &name, operator))
    }

    /// Whether something other than `language/core` attaches an operator of the name to an owner, which the body asks
    /// once for each of the last few; a free operator that a template's quote writes is asked of the template's scope,
    /// R-271.
    fn is_attached_beside_core(&mut self, owner: Owner, name: &str, operator: NodeIndex) -> bool {
        let around = if owner == Owner::Free { self.scope_at(operator).file } else { self.scope.file };
        let is_cached = around == self.scope.file;
        // A scalar's or a free operator is attached beside `language/core` only by the file or by what it imports.
        if is_cached && !matches!(owner, Owner::Declared(_)) && !self.scope_attaches() {
            return false;
        }
        if is_cached && let Some(known) = self.operators_attached.find(owner, name) {
            return known;
        }
        let is_attached = attached_beside_core(self.db, around, AttachedKey { owner, name });
        if is_cached {
            self.operators_attached.remember(owner, name, is_attached);
        }
        is_attached
    }

    /// Whether the body's file or one it imports attaches a function or an operator, which `language/core` does not count.
    fn scope_attaches(&mut self) -> bool {
        if let Some(known) = self.scope_attached {
            return known;
        }
        let known = file_reaches_attachments(self.db, self.scope.file);
        self.scope_attached = Some(known);
        known
    }

    /// A use of the shape the holder declares, with arguments of its own parameter types, calls it for ever when nothing
    /// of the function's flow can skip it: an error whose fix adds parentheses, R-270. The shape is an operator's, an
    /// index `(_[_])` or a postfix one `(_!)`, which a method's form carries.
    pub(super) fn own_shape_report(&mut self, checked: &Use, candidate: &Candidate) {
        let Some(block) = self.function_block else { return };
        let attached_name = |signature: &Signature| {
            let SignatureKind::Attached(attached) = &signature.kind else { return None };
            Some(name_text(self.db, attached.name))
        };
        let attached = attached_name(&candidate.signature);
        let is_attached_shape = checked.form == UseForm::Method && attached.is_some_and(is_operator_name);
        if !checked.form.is_operator() && !is_attached_shape {
            return;
        }
        if !self.is_reached_always(block, checked.site.named) {
            return;
        }
        let whole = checked.nodes.iter().map(|&node| self.fold_span(node)).fold(checked.site.span, Span::joined);
        let symbol = operator_shown(if checked.name.is_empty() { attached.unwrap_or_default() } else { &checked.name });
        let message = format!(
            "this operator's body applies its own shape `{symbol}` to its own parameter types, which calls it for ever"
        );
        let at = |byte: u32| Span::new(whole.file, byte, byte);
        let error = Diagnostic::error(Code::ParenthesesNeeded, message)
            .with_primary(checked.site.span, "calls the operator it is in")
            .with_help("parenthesize the shape that is meant, as `(a) + b` does for a shape of its own")
            .with_edit(Applicability::Suggested, at(whole.start), "(")
            .with_edit(Applicability::Suggested, at(whole.end), ")");
        self.body.diagnostics.push(error);
    }

    /// Whether `target` stands under `root` where nothing of the function's flow can skip it: in no loop, arm, guard,
    /// `defer` or function of its own. A `switch`'s subject is reached, which is where `and`, `or` and `if` put their
    /// left operand and condition, R-101; their right operand and blocks stand in arms. The walk keeps its stack in one
    /// pooled list, so a node costs no allocation.
    fn is_reached_always(&self, root: NodeIndex, target: NodeIndex) -> bool {
        let is_flow = |kind: NodeKind| {
            matches!(kind, NodeKind::Loop | NodeKind::Case | NodeKind::Guard | NodeKind::Defer | NodeKind::Function)
        };
        let mut pending: Scratch<u32> = Scratch::new();
        pending.push(root.0);
        while let Some(node) = pending.pop() {
            let node = NodeIndex(node);
            if node == target {
                return true;
            }
            let reached = self.view.tree.children(node).filter(|&child| !is_flow(self.view.kind(child)));
            pending.extend(reached.map(|child| child.0));
        }
        false
    }

    fn operand_argument(&mut self, read: OperandRead, operator: NodeIndex) -> Argument {
        match read.operand {
            Operand::Checked(value) => Argument::Place(self.operand_receiver(value, read.side, operator)),
            Operand::Use(waiting) => Argument::Use(waiting),
            Operand::Open(open) => Argument::Open(open),
            Operand::Branches { group, .. } => Argument::Group(group),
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
        written: OperatorWritten<'_>,
        arguments: &[Argument],
        nodes: &[FoldRef],
    ) -> Scratch<Candidate> {
        let OperatorWritten { name, operator } = written;
        let mut types: Scratch<Type> = Scratch::new();
        for (&argument, &node) in arguments.iter().zip(nodes) {
            match argument {
                Argument::Untyped | Argument::Open(_) => self.class_types(argument, node, &mut types),
                Argument::Value(value) => types.push(self.type_of(value)),
                Argument::Place(receiver) => types.push(self.receiver_type(receiver)),
                Argument::Use(waiting) | Argument::Asked(waiting) => {
                    types.extend_from_slice(&self.uses[waiting as usize].results());
                }
                Argument::Group(_) => types.extend(self.open_default(OpenPart { node, argument })),
            }
        }
        self.operators_over(name, &types, self.scope_at(operator).file)
    }

    /// The operators of a name that the types which the operands may have bring, and the free ones of the scope
    /// `free_in`, the one that wrote the operator.
    pub(super) fn operators_over(&self, name: &str, types: &[Type], free_in: SourceFile) -> Scratch<Candidate> {
        let mut owners: Scratch<Owner> = Scratch::new();
        owners.push(Owner::Free);
        for &written in types {
            let base = written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
            let owner = Owner::of(self.db, base).filter(|_| !base.is_never(self.db));
            if let Some(owner) = owner.filter(|owner| !owners.contains(owner)) {
                owners.push(owner);
            }
        }
        let mut candidates: Scratch<Candidate> = Scratch::new();
        for owner in owners.iter().copied() {
            let around = if owner == Owner::Free { free_in } else { self.scope.file };
            for candidate in self.attached_candidates_around(around, owner, name).iter() {
                if !candidates.iter().any(|known| known.declaration == candidate.declaration) {
                    candidates.push(candidate.clone());
                }
            }
        }
        candidates
    }

    /// Adds the types that an untyped operand's class brings operators of: every integer for an integer, whether or not
    /// it holds the value, every other scalar that holds a number, and any other literal's default.
    fn class_types(&self, argument: Argument, node: FoldRef, types: &mut Vec<Type>) {
        let scalars = Scalar::ALL.iter().copied();
        if matches!(argument, Argument::Open(_)) {
            types.extend(scalars.filter(|scalar| scalar.is_integer() && !scalar.is_signed()).map(Type::scalar));
            return;
        }
        let default = self.literal_default(node);
        let is_of_integers = default.is_some_and(is_integer);
        let is_of_class = |scalar: Scalar| is_of_integers && scalar.is_integer() || self.number_fits(node, scalar);
        let before = types.len();
        types.extend(scalars.filter(|&scalar| !scalar.is_boolean() && is_of_class(scalar)).map(Type::scalar));
        if types.len() == before {
            types.extend(default);
        }
    }

    // --------------------------------------------------------------------------------- the operators of the language

    /// Adds the operators that the language itself has over the types that operands which wait may have, R-282: those
    /// that a distinct type inherits, R-033, those over lanes, R-045, and the comparisons of an enum, R-110. An operator
    /// that is declared for the same types stands in their place.
    pub(super) fn language_fits_add(&self, checked: &Use, given: &GivenTypes, fits: &mut Vec<Fit>) {
        let symbol = checked.name.trim_matches('_');
        let waits = checked.arguments.iter().any(|argument| matches!(argument, Argument::Use(_)));
        if !waits
            || !checked.form.is_operator()
            || !CORE_SYMBOLS.contains(&symbol)
            || is_postfix_operator(&checked.name)
        {
            return;
        }
        let declared = fits.len();
        let mut add = |function: FitFunction| {
            let read = |written: Type| written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
            let is_declared = |fit: &Fit| {
                let mut taken = fit.function.parameters().iter().zip(function.parameters());
                fit.passing == Passing::Exact && taken.all(|(&own, &given)| read(own) == read(given))
            };
            if fits[..declared].iter().any(is_declared) {
                return;
            }
            let passing = Passing::Exact;
            fits.push(Fit { candidate: None, arguments: Vec::new(), function, passing, is_open: false });
        };
        if given.len() == 1 {
            for &written in &given[0] {
                if let Some(result) = self.language_prefix_result(&checked.name, written) {
                    add(FitFunction::Prefix { operand: [written], result });
                }
            }
            return;
        }
        // An operand without a type takes the one that the other gives it.
        let known = usize::from(given[0].is_empty());
        for &written in &given[known] {
            let mut types: Scratch<Type> = given[1 - known].iter().copied().collect();
            if types.is_empty() {
                types = self.untyped_types_beside(checked, 1 - known, written);
            }
            for &beside in &types {
                let operands = if known == 0 { [written, beside] } else { [beside, written] };
                if let Some(result) = self.language_result(symbol, operands) {
                    add(FitFunction::Infix { operands, result });
                }
            }
        }
    }

    /// The types that the untyped operand at `position` takes beside one of the type `other`: that type, its lane or the
    /// count of its shift.
    fn untyped_types_beside(&self, checked: &Use, position: usize, other: Type) -> Scratch<Type> {
        let part = OpenPart { node: checked.nodes[position], argument: checked.arguments[position] };
        let lane = self.lanes_read(other).map(|(_, lanes)| Type::scalar(lanes.lane));
        let count = lane.filter(|_| checked.form == UseForm::Shift).map(|_| Type::scalar(Scalar::U32));
        let read = other.pointee(self.db).map_or(other, |(pointee, _)| pointee);
        let is_taken = |&written: &Type| self.open_passes(part, written, true) == Some(Passing::Exact);
        [Some(read), count.or(lane)].into_iter().flatten().filter(is_taken).collect()
    }

    /// What the language's own operator over two operands gives, `None` where it has none.
    fn language_result(&self, symbol: &str, [left, right]: [Type; 2]) -> Option<Type> {
        if self.lanes_read(left).or(self.lanes_read(right)).is_some() {
            return self.lanes_result(symbol, [left, right]);
        }
        if let Some(base) = left.distinct_base(self.db).filter(|_| left == right && !is_shift(symbol)) {
            return self.inherited_result(symbol, left, base);
        }
        let is_compared =
            COMPARISONS.contains(&symbol) && self.enum_of_value(left)?.written == self.enum_of_value(right)?.written;
        is_compared.then_some(Type::scalar(Scalar::B8))
    }

    fn language_prefix_result(&self, name: &str, written: Type) -> Option<Type> {
        if self.lanes_read(written).is_some() {
            return self.lanes_prefix_result(name, written);
        }
        self.inherited_result(name, written, written.distinct_base(self.db)?)
    }

    /// What the operator that a distinct type inherits from its base gives, R-033: the distinct type for the base.
    fn inherited_result(&self, name: &str, distinct: Type, base: Type) -> Option<Type> {
        let (found, _) = operators_find(self.db, name, base, base);
        let (_, result) = found.first.filter(|_| found.count == 1)?;
        Some(if result == base { distinct } else { result })
    }
}
